//! Load of the MQTT broker on this VM, from what Mosquitto publishes about itself below
//! `$SYS`: clients, messages and bytes per second, and messages it had to throw away.
//!
//! Mosquitto sends its counters every ten seconds, and only those that changed; the uptime
//! comes first and always changes. So when the uptime arrives, the counters of the round
//! before it are complete, and two of those rounds make a rate.

use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS, SubscribeFilter};
use serde::Deserialize;
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `broker` in `agent.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerConfig {
    /// On this VM itself, so not encrypted: `127.0.0.1:1883`.
    pub address: String,
    pub user: String,
    pub password: String,
}

const UPTIME: &str = "uptime";
/// What is counted since the start of the broker, with the name of its rate.
const COUNTERS: &[(&str, &str)] = &[
    ("publish/messages/received", "in_s"),
    ("publish/messages/sent", "out_s"),
    ("publish/messages/dropped", "dropped_s"),
    ("bytes/received", "in_kbs"),
    ("bytes/sent", "out_kbs"),
];
const SENT: usize = 1;
/// What is as it is now.
const GAUGES: &[(&str, &str)] = &[
    ("clients/connected", "clients"),
    ("subscriptions/count", "subscriptions"),
    ("retained messages/count", "retained"),
];
/// Three rounds of Mosquitto without anything.
const SILENT: Duration = Duration::from_secs(35);
const WAIT: Duration = Duration::from_secs(5);

/// The counters of one round.
#[derive(Debug, Clone, Default)]
struct Round {
    uptime: f64,
    counters: Vec<f64>,
    /// Messages to this agent in the round.
    own: f64,
}

#[derive(Debug, Default)]
struct Figures {
    now: HashMap<String, f64>,
    version: String,
    own: f64,
    last: Option<Round>,
    rates: Vec<f64>,
}

impl Figures {
    /// One message; `topic` is without `$SYS/broker/`.
    fn take(&mut self, topic: &str, text: &str) {
        if topic == "version" {
            self.version = text.trim_start_matches("mosquitto version ").to_string();
            return;
        }
        // The uptime is sent as `1234 seconds`.
        let number = text.split(' ').next().and_then(|n| n.parse::<f64>().ok());
        let Some(number) = number else { return };
        if topic == UPTIME {
            self.round();
        }
        self.own += 1.0;
        self.now.insert(topic.to_string(), number);
    }

    fn round(&mut self) {
        let Some(uptime) = self.now.get(UPTIME).copied() else {
            return;
        };
        let of = |(topic, _): &(&str, &str)| self.now.get(*topic).copied().unwrap_or(0.0);
        let new = Round {
            uptime,
            counters: COUNTERS.iter().map(of).collect(),
            own: std::mem::take(&mut self.own),
        };
        if let Some(old) = self.last.as_ref().filter(|o| o.uptime < new.uptime) {
            let time = new.uptime - old.uptime;
            let rate = |(i, (a, b)): (usize, (&f64, &f64))| {
                // The figures themselves are messages too.
                let own = if i == SENT { old.own } else { 0.0 };
                (b - a - own).max(0.0) / time
            };
            let both = old.counters.iter().zip(&new.counters);
            self.rates = both.enumerate().map(rate).collect();
        }
        self.last = Some(new);
    }

    fn json(&self) -> Json {
        let mut out = Map::new();
        for (topic, name) in GAUGES {
            if let Some(v) = self.now.get(*topic) {
                // Without this agent.
                let own = f64::from(u8::from(*name == "clients"));
                out.insert((*name).into(), json!((v - own).max(0.0)));
            }
        }
        for ((_, name), rate) in COUNTERS.iter().zip(&self.rates) {
            let v = if name.ends_with("kbs") {
                rate / 1024.0
            } else {
                *rate
            };
            out.insert((*name).into(), json!((v * 10.0).round() / 10.0));
        }
        if let Some(v) = self.now.get("publish/messages/dropped") {
            out.insert("dropped".into(), json!(v));
        }
        out.insert("version".into(), json!(self.version));
        Json::Object(out)
    }
}

#[derive(Default)]
struct State {
    figures: Figures,
    heard: Option<Instant>,
    error: Option<String>,
}

/// Follows the broker in the background.
pub struct Broker {
    state: Arc<Mutex<State>>,
    started: Instant,
}

impl Broker {
    pub fn start(cfg: BrokerConfig) -> Broker {
        let state = Arc::new(Mutex::new(State::default()));
        tokio::spawn(follow(cfg, state.clone()));
        Broker {
            state,
            started: Instant::now(),
        }
    }

    /// `Null`: not known yet. `Err` holds the reason that the broker cannot be read.
    pub fn read(&self) -> Result<Json, String> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = &s.error {
            return Err(e.clone());
        }
        match s.heard {
            Some(t) if t.elapsed() < SILENT => Ok(s.figures.json()),
            None if self.started.elapsed() < SILENT => Ok(Json::Null),
            _ => Err("the broker sends no figures".into()),
        }
    }
}

/// For the trends: only what is a number.
pub fn trend(figures: &Json, flat: &mut Map<String, Json>) {
    for (k, v) in figures.as_object().into_iter().flatten() {
        if v.is_number() && k != "dropped" {
            flat.insert(format!("mqtt_{k}"), v.clone());
        }
    }
}

async fn follow(cfg: BrokerConfig, state: Arc<Mutex<State>>) {
    let change = |f: &mut dyn FnMut(&mut State)| {
        f(&mut state.lock().unwrap_or_else(|e| e.into_inner()));
    };
    loop {
        let error = connection(&cfg, &change).await;
        change(&mut |s| {
            *s = State {
                error: Some(error.clone()),
                ..State::default()
            }
        });
        tokio::time::sleep(WAIT).await;
    }
}

/// One connection, until it breaks; returns why.
async fn connection(cfg: &BrokerConfig, change: &impl Fn(&mut dyn FnMut(&mut State))) -> String {
    let Some((host, port)) = cfg
        .address
        .rsplit_once(':')
        .and_then(|(h, p)| Some((h, p.parse().ok()?)))
    else {
        return format!("`{}` is not like 127.0.0.1:1883", cfg.address);
    };
    let mut o = MqttOptions::new("skipper-agent", host, port);
    o.set_keep_alive(Duration::from_secs(15));
    o.set_credentials(cfg.user.clone(), cfg.password.clone());
    let (client, mut events) = AsyncClient::new(o, 10);
    let topics = [(UPTIME, ""), ("version", "")];
    let topics = topics.iter().chain(COUNTERS).chain(GAUGES);
    let filters: Vec<_> = topics
        .map(|(t, _)| SubscribeFilter::new(format!("$SYS/broker/{t}"), QoS::AtMostOnce))
        .collect();
    loop {
        match events.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                if let Err(e) = client.try_subscribe_many(filters.clone()) {
                    return e.to_string();
                }
            }
            Ok(Event::Incoming(Packet::Publish(p))) => {
                let topic = p.topic.trim_start_matches("$SYS/broker/");
                let text = String::from_utf8_lossy(&p.payload);
                change(&mut |s| {
                    s.error = None;
                    s.heard = Some(Instant::now());
                    s.figures.take(topic, &text);
                });
            }
            Ok(_) => {}
            Err(e) => return e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_from_two_rounds() {
        let mut f = Figures::default();
        f.take("version", "mosquitto version 2.0.18");
        let round = |f: &mut Figures, uptime: &str, received: &str, sent: &str| {
            f.take(UPTIME, uptime);
            f.take("clients/connected", "3");
            f.take("publish/messages/received", received);
            f.take("publish/messages/sent", sent);
        };
        round(&mut f, "10 seconds", "100", "1000");
        round(&mut f, "20 seconds", "600", "2004");
        assert!(f.json().get("in_s").is_none(), "one complete round");
        round(&mut f, "30 seconds", "600", "2008");
        let j = f.json();
        assert_eq!(j["in_s"], json!(50.0));
        // Four of the messages were for this agent.
        assert_eq!(j["out_s"], json!(100.0));
        assert_eq!(j["clients"], json!(2.0));
        assert_eq!(j["version"], json!("2.0.18"));
        round(&mut f, "40 seconds", "600", "2012");
        assert_eq!(f.json()["in_s"], json!(0.0));
        // The broker started again: no negative rate.
        round(&mut f, "3 seconds", "5", "5");
        round(&mut f, "13 seconds", "25", "9");
        assert_eq!(f.json()["in_s"], json!(0.0));
        round(&mut f, "23 seconds", "25", "13");
        assert_eq!(f.json()["in_s"], json!(2.0));

        let mut flat = Map::new();
        trend(&f.json(), &mut flat);
        assert_eq!(flat["mqtt_in_s"], json!(2.0));
        assert!(!flat.contains_key("mqtt_version"));
    }
}
