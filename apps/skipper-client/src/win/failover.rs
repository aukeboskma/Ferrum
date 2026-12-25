//! Everything around going to another server: how the servers are, their certificates while
//! there is still time, and taking the login along.

use super::{log, win32, App, Ev, Pending, EVERY};
use crate::config::host_port;
use crate::fetch;
use crate::servers::Health;
use anyhow::Result;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tao::event_loop::EventLoopWindowTarget;

/// For a connection, and for an answer.
const CONNECT: Duration = Duration::from_millis(1500);
const ANSWER: Duration = Duration::from_secs(4);
/// The browser gets this long to take the login along.
const CARRY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub up: bool,
    /// Its certificate is not approved here; this is the fingerprint.
    pub refused: Option<String>,
}

/// Number of the list, and the servers with their approved certificates.
#[derive(Default, Clone)]
pub struct ProbeList {
    nr: u64,
    servers: Vec<(String, Option<String>)>,
}

/// What is known about one server between two rounds.
#[derive(Default)]
struct Known {
    health: Health,
    refused: Option<String>,
}

impl Known {
    fn probe(&mut self, server: &str, approved: Option<&str>) -> Probe {
        if !reachable(server) {
            self.health.gone();
            return Probe::default();
        }
        if self.health.due(Instant::now()) {
            let seen = fetch::look(server, approved, ANSWER);
            if seen.answers {
                self.refused = seen.refused;
            }
            let before = self.health.hangs();
            self.health.asked(seen.answers, Instant::now());
            if self.health.hangs() && !before {
                log::line(format!("{server} accepts a connection but does not answer"));
            }
        }
        Probe {
            up: !self.health.hangs(),
            refused: self.refused.clone(),
        }
    }
}

pub struct Failover {
    /// Server that the monitors showed last, also before a restart: its login goes along.
    last: Option<String>,
    file: PathBuf,
    switches: u64,
    /// The monitors still have to go to the current server.
    waiting: bool,
    /// Servers whose certificate is not approved here.
    refused: Vec<(String, String)>,
    /// Somebody just changed the settings, so also ask about the certificates of the servers
    /// that are not in use.
    asking: bool,
}

impl Failover {
    pub fn new(file: PathBuf) -> Failover {
        Failover {
            last: std::fs::read_to_string(&file).ok(),
            file,
            switches: 0,
            waiting: false,
            refused: Vec::new(),
            asking: false,
        }
    }

    pub fn ask(&mut self) {
        self.asking = true;
    }

    pub fn do_not_ask(&mut self) {
        self.asking = false;
    }
}

