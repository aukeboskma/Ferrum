//! A device that speaks SNMP 1 and 2c, for tests and for trying Skipper without a switch
//! or a UPS (`cargo run -p skipper-snmp --example demo_devices`).
#![allow(dead_code)] // each user takes a part

use skipper_snmp::address::parse_oid;
use skipper_snmp::names;
use snmp2::{MessageType, Pdu};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::net::UdpSocket;

#[derive(Debug, Clone)]
pub enum V {
    Int(i64),
    C32(u32),
    C64(u64),
    Gauge(u32),
    Ticks(u32),
    Text(&'static str),
    Oid(&'static str),
    /// Hundredths of a second since the device started.
    Uptime,
    /// A counter of 64 bits that goes up by this much a second.
    Runs(u64),
}

pub fn oid(text: &str) -> Vec<u64> {
    let (name, index) = text.split_once('.').unwrap_or((text, ""));
    let full = match names::number(name) {
        Some(base) => format!("{base}.{index}"),
        None => text.to_string(),
    };
    parse_oid(&full).unwrap_or_else(|| panic!("{text}"))
}

#[derive(Default)]
struct State {
    objects: BTreeMap<Vec<u64>, V>,
    started: Option<Instant>,
    /// Do not answer.
    silent: bool,
    /// Ignore this many questions, as when messages get lost.
    lose: u32,
    questions: u64,
}

#[derive(Clone)]
pub struct Agent {
    pub addr: SocketAddr,
    state: Arc<Mutex<State>>,
}

impl Agent {
    /// Listen on `at`; port 0 takes a free one. Only `community` gets an answer.
    pub async fn start(at: &str, community: &'static str) -> Agent {
        let socket = UdpSocket::bind(at).await.expect("bind");
        let addr = socket.local_addr().expect("address");
        let state = Arc::new(Mutex::new(State {
            started: Some(Instant::now()),
            ..Default::default()
        }));
        let own = state.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65_535];
            while let Ok((n, from)) = socket.recv_from(&mut buf).await {
                let reply = {
                    let mut s = own.lock().expect("lock");
                    s.answer(&buf[..n], community)
                };
                if let Some(r) = reply {
                    let _ = socket.send_to(&r, from).await;
                }
            }
        });
        Agent { addr, state }
    }

    pub fn set(&self, object: &str, v: V) {
        self.state
            .lock()
            .expect("lock")
            .objects
            .insert(oid(object), v);
    }

    pub fn remove(&self, object: &str) {
        self.state
            .lock()
            .expect("lock")
            .objects
            .remove(&oid(object));
    }

    pub fn silent(&self, on: bool) {
        self.state.lock().expect("lock").silent = on;
    }

    pub fn lose(&self, n: u32) {
        self.state.lock().expect("lock").lose = n;
    }

    pub fn restart(&self) {
        self.state.lock().expect("lock").started = Some(Instant::now());
    }

    pub fn questions(&self) -> u64 {
        self.state.lock().expect("lock").questions
    }

    /// A switch with `ports` ports of 1 Gbit/s; the odd ones are up.
    pub fn switch(&self, name: &'static str, ports: u32) {
        self.system(name, "Demo switch, 24 ports", "Control room, cabinet 1");
        self.set("ifNumber.0", V::Int(i64::from(ports) + 1));
        for i in 1..=ports {
            let up = i % 2 == 1;
            let p = |c: &str| format!("{c}.{i}");
            self.set(&p("ifType"), V::Int(6));
            self.set(
                &p("ifName"),
                V::Text(Box::leak(format!("P{i}").into_boxed_str())),
            );
            self.set(&p("ifAdminStatus"), V::Int(1));
            self.set(&p("ifOperStatus"), V::Int(if up { 1 } else { 2 }));
            self.set(&p("ifHighSpeed"), V::Gauge(if up { 1000 } else { 0 }));
            let speed = if up { u64::from(i) * 250_000 } else { 0 };
            self.set(&p("ifHCInOctets"), V::Runs(speed));
            self.set(&p("ifHCOutOctets"), V::Runs(speed / 3));
            self.set(&p("ifInErrors"), V::C32(0));
            self.set(&p("ifOutErrors"), V::C32(0));
        }
        // The switch itself has a number too; that is no plug.
        self.set(&format!("ifType.{}", ports + 1), V::Int(53));
        self.set(&format!("ifName.{}", ports + 1), V::Text("vlan1"));
        self.set(&format!("ifOperStatus.{}", ports + 1), V::Int(1));
    }

    fn system(&self, name: &'static str, what: &'static str, at: &'static str) {
        self.set("sysDescr.0", V::Text(what));
        self.set("sysUpTime.0", V::Uptime);
        self.set("sysName.0", V::Text(name));
        self.set("sysLocation.0", V::Text(at));
    }

    pub fn ups(&self, name: &'static str) {
        self.system(name, "Demo UPS 3000 VA", "Control room, cabinet 2");
        self.set("upsIdentModel.0", V::Text("Demo UPS"));
        self.set("ifType.1", V::Int(6));
        self.set("ifOperStatus.1", V::Int(1));
        self.set("upsInputVoltage.1", V::Int(231));
        self.set("upsOutputPercentLoad.1", V::Int(34));
        self.set("upsBatteryTemperature.0", V::Int(24));
        self.mains(true);
    }

    pub fn mains(&self, on: bool) {
        self.set("upsBatteryStatus.0", V::Int(2));
        self.set("upsOutputSource.0", V::Int(if on { 3 } else { 5 }));
        self.set("upsSecondsOnBattery.0", V::Int(if on { 0 } else { 42 }));
        self.set(
            "upsEstimatedChargeRemaining.0",
            V::Int(if on { 100 } else { 87 }),
        );
        self.set(
            "upsEstimatedMinutesRemaining.0",
            V::Int(if on { 48 } else { 39 }),
        );
    }
}

