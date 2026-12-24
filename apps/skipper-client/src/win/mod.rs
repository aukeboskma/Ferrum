//! The windows: one per monitor, and the settings.

mod cert;
mod log;
mod updating;
mod win32;

use crate::config::{host_port, origin_of, Config};
use crate::discovery::{self, Found};
use crate::monitors::{order, Monitor};
use crate::servers::{Action, Servers};
use crate::update::{Offer, Program};
use crate::version::version;
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::monitor::MonitorHandle;
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

/// How often the servers and the monitors are checked.
const EVERY: Duration = Duration::from_secs(2);
/// After a page did not load.
const RETRY: Duration = Duration::from_secs(5);

enum Ev {
    /// Which servers accept a connection, for the server list with this number.
    Probed(u64, Vec<bool>),
    /// From a page on a monitor.
    Page(usize, PageMsg),
    /// From the settings window.
    Setup(SetupMsg),
    /// Servers on this network; `None` when it was not possible to look.
    Found(Option<Vec<Found>>),
    Certificate {
        monitor: usize,
        server: String,
        fingerprint: String,
    },
    Failed(usize),
    Crashed,
    /// Another client program at the server, already on this PC; an error is why not.
    Update(Result<Option<Offer>, String>),
    /// The new program has taken over.
    Leave,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum PageMsg {
    Alive {
        role: String,
    },
    Show,
    Hide,
    Settings,
    /// The operator chose to update now.
    Update,
    Quit,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum SetupMsg {
    Save {
        config: Config,
    },
    Trust {
        server: String,
        fingerprint: String,
    },
    /// Look for servers on this network.
    Search,
    Cancel,
}

/// What a monitor shows.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// The client's own page.
    Status,
    Server,
}

struct View {
    // Before the window: the webview must go first.
    web: WebView,
    window: Window,
    shown: Shown,
    /// Load the server's page again at this time.
    retry: Option<Instant>,
}

struct Pending {
    server: String,
    fingerprint: String,
    changed: bool,
}

struct App {
    path: PathBuf,
    computer: String,
    /// Shared with the handlers of the webviews.
    config: Arc<Mutex<Config>>,
    proxy: EventLoopProxy<Ev>,
    context: WebContext,
    views: Vec<View>,
    monitors: Vec<Monitor>,
    /// Monitors as seen in the last check: act only when they stay the same for two checks.
    seen: Vec<Monitor>,
    setup: Option<(WebView, Window)>,
    servers: Servers,
    /// Counts the server lists, so an answer about an old list is dropped.
    probe: u64,
    probe_list: Arc<Mutex<(u64, Vec<String>)>>,
    /// A certificate that waits for approval.
    cert: Option<Pending>,
    rebuild: Option<Instant>,
    updating: updating::Updating,
    /// Let go before an update starts the new program.
    only_one: Option<win32::OnlyOne>,
}

pub fn main() {
    let mut args = std::env::args_os().skip(1);
    let (mut setup, mut updated, mut path) = (false, false, None);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--setup") => setup = true,
            Some("--updated") => updated = true,
            Some("--config") => path = args.next().map(PathBuf::from),
            _ => return win32::error("skipper-client.exe [--setup] [--config FILE]"),
        }
    }
    // The old program needs a moment to close its windows.
    let patience = Duration::from_secs(if updated { 20 } else { 0 });
    let one = match win32::only_one(patience) {
        Some(o) => o,
        None => {
            return win32::error(
                "The Skipper client is already running.\n\nDe Skipper-client draait al.",
            )
        }
    };
    if let Err(e) = run(path, setup, one) {
        log::line(format!("stopped: {e:#}"));
        win32::error(&format!("{e:#}"));
    }
}