impl App {
    /// A thread that tries every server. The page itself tells the rest.
    pub(super) fn prober(&self) {
        let (list, proxy) = (self.probe_list.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let mut now = ProbeList::default();
            let mut known: Vec<Known> = Vec::new();
            loop {
                let l = list.lock().map(|l| l.clone()).unwrap_or_default();
                if l.nr != now.nr || l.servers != now.servers {
                    known = l.servers.iter().map(|_| Known::default()).collect();
                    now = l;
                }
                if !known.is_empty() {
                    let up = std::thread::scope(|s| {
                        let tries: Vec<_> = now
                            .servers
                            .iter()
                            .zip(&mut known)
                            .map(|((server, ok), k)| {
                                s.spawn(move || k.probe(server, ok.as_deref()))
                            })
                            .collect();
                        tries
                            .into_iter()
                            .map(|t| t.join().unwrap_or_default())
                            .collect()
                    });
                    if proxy.send_event(Ev::Probed(now.nr, up)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(EVERY);
            }
        });
    }

    /// Give the thread the servers of the settings.
    pub(super) fn probe_these(&self) {
        let c = self.config();
        let approved = |s: String| {
            let a = c.trusted.get(&s).cloned();
            (s, a)
        };
        if let Ok(mut l) = self.probe_list.lock() {
            *l = ProbeList {
                nr: self.probe,
                servers: c.servers.clone().into_iter().map(approved).collect(),
            };
        }
    }

    fn current(&self) -> Option<String> {
        let i = self.servers.current()?;
        self.config().servers.get(i).cloned()
    }

    /// All monitors to the current server, with the login of the one before it.
    pub(super) fn go_with_login(&mut self) {
        let Some(to) = self.current() else { return };
        let from = self.failover.last.replace(to.clone());
        let _ = std::fs::write(&self.failover.file, &to);
        self.failover.switches += 1;
        self.failover.waiting = true;
        let nr = self.failover.switches;
        let host = |s: &str| host_port(s).map(|(h, _)| h);
        // Only between servers that somebody chose here, and never from https to http.
        let from = from.filter(|f| {
            self.config().servers.contains(f)
                && host(f) != host(&to)
                && (to.starts_with("https://") || !f.starts_with("https://"))
        });
        match (from, self.views.first()) {
            (Some(from), Some(v)) => {
                let (proxy, late) = (self.proxy.clone(), self.proxy.clone());
                // The screens matter more than the login.
                std::thread::spawn(move || {
                    std::thread::sleep(CARRY);
                    let _ = late.send_event(Ev::LoginThere(nr));
                });
                win32::carry_login(&v.web, &from, &to, move || {
                    let _ = proxy.send_event(Ev::LoginThere(nr));
                });
            }
            _ => self.login_there(nr),
        }
    }

    pub(super) fn login_there(&mut self, nr: u64) {
        if nr == self.failover.switches && std::mem::take(&mut self.failover.waiting) {
            for n in 0..self.views.len() {
                self.load(n);
            }
        }
    }

    /// Certificates that nobody approved here. That of the current server shows on the
    /// monitors; for the others there is still time.
    pub(super) fn certificates(
        &mut self,
        probes: Vec<Probe>,
        target: &EventLoopWindowTarget<Ev>,
    ) -> Result<()> {
        let c = self.config();
        let refused: Vec<_> = c
            .servers
            .iter()
            .zip(probes)
            .filter_map(|(s, p)| Some((s.clone(), p.refused?)))
            // Approved while the thread was asking.
            .filter(|(s, f)| c.trusted.get(s) != Some(f))
            .collect();
        for (s, f) in &refused {
            if !self.failover.refused.iter().any(|(a, b)| (a, b) == (s, f)) {
                log::line(format!("certificate of {s} is not approved yet: {f}"));
            }
        }
        self.failover.refused = refused;
        if self.failover.refused.is_empty() {
            self.failover.asking = false;
        }
        if self.failover.asking && self.setup.is_none() && self.cert.is_none() {
            self.show_refused();
            if self.cert.is_some() {
                self.open_setup(target)?;
            }
        }
        Ok(())
    }

    /// Let the settings window show a certificate of a server that is not in use.
    pub(super) fn show_refused(&mut self) {
        let current = self.current();
        let busy = |s: &String| current.as_ref() == Some(s);
        if self.cert.is_some() || self.failover.refused.iter().any(|(s, _)| busy(s)) {
            return;
        }
        if let Some((server, fingerprint)) = self.failover.refused.first().cloned() {
            self.cert = Some(Pending {
                changed: self.config().trusted.contains_key(&server),
                server,
                fingerprint,
            });
        }
    }

    /// The certificate that was just approved is of a server that is not in use.
    pub(super) fn approved_other(&mut self) -> bool {
        let Some(server) = self.cert.as_ref().map(|c| c.server.clone()) else {
            return false;
        };
        if self.current().is_none_or(|c| c == server) || self.views.is_empty() {
            return false;
        }
        self.cert = None;
        self.failover.refused.retain(|(s, _)| *s != server);
        self.probe_these();
        true
    }

    /// For the list of workstations, so an engineer sees it before it is needed.
    pub(super) fn refused_problems(&self) -> Vec<String> {
        self.failover
            .refused
            .iter()
            .map(|(s, _)| format!("the certificate of {s} is not approved on this PC"))
            .collect()
    }
}

fn reachable(server: &str) -> bool {
    let Some((host, port)) = host_port(server) else {
        return false;
    };
    let Ok(all) = (host.as_str(), port).to_socket_addrs() else {
        return false;
    };
    all.take(4)
        .any(|a| TcpStream::connect_timeout(&a, CONNECT).is_ok())
}