impl State {
    fn answer(&mut self, message: &[u8], community: &str) -> Option<Vec<u8>> {
        let q = Pdu::from_bytes(message).ok()?;
        self.questions += 1;
        if self.silent || q.community != community.as_bytes() {
            return None;
        }
        if self.lose > 0 {
            self.lose -= 1;
            return None;
        }
        let v1 = q.version().ok()? as i64 == 0;
        let asked: Vec<Vec<u64>> = q
            .varbinds
            .clone()
            .filter_map(|(o, _)| Some(o.iter()?.collect()))
            .collect();
        let mut out: Vec<(Vec<u64>, Option<V>)> = Vec::new();
        let after = |o: &[u64]| {
            let next = self
                .objects
                .range(o.to_vec()..)
                .find(|(k, _)| k.as_slice() != o);
            next.map(|(k, v)| (k.clone(), v.clone()))
        };
        for o in &asked {
            match q.message_type {
                MessageType::GetRequest => out.push((o.clone(), self.objects.get(o).cloned())),
                MessageType::GetBulkRequest if !v1 => {
                    let mut at = o.clone();
                    for _ in 0..q.error_index {
                        let Some((k, v)) = after(&at) else {
                            out.push((at.clone(), None));
                            break;
                        };
                        at.clone_from(&k);
                        out.push((k, Some(v)));
                    }
                }
                _ => match after(o) {
                    Some((k, v)) => out.push((k, Some(v))),
                    None => out.push((o.clone(), None)),
                },
            }
        }
        // Version 1 refuses the whole question, and has no counters of 64 bits.
        let wrong = |v: &Option<V>| matches!(v, None | Some(V::C64(_) | V::Runs(_)));
        let bad = out.iter().position(|(_, v)| wrong(v)).filter(|_| v1);
        let error = bad.map(|i| i as i64 + 1);
        if error.is_some() {
            out = asked.into_iter().map(|o| (o, None)).collect();
        }
        let age = self.started.map(|t| t.elapsed()).unwrap_or_default();
        let mut list = Vec::new();
        for (o, v) in &out {
            let v = match v {
                None if v1 => tlv(0x05, &[]),
                None if q.message_type == MessageType::GetRequest => tlv(0x81, &[]),
                None => tlv(0x82, &[]),
                Some(V::Int(v)) => int(0x02, *v),
                Some(V::C32(v)) => int(0x41, i64::from(*v)),
                Some(V::C64(v)) => int(0x46, *v as i64),
                Some(V::Gauge(v)) => int(0x42, i64::from(*v)),
                Some(V::Ticks(v)) => int(0x43, i64::from(*v)),
                Some(V::Uptime) => int(0x43, (age.as_millis() / 10) as i64),
                Some(V::Runs(v)) => int(0x46, (age.as_secs_f64() * *v as f64) as i64),
                Some(V::Text(t)) => tlv(0x04, t.as_bytes()),
                Some(V::Oid(t)) => number(&parse_oid(t).expect("oid")),
            };
            list.extend(tlv(0x30, &[number(o), v].concat()));
        }
        let pdu = [
            int(0x02, i64::from(q.req_id)),
            int(0x02, if error.is_some() { 2 } else { 0 }),
            int(0x02, error.unwrap_or(0)),
            tlv(0x30, &list),
        ]
        .concat();
        let message = [
            int(0x02, i64::from(!v1)),
            tlv(0x04, q.community),
            tlv(0xA2, &pdu),
        ]
        .concat();
        Some(tlv(0x30, &message))
    }
}

/// A part of a message: what it is, how long, and the bytes.
fn tlv(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match data.len() {
        n if n < 128 => out.push(n as u8),
        n => {
            out.push(0x82);
            out.extend((n as u16).to_be_bytes());
        }
    }
    out.extend(data);
    out
}

fn int(tag: u8, v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    // Leave out the bytes at the front that say nothing.
    let skip = (0..7)
        .take_while(|&i| (b[i] == 0 && b[i + 1] < 0x80) || (b[i] == 0xFF && b[i + 1] >= 0x80))
        .count();
    tlv(tag, &b[skip..])
}

fn number(oid: &[u64]) -> Vec<u8> {
    let mut out = vec![(oid[0] * 40 + oid[1]) as u8];
    for &v in &oid[2..] {
        let groups = (1..5).take_while(|g| v >> (7 * g) > 0).count();
        for g in (0..=groups).rev() {
            let more = if g > 0 { 0x80 } else { 0 };
            out.push((v >> (7 * g)) as u8 & 0x7F | more);
        }
    }
    tlv(0x06, &out)
}
