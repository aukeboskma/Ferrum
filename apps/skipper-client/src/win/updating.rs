//! When the client updates itself, see [`crate::update`].
//!
//! Without a question only when nobody loses their screens: just after the start, or while
//! nobody is logged in. Otherwise the page on the first monitor says so and the operator
//! chooses the moment.

use super::{log, win32, App, Ev, Shown};
use crate::update::{Offer, Program};
use anyhow::{Context, Result};
use serde_json::json;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::event_loop::EventLoopProxy;

const LOOK_EVERY: Duration = Duration::from_secs(60);
/// After the start of the client nobody is at work with it yet.
const START: Duration = Duration::from_secs(30);
/// A page of somebody who is logged in reports itself every ten seconds.
const NOBODY: Duration = Duration::from_secs(60);
/// For the new program to open its windows.
const PATIENCE: Duration = Duration::from_secs(60);

/// The server to ask, with its approved certificate.
type From = Arc<Mutex<Option<(String, Option<String>)>>>;

pub struct Updating {
    program: Program,
    from: From,
    start: Instant,
    /// Last sign of somebody who is logged in.
    alive: Option<Instant>,
    ready: Option<Offer>,
    problem: Option<String>,
    told_old: bool,
    busy: bool,
}

impl Updating {
    pub fn new(program: Program) -> Updating {
        Updating {
            program,
            from: Default::default(),
            start: Instant::now(),
            alive: None,
            ready: None,
            problem: None,
            told_old: false,
            busy: false,
        }
    }

    /// A thread that asks the server.
    pub fn look(&self, proxy: EventLoopProxy<Ev>) {
        let (program, from) = (self.program.clone(), self.from.clone());
        std::thread::spawn(move || {
            let mut last: Option<(Instant, String)> = None;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some((server, approved)) = from.lock().ok().and_then(|f| f.clone()) else {
                    continue;
                };
                let known = |(at, s): &(Instant, String)| *s == server && at.elapsed() < LOOK_EVERY;
                if last.as_ref().is_some_and(known) {
                    continue;
                }
                let found = program
                    .look(&server, approved.as_deref())
                    .map_err(|e| format!("{e:#}"));
                last = Some((Instant::now(), server));
                if proxy.send_event(Ev::Update(found)).is_err() {
                    return;
                }
            }
        });
    }

    fn may_without_asking(&self) -> bool {
        self.start.elapsed() < START || self.alive.unwrap_or(self.start).elapsed() > NOBODY
    }
}

impl App {
    /// The server that the monitors show now is the one that hands out updates.
    pub(super) fn update_from(&self) {
        let c = self.config();
        let server = self.servers.current().and_then(|i| c.servers.get(i));
        if let Ok(mut f) = self.updating.from.lock() {
            *f = server.map(|s| (s.clone(), c.trusted.get(s).cloned()));
        }
    }

    pub(super) fn update_found(&mut self, found: Result<Option<Offer>, String>) {
        let u = &mut self.updating;
        let (ready, problem) = match found {
            Ok(o) => (o, None),
            // What was there stays; the next look may work.
            Err(e) => (u.ready.take(), Some(e)),
        };
        if let Some(o) = ready.as_ref().filter(|o| u.ready.as_ref() != Some(o)) {
            if problem.is_none() {
                log::line(format!("version {} of the client is ready", o.version));
            }
        }
        if let Some(p) = problem.as_ref().filter(|p| u.problem.as_ref() != Some(p)) {
            log::line(format!("cannot update: {p}"));
        }
        (u.ready, u.problem) = (ready, problem);
    }

    /// Somebody is logged in: tell the page on the first monitor what there is.
    pub(super) fn update_alive(&mut self) {
        self.updating.alive = Some(Instant::now());
        let mut problems = self.refused_problems();
        problems.extend(
            self.updating
                .problem
                .iter()
                .map(|p| format!("cannot update: {p}")),
        );
        let state = json!({
            "ready": self.updating.ready.as_ref().map(|o| &o.version),
            "problem": (!problems.is_empty()).then(|| problems.join("; ")),
        });
        let first = self
            .views
            .iter()
            .find(|v| v.shown == Shown::Server && v.window.is_visible());
        if let Some(v) = first {
            let _ = v.web.evaluate_script(&format!(
                "if (window.skipperClient) {{ skipperClient.update = {state}; dispatchEvent(new Event('skipper-update')); }}"
            ));
        }
    }

    /// Every two seconds. The first time with windows tells the old program that all is well.
    pub(super) fn update_tick(&mut self) {
        if self.updating.busy || (self.views.is_empty() && self.setup.is_none()) {
            return;
        }
        if !self.updating.told_old {
            self.updating.told_old = true;
            self.updating.program.started();
        }
        let at_start = self.updating.start.elapsed() < START;
        if !at_start {
            self.updating.program.clean();
        }
        if self.setup.is_none() && self.updating.may_without_asking() {
            self.update_now();
        }
    }

    /// Go over to the new program. This one watches it and comes back when it does not work.
    pub(super) fn update_now(&mut self) {
        if self.updating.busy {
            return;
        }
        let Some(offer) = self.updating.ready.take() else {
            return;
        };
        let program = self.updating.program.clone();
        if let Err(e) = program.swap(&offer) {
            self.updating.problem = Some(format!("{e:#}"));
            log::line(format!("cannot update: {e:#}"));
            return;
        }
        log::line(format!("updating to version {}", offer.version));
        self.updating.busy = true;
        self.views.clear();
        self.setup = None;
        self.only_one = None;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            if let Err(e) = watch(&program, &offer) {
                log::line(format!("the update failed: {e:#}"));
                let back = program
                    .restore(&offer)
                    .and_then(|()| start(&program).map(drop));
                if let Err(e) = back {
                    log::line(format!("{e:#}"));
                    win32::error(&format!("{e:#}"));
                }
            }
            let _ = proxy.send_event(Ev::Leave);
        });
    }
}

/// The new program with the arguments of this one, but without opening the settings again.
fn start(program: &Program) -> Result<std::process::Child> {
    let args = std::env::args_os()
        .skip(1)
        .filter(|a| a != "--setup" && a != "--updated");
    Command::new(program.exe())
        .args(args)
        .arg("--updated")
        .spawn()
        .context("cannot start the program")
}

fn watch(program: &Program, offer: &Offer) -> Result<()> {
    let mut child = start(program)?;
    let begin = Instant::now();
    while begin.elapsed() < PATIENCE {
        if program.has_started(offer) {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            anyhow::bail!("version {} stopped ({status})", offer.version);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    child.kill()?;
    child.wait()?;
    anyhow::bail!("version {} does not open its windows", offer.version)
}