fn run(path: Option<PathBuf>, setup: bool, one: win32::OnlyOne) -> Result<()> {
    let dir = |var: &str| {
        std::env::var_os(var)
            .map(|d| PathBuf::from(d).join("Skipper"))
            .with_context(|| format!("%{var}% is not set"))
    };
    let local = dir("LOCALAPPDATA")?;
    for new in [&local, &dir("APPDATA")?] {
        crate::old_name::take_over(new);
    }
    win32::autostart_old_name();
    log::start(&local.join("client.log"));
    log::line(format!("Skipper client {}", version()));
    let program = Program::new(std::env::current_exe()?, local.clone())?;
    if let Err(e) = wry::webview_version() {
        anyhow::bail!(
            "The WebView2 Runtime of Microsoft is missing. Windows 11 has it; for Windows 10 get it from https://developer.microsoft.com/microsoft-edge/webview2\n\n{e}"
        );
    }
    let path = match path {
        Some(p) => p,
        None => dir("APPDATA")?.join("client.json"),
    };
    let config = Config::load(&path)?;
    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let mut app = App {
        path,
        computer: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
        config: Arc::new(Mutex::new(config)),
        proxy: event_loop.create_proxy(),
        context: WebContext::new(Some(local.join("WebView2"))),
        views: Vec::new(),
        monitors: Vec::new(),
        seen: Vec::new(),
        setup: None,
        servers: Servers::default(),
        probe: 0,
        probe_list: Arc::new(Mutex::new((0, Vec::new()))),
        cert: None,
        rebuild: None,
        updating: updating::Updating::new(program),
        only_one: Some(one),
    };
    app.prober();
    app.updating.look(app.proxy.clone());
    event_loop.run(move |event, target, flow| {
        if let Err(e) = app.event(event, target, flow, setup) {
            log::line(format!("stopped: {e:#}"));
            win32::error(&format!("{e:#}"));
            *flow = ControlFlow::ExitWithCode(1);
        }
    })
}

/// The icon that `build.rs` puts in the program.
fn icon() -> Option<Icon> {
    Icon::from_resource(1, None).ok()
}

/// JSON inside a `<script>`.
fn script_json(v: &Value) -> String {
    v.to_string().replace('<', "\\u003c")
}

fn page(html: &str, data: &Value) -> String {
    html.replacen("/*TEXTS*/", include_str!("../../web/texts.js"), 1)
        .replacen("/*DATA*/null", &script_json(data), 1)
}

