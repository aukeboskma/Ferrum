//! Which server the monitors show.
//!
//! The client stays with a server as long as it answers. It goes to another one when the
//! server is gone for [`GONE`], or when it says that it is the standby node while another
//! server answers. It does not go back by itself: that would load all screens again.

use std::time::{Duration, Instant};

/// Short enough for an operator, long enough for a restart of the network.
pub const GONE: Duration = Duration::from_secs(6);
/// A node that has just started is standby for a moment; and never switch back and forth.
const STANDBY: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq)]
pub enum Action {
    /// Load the screens from this server.
    Go(usize),
    /// No server answers: say so on every monitor.
    Lost,
}

#[derive(Debug, Default)]
pub struct Servers {
    current: Option<usize>,
    last_ok: Option<Instant>,
    standby_since: Option<Instant>,
    lost: bool,
}

impl Servers {
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    fn go(&mut self, i: usize, now: Instant) -> Option<Action> {
        *self = Servers {
            current: Some(i),
            last_ok: Some(now),
            standby_since: None,
            lost: false,
        };
        Some(Action::Go(i))
    }

    /// `up[i]`: server i accepts a connection and does not hang.
    pub fn probed(&mut self, up: &[bool], now: Instant) -> Option<Action> {
        let other = |not: Option<usize>| (0..up.len()).find(|&i| up[i] && Some(i) != not);
        let Some(c) = self.current else {
            return match other(None) {
                Some(i) => self.go(i, now),
                None if self.lost => None,
                None => {
                    self.lost = true;
                    Some(Action::Lost)
                }
            };
        };
        if up.get(c) == Some(&true) {
            self.last_ok = Some(now);
            if self.lost {
                return self.go(c, now);
            }
            let long = self.standby_since.is_some_and(|t| now - t >= STANDBY);
            return match other(Some(c)) {
                Some(i) if long => self.go(i, now),
                _ => None,
            };
        }
        if self.last_ok.is_some_and(|t| now - t < GONE) {
            return None;
        }
        match other(Some(c)) {
            Some(i) => self.go(i, now),
            None if self.lost => None,
            None => {
                self.lost = true;
                Some(Action::Lost)
            }
        }
    }

    /// The screens tell which role their server has.
    pub fn role(&mut self, standby: bool, now: Instant) {
        self.standby_since = standby.then(|| self.standby_since.unwrap_or(now));
    }
}

/// How often a server must answer a question; in between a connection is enough.
const ASK: Duration = Duration::from_secs(10);
/// Questions in a row without an answer before a server counts as hanging.
const HANGS: u8 = 2;

/// Whether a server that accepts connections also does something with them.
#[derive(Debug, Default)]
pub struct Health {
    asked: Option<Instant>,
    missed: u8,
}

impl Health {
    /// Time to ask something? After a missed answer again at once.
    pub fn due(&self, now: Instant) -> bool {
        self.missed > 0 || self.asked.is_none_or(|t| now - t >= ASK)
    }

    pub fn asked(&mut self, answers: bool, now: Instant) {
        self.asked = Some(now);
        self.missed = if answers {
            0
        } else {
            self.missed.saturating_add(1)
        };
    }

    /// No connection at all: ask as soon as there is one again.
    pub fn gone(&mut self) {
        self.asked = None;
    }

    pub fn hangs(&self) -> bool {
        self.missed >= HANGS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_to_the_other_server_and_stays_there() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut x = Servers::default();
        assert_eq!(x.probed(&[true, true], s(0)), Some(Action::Go(0)));
        assert_eq!(x.probed(&[true, true], s(2)), None);
        assert_eq!(x.probed(&[false, true], s(4)), None, "may be a hiccup");
        assert_eq!(x.probed(&[true, true], s(6)), None);
        assert_eq!(x.probed(&[false, true], s(10)), None);
        assert_eq!(x.probed(&[false, true], s(12)), Some(Action::Go(1)));
        assert_eq!(x.probed(&[true, true], s(14)), None, "no going back");
    }

    #[test]
    fn says_so_once_when_everything_is_gone() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut x = Servers::default();
        assert_eq!(x.probed(&[false], s(0)), Some(Action::Lost));
        assert_eq!(x.probed(&[false], s(2)), None);
        assert_eq!(x.probed(&[true], s(4)), Some(Action::Go(0)));
        assert_eq!(x.probed(&[false], s(11)), Some(Action::Lost));
        assert_eq!(x.probed(&[false], s(20)), None);
        assert_eq!(x.probed(&[true], s(22)), Some(Action::Go(0)), "loads again");
    }

    #[test]
    fn leaves_a_standby_node() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut x = Servers::default();
        x.probed(&[true, true], s(0));
        x.role(true, s(1));
        x.role(true, s(11));
        assert_eq!(x.probed(&[true, true], s(12)), None);
        assert_eq!(x.probed(&[true, false], s(22)), None, "nowhere to go");
        assert_eq!(x.probed(&[true, true], s(24)), Some(Action::Go(1)));
        x.role(true, s(25));
        x.role(false, s(30));
        assert_eq!(x.probed(&[true, true], s(60)), None);
    }

    #[test]
    fn one_missed_answer_is_not_hanging() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut h = Health::default();
        assert!(h.due(t));
        h.asked(true, t);
        assert!(!h.due(s(9)) && h.due(s(10)));
        h.asked(false, s(10));
        assert!(!h.hangs() && h.due(s(12)));
        h.asked(true, s(12));
        assert!(!h.due(s(14)));
        h.asked(false, s(22));
        h.asked(false, s(24));
        assert!(h.hangs());
        h.gone();
        assert!(h.hangs(), "a connection alone is not enough to come back");
        h.asked(true, s(30));
        assert!(!h.hangs());
    }
}