impl App {
    fn config(&self) -> Config {
        self.config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    fn set_config(&self, c: Config) {
        *self.config.lock().unwrap_or_else(|e| e.into_inner()) = c;
    }

    /// A thread that tries every server. Only a connection: the page itself tells the rest.
    fn prober(&self) {
        let (list, proxy) = (self.probe_list.clone(), self.proxy.clone());
        std::thread::spawn(move || loop {
            let (nr, servers) = list.lock().map(|l| l.clone()).unwrap_or_default();
            if !servers.is_empty() {
                let tries: Vec<_> = servers
                    .into_iter()
                    .map(|s| std::thread::spawn(move || reachable(&s)))
                    .collect();
                let up = tries
                    .into_iter()
                    .map(|t| t.join().unwrap_or(false))
                    .collect();
                if proxy.send_event(Ev::Probed(nr, up)).is_err() {
                    return;
                }
            }
            std::thread::sleep(EVERY);
        });
    }

    /// Look for servers; the answer comes as [`Ev::Found`].
    fn search(&self) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let found = discovery::search();
            match &found {
                Ok(f) => {
                    log::line(format!("servers found on this network: {}", f.len()));
                    for f in f {
                        log::line(format!("found {} ({})", f.address, f.name));
                    }
                }
                Err(e) => log::line(format!("cannot look for servers: {e:#}")),
            }
            let _ = proxy.send_event(Ev::Found(found.ok()));
        });
    }

    /// Start (again) with the current settings.
    fn connect(&mut self, target: &EventLoopWindowTarget<Ev>) -> Result<()> {
        let c = self.config();
        win32::keep_awake(c.keep_awake);
        self.probe += 1;
        self.servers = Servers::default();
        self.cert = None;
        if let Ok(mut l) = self.probe_list.lock() {
            *l = (self.probe, c.servers);
        }
        self.open_monitors(target)
    }

    fn event(
        &mut self,
        event: Event<Ev>,
        target: &EventLoopWindowTarget<Ev>,
        flow: &mut ControlFlow,
        setup: bool,
    ) -> Result<()> {
        match event {
            Event::NewEvents(StartCause::Init) => {
                *flow = ControlFlow::WaitUntil(Instant::now() + EVERY);
                if setup || self.config().servers.is_empty() {
                    self.open_setup(target)?;
                } else {
                    self.connect(target)?;
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                *flow = ControlFlow::WaitUntil(Instant::now() + EVERY);
                self.tick(target)?;
                self.update_tick();
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } => {
                if self.setup.as_ref().is_some_and(|s| s.1.id() == window_id) {
                    self.close_setup(flow);
                } else if !self.config().locked
                    && win32::ask(
                        "Close Skipper on all monitors?\n\nSkipper op alle monitoren sluiten?",
                    )
                {
                    self.quit(flow);
                }
            }
            Event::UserEvent(e) => self.user_event(e, target, flow)?,
            _ => {}
        }
        Ok(())
    }

    fn quit(&self, flow: &mut ControlFlow) {
        log::line("closed");
        *flow = ControlFlow::Exit;
    }

    fn user_event(
        &mut self,
        e: Ev,
        target: &EventLoopWindowTarget<Ev>,
        flow: &mut ControlFlow,
    ) -> Result<()> {
        match e {
            Ev::Probed(nr, up) if nr == self.probe => {
                match self.servers.probed(&up, Instant::now()) {
                    Some(Action::Go(i)) => {
                        let c = self.config();
                        log::line(format!("server {}", c.servers[i]));
                        self.cert = None;
                        self.update_from();
                        for n in 0..self.views.len() {
                            self.load(n);
                        }
                    }
                    Some(Action::Lost) => {
                        log::line("no server answers");
                        for n in 0..self.views.len() {
                            self.status(n, "lost", "");
                        }
                    }
                    None => {}
                }
            }
            Ev::Probed(..) => {}
            Ev::Page(n, msg) => match msg {
                PageMsg::Alive { role } => {
                    self.servers.role(role == "standby", Instant::now());
                    self.update_alive();
                }
                PageMsg::Update => self.update_now(),
                PageMsg::Show | PageMsg::Hide => {
                    if let Some(v) = self.views.get(n) {
                        let show = matches!(msg, PageMsg::Show);
                        if v.window.is_visible() != show {
                            v.window.set_visible(show);
                        }
                    }
                }
                PageMsg::Settings => self.open_setup(target)?,
                PageMsg::Quit => self.quit(flow),
            },
            Ev::Setup(msg) => self.setup_message(msg, target, flow)?,
            Ev::Update(found) => self.update_found(found),
            Ev::Leave => self.quit(flow),
            Ev::Found(found) => {
                if let Some((web, _)) = &self.setup {
                    web.evaluate_script(&format!("found({})", json!(found)))?;
                }
            }
            Ev::Certificate {
                monitor,
                server,
                fingerprint,
            } => {
                let changed = self.config().trusted.contains_key(&server);
                // Trying again does not help until somebody approves it.
                let kind = if changed { "cert_changed" } else { "cert_new" };
                self.status(monitor, kind, &format!("{server}\n{fingerprint}"));
                let new = self
                    .cert
                    .as_ref()
                    .is_none_or(|c| c.server != server || c.fingerprint != fingerprint);
                if new {
                    log::line(format!(
                        "certificate of {server} not approved{}: {fingerprint}",
                        if changed { " (it has changed)" } else { "" }
                    ));
                    self.cert = Some(Pending {
                        server,
                        fingerprint,
                        changed,
                    });
                    // Straight to the approval; a locked workstation needs --setup for that.
                    if !self.config().locked || self.setup.is_some() {
                        self.setup = None;
                        self.open_setup(target)?;
                    }
                }
            }
            Ev::Failed(n) => {
                let server = self
                    .servers
                    .current()
                    .and_then(|i| self.config().servers.get(i).cloned())
                    .unwrap_or_default();
                if self.views.get(n).is_some_and(|v| v.shown == Shown::Server) {
                    log::line(format!("monitor {}: page did not load", n + 1));
                    self.status(n, "failed", &server);
                    self.views[n].retry = Some(Instant::now() + RETRY);
                }
            }
            Ev::Crashed => {
                if self.rebuild.is_none() {
                    log::line("a page stopped working; opening the monitors again");
                    self.rebuild = Some(Instant::now() + Duration::from_secs(1));
                }
            }
        }
        Ok(())
    }

    fn setup_message(
        &mut self,
        msg: SetupMsg,
        target: &EventLoopWindowTarget<Ev>,
        flow: &mut ControlFlow,
    ) -> Result<()> {
        match msg {
            SetupMsg::Cancel => self.close_setup(flow),
            SetupMsg::Search => self.search(),
            SetupMsg::Trust {
                server,
                fingerprint,
            } => {
                // Only what was on the screen, not whatever the page sends.
                let shown = self
                    .cert
                    .as_ref()
                    .is_some_and(|c| c.server == server && c.fingerprint == fingerprint);
                if shown {
                    let mut c = self.config();
                    log::line(format!("certificate of {server} approved: {fingerprint}"));
                    c.trusted.insert(server, fingerprint);
                    c.save(&self.path)?;
                    self.set_config(c);
                    self.setup = None;
                    self.connect(target)?;
                }
            }
            SetupMsg::Save { config } => {
                let saved = Config {
                    trusted: self.config().trusted,
                    ..config
                }
                .tidy()
                .and_then(|c| {
                    c.save(&self.path)?;
                    win32::autostart(c.autostart, &std::env::current_exe()?)?;
                    Ok(c)
                });
                match saved {
                    Ok(c) => {
                        log::line("settings saved");
                        self.set_config(c);
                        self.setup = None;
                        self.connect(target)?;
                    }
                    Err(e) => {
                        if let Some((web, _)) = &self.setup {
                            web.evaluate_script(&format!(
                                "saveError({})",
                                json!(format!("{e:#}"))
                            ))?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn tick(&mut self, target: &EventLoopWindowTarget<Ev>) -> Result<()> {
        let now = Instant::now();
        if self.views.is_empty() {
            return Ok(());
        }
        // Plugging in a monitor gives several changes in a row: wait until it is quiet. A
        // monitor that sleeps may disappear too; keep the windows when none is left.
        let (monitors, _) = list_monitors(target);
        let steady = monitors == self.seen;
        let changed = steady && !monitors.is_empty() && monitors != self.monitors;
        self.seen = monitors;
        if changed || self.rebuild.is_some_and(|t| now >= t) {
            self.open_monitors(target)?;
        }
        for n in 0..self.views.len() {
            if self.views[n].retry.is_some_and(|t| now >= t) {
                self.load(n);
            }
        }
        Ok(())
    }

    /// A window on every monitor; those that were there go.
    fn open_monitors(&mut self, target: &EventLoopWindowTarget<Ev>) -> Result<()> {
        let (monitors, handles) = list_monitors(target);
        self.rebuild = None;
        self.views.clear();
        self.seen = monitors.clone();
        self.monitors = monitors;
        for (i, m) in self.monitors.iter().enumerate() {
            log::line(format!(
                "monitor {}: {} x {} at {},{} scale {}",
                i + 1,
                m.width,
                m.height,
                m.x,
                m.y,
                m.scale
            ));
        }
        for (n, handle) in handles.into_iter().enumerate() {
            let view = self.open_view(target, n, handle)?;
            self.views.push(view);
            if self.servers.current().is_some() {
                self.load(n);
            } else {
                self.status(n, "connecting", "");
            }
        }
        Ok(())
    }

    fn open_view(
        &mut self,
        target: &EventLoopWindowTarget<Ev>,
        n: usize,
        handle: MonitorHandle,
    ) -> Result<View> {
        let window = WindowBuilder::new()
            .with_title(format!("Skipper {}", n + 1))
            .with_window_icon(icon())
            .with_decorations(false)
            .with_position(handle.position())
            .with_inner_size(handle.size())
            .with_fullscreen(Some(Fullscreen::Borderless(Some(handle))))
            .with_background_color((29, 34, 39, 255))
            .with_drag_and_drop(false)
            .build(target)
            .context("cannot open a window")?;
        let config = self.config();
        let native =
            json!({ "monitors": self.monitors, "version": version(), "locked": config.locked });
        let (shared, nav, pop, ipc) = (
            self.config.clone(),
            self.config.clone(),
            self.config.clone(),
            self.config.clone(),
        );
        let ours = |c: &Arc<Mutex<Config>>, url: &str| c.lock().is_ok_and(|c| c.is_ours(url));
        let proxy = self.proxy.clone();
        let web = self
            .builder()
            .with_initialization_script_for_main_only(
                // WebView2 runs it in every frame, whatever the name says.
                format!("if (window === window.top) window.skipperClient = {native};"),
                true,
            )
            .with_navigation_handler(move |url| own_page(&url) || ours(&nav, &url))
            // For example a zoomed-in trend in its own window.
            .with_new_window_req_handler(move |url, _| {
                if ours(&pop, &url) {
                    NewWindowResponse::Allow
                } else {
                    NewWindowResponse::Deny
                }
            })
            .with_ipc_handler(move |r| {
                let from = r.uri().to_string();
                if !own_page(&from) && !ours(&ipc, &from) {
                    return;
                }
                if let Ok(m) = serde_json::from_str(r.body()) {
                    let _ = proxy.send_event(Ev::Page(n, m));
                }
            })
            .build(&window)
            .context("cannot start WebView2")?;
        let (p1, p2, p3) = (self.proxy.clone(), self.proxy.clone(), self.proxy.clone());
        win32::hook(
            &web,
            win32::Hooks {
                certificate: Box::new(move |url, fingerprint| {
                    // WebSockets have the same certificate as the pages.
                    let Some(server) = origin_of(&url.replacen("wss://", "https://", 1)) else {
                        return false;
                    };
                    let (known, approved) = match shared.lock() {
                        Ok(c) => (
                            c.servers.contains(&server),
                            c.trusted.get(&server) == Some(&fingerprint),
                        ),
                        Err(_) => (false, false),
                    };
                    if known && !approved {
                        let _ = p1.send_event(Ev::Certificate {
                            monitor: n,
                            server,
                            fingerprint,
                        });
                    }
                    known && approved
                }),
                failed: Box::new(move || {
                    let _ = p2.send_event(Ev::Failed(n));
                }),
                crashed: Box::new(move || {
                    let _ = p3.send_event(Ev::Crashed);
                }),
            },
        )?;
        Ok(View {
            web,
            window,
            shown: Shown::Status,
            retry: None,
        })
    }

    /// The same for every window: WebView2 wants the same options for one data folder.
    fn builder(&mut self) -> WebViewBuilder<'_> {
        WebViewBuilder::new_with_web_context(&mut self.context)
            // Alarm sound without a click first.
            .with_autoplay(true)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            .with_hotkeys_zoom(false)
            .with_general_autofill_enabled(false)
    }

    /// Show the server's page on monitor `n`.
    fn load(&mut self, n: usize) {
        let c = self.config();
        let Some(server) = self.servers.current().and_then(|i| c.servers.get(i)) else {
            return;
        };
        let station = if c.station.is_empty() {
            &self.computer
        } else {
            &c.station
        };
        let url = format!("{server}/station?station={station}&screen={}", n + 1);
        if let Some(v) = self.views.get_mut(n) {
            v.shown = Shown::Server;
            v.retry = None;
            if let Err(e) = v.web.load_url(&url) {
                log::line(format!("monitor {}: {e}", n + 1));
                v.retry = Some(Instant::now() + RETRY);
            }
        }
    }

    /// Show a message of the client itself on monitor `n`.
    fn status(&mut self, n: usize, kind: &str, detail: &str) {
        let c = self.config();
        let html = page(
            include_str!("../../web/status.html"),
            &json!({ "kind": kind, "detail": detail, "screen": n + 1, "locked": c.locked, "language": c.language }),
        );
        if let Some(v) = self.views.get_mut(n) {
            v.shown = Shown::Status;
            v.retry = None;
            if let Err(e) = v.web.load_html(&html) {
                log::line(format!("monitor {}: {e}", n + 1));
            }
        }
    }

    fn open_setup(&mut self, target: &EventLoopWindowTarget<Ev>) -> Result<()> {
        if let Some((_, w)) = &self.setup {
            w.set_focus();
            return Ok(());
        }
        let window = WindowBuilder::new()
            .with_title("Skipper")
            .with_window_icon(icon())
            .with_inner_size(LogicalSize::new(640.0, 760.0))
            // The monitors are full screen: otherwise it opens behind them.
            .with_always_on_top(true)
            .build(target)
            .context("cannot open a window")?;
        let cert = self.cert.as_ref().map(
            |c| json!({ "server": c.server, "fingerprint": c.fingerprint, "changed": c.changed }),
        );
        let c = self.config();
        let html = page(
            include_str!("../../web/setup.html"),
            &json!({ "config": c, "computer": self.computer, "cert": cert, "language": c.language }),
        );
        let proxy = self.proxy.clone();
        let web = self
            .builder()
            .with_navigation_handler(|url| own_page(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |r| {
                if let Ok(m) = serde_json::from_str(r.body()) {
                    let _ = proxy.send_event(Ev::Setup(m));
                }
            })
            .with_html(html)
            .build(&window)
            .context("cannot start WebView2")?;
        self.setup = Some((web, window));
        log::line("settings opened");
        Ok(())
    }

    fn close_setup(&mut self, flow: &mut ControlFlow) {
        self.setup = None;
        // Opened before there were any monitors: nothing is left.
        if self.views.is_empty() {
            self.quit(flow);
        }
    }
}

/// The pages that the client makes itself; a page from a server cannot go there.
fn own_page(url: &str) -> bool {
    url.starts_with("about:") || url.starts_with("data:text/html")
}

fn list_monitors(target: &EventLoopWindowTarget<Ev>) -> (Vec<Monitor>, Vec<MonitorHandle>) {
    let primary = target.primary_monitor();
    let handles: Vec<MonitorHandle> = target.available_monitors().collect();
    let all: Vec<Monitor> = handles
        .iter()
        .map(|h| Monitor {
            x: h.position().x,
            y: h.position().y,
            width: h.size().width,
            height: h.size().height,
            scale: h.scale_factor(),
            primary: primary.as_ref() == Some(h),
        })
        .collect();
    order(&all)
        .into_iter()
        .map(|i| (all[i].clone(), handles[i].clone()))
        .unzip()
}

fn reachable(server: &str) -> bool {
    let Some((host, port)) = host_port(server) else {
        return false;
    };
    let Ok(all) = (host.as_str(), port).to_socket_addrs() else {
        return false;
    };
    all.take(4)
        .any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(1500)).is_ok())
}
