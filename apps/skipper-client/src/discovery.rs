//! Finds the Skipper servers on this network.
//!
//! One question to the multicast address of mDNS, which servers answer by themselves
//! (`apps/skipper-runtime/src/discovery.rs`). No list of addresses or ports is tried: old PLCs
//! on the same network can fall over from that. The question leaves from an ordinary port, so
//! the answers come straight back (RFC 6762, 6.7) and the client does not have to listen on
//! port 5353, for which the Windows firewall wants an administrator.
//!
//! Anybody on the network can answer. What is found is therefore only a suggestion: the user
//! chooses it, and the certificate is checked as for an address that was typed in.

use crate::config::origin_of;
use anyhow::{Context, Result};
use serde::Serialize;
use simple_dns::rdata::RData;
use simple_dns::{Name, Packet, Question, CLASS, QCLASS, QTYPE, TYPE};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const SERVICE: &str = "_skipper._tcp.local";
const MDNS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)), 5353);
/// When the question is asked (a packet may get lost), and how long answers are awaited.
const ASK_AT: [Duration; 2] = [Duration::ZERO, Duration::from_millis(1000)];
const WAIT: Duration = Duration::from_millis(2500);
/// More than any plant has; keeps the list usable when something on the network goes mad.
const MOST: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    /// As in the settings, such as `https://192.0.2.10:8443`.
    pub address: String,
    pub name: String,
    pub environment: String,
    /// `production`, `test`, `simulation` or empty.
    pub kind: String,
    /// `screen` or `plc`.
    pub role: String,
    #[serde(skip)]
    instance: String,
}

/// Ask on every network of this PC. Takes [`WAIT`]; screen servers come first.
pub fn search() -> Result<Vec<Found>> {
    let own: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .context("cannot list the networks of this PC")?
        .iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(a) => Some(a),
            IpAddr::V6(_) => None,
        })
        .collect();
    let asked: Vec<_> = own
        .into_iter()
        .map(|a| std::thread::spawn(move || ask(a, MDNS, WAIT)))
        .collect();
    let mut all = Vec::new();
    let (mut error, mut worked) = (None, false);
    for t in asked {
        // A network that is not connected must not hide what is on the others.
        match t.join() {
            Ok(Ok(found)) => {
                worked = true;
                all.extend(found);
            }
            Ok(Err(e)) => error = Some(e),
            Err(_) => {}
        }
    }
    match error {
        Some(e) if !worked => Err(e),
        _ => Ok(tidy(all)),
    }
}

/// Every server once, in a fixed order.
fn tidy(all: Vec<Found>) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for f in all {
        // On two networks of this PC the same server answers twice.
        if !out
            .iter()
            .any(|o| o.instance == f.instance || o.address == f.address)
        {
            out.push(f);
        }
    }
    out.sort_by_cached_key(|f| (f.role != "screen", f.name.to_lowercase(), f.address.clone()));
    out.truncate(MOST);
    out
}

fn ask(from: Ipv4Addr, to: SocketAddr, wait: Duration) -> Result<Vec<Found>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_multicast_if_v4(&from)?;
    socket.bind(&SocketAddr::from((from, 0)).into())?;
    let socket: UdpSocket = socket.into();
    let mut question = Packet::new_query(0);
    question.questions.push(Question::new(
        Name::new(SERVICE)?,
        QTYPE::TYPE(TYPE::PTR),
        QCLASS::CLASS(CLASS::IN),
        false,
    ));
    let question = question.build_bytes_vec()?;
    let start = Instant::now();
    let (mut asked, mut found, mut buf) = (0, Vec::new(), [0u8; 9000]);
    while start.elapsed() < wait && found.len() < MOST {
        if ASK_AT.get(asked).is_some_and(|t| start.elapsed() >= *t) {
            socket.send_to(&question, to)?;
            asked += 1;
        }
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        // Also an error: on Windows it may be about an earlier packet.
        if let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) {
            for f in answer(&buf[..n], *from.ip()) {
                if !found.contains(&f) {
                    found.push(f);
                }
            }
        }
    }
    Ok(found)
}

/// The servers in an answer that came from `from`.
fn answer(packet: &[u8], from: Ipv4Addr) -> Vec<Found> {
    let Ok(p) = Packet::parse(packet) else {
        return Vec::new();
    };
    let records = || p.answers.iter().chain(&p.additional_records);
    let same = |a: &Name, b: &str| a.to_string().eq_ignore_ascii_case(b);
    let mut out = Vec::new();
    for r in records() {
        let RData::PTR(instance) = &r.rdata else {
            continue;
        };
        if !same(&r.name, SERVICE) {
            continue;
        }
        let instance = instance.0.to_string();
        let mut srv = None;
        let mut txt = HashMap::new();
        for r in records().filter(|r| same(&r.name, &instance)) {
            match &r.rdata {
                RData::SRV(s) => srv = Some((s.port, s.target.to_string())),
                RData::TXT(t) => txt = t.attributes(),
                _ => {}
            }
        }
        let Some((port, host)) = srv else { continue };
        let get = |k: &str| txt.get(k).cloned().flatten().unwrap_or_default();
        let addresses: Vec<Ipv4Addr> = records()
            .filter(|r| same(&r.name, &host))
            .filter_map(|r| match &r.rdata {
                RData::A(a) => Some(Ipv4Addr::from(a.address)),
                _ => None,
            })
            .collect();
        // The address that just worked, unless something passed the answer on from another
        // network (an mDNS reflector).
        let ip = match addresses.first() {
            Some(first) if !addresses.contains(&from) => *first,
            _ => from,
        };
        let scheme = if get("tls") == "0" { "http" } else { "https" };
        let address = match get("url") {
            u if u.is_empty() => format!("{scheme}://{ip}:{port}"),
            u => u,
        };
        let Some(address) = origin_of(&address) else {
            continue;
        };
        out.push(Found {
            address,
            name: text(&get("name")),
            environment: text(&get("env")),
            kind: text(&get("kind")),
            role: text(&get("role")),
            instance: instance.to_ascii_lowercase(),
        });
    }
    out
}

/// Text from the network, fit for one line on the screen.
fn text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use simple_dns::rdata::{A, PTR, SRV, TXT};
    use simple_dns::ResourceRecord;

    const FROM: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 10);

    fn packet(instance: &str, port: u16, txt: &[(&str, &str)], ip: Option<Ipv4Addr>) -> Vec<u8> {
        let full = format!("{instance}.{SERVICE}");
        let host = format!("{instance}.local");
        let name = |s: &str| Name::new(s).expect("name").into_owned();
        let record = |n: &str, r| ResourceRecord::new(name(n), CLASS::IN, 10, r);
        let mut t = TXT::new();
        for (k, v) in txt {
            t.add_attribute(k, Some(v.as_bytes())).expect("txt");
        }
        let mut p = Packet::new_reply(0);
        p.answers
            .push(record(SERVICE, RData::PTR(PTR(name(&full)))));
        let srv = SRV {
            priority: 0,
            weight: 0,
            port,
            target: name(&host),
        };
        p.additional_records.push(record(&full, RData::SRV(srv)));
        p.additional_records.push(record(&full, RData::TXT(t)));
        if let Some(ip) = ip {
            let a = A { address: ip.into() };
            p.additional_records.push(record(&host, RData::A(a)));
        }
        p.build_bytes_vec_compressed().expect("packet")
    }

    #[test]
    fn reads_an_answer() {
        let txt = [
            ("name", "scherm-1"),
            ("env", "Productie\n<b>"),
            ("kind", "production"),
            ("role", "screen"),
            ("tls", "1"),
        ];
        let f = answer(&packet("scherm-1-8443", 8443, &txt, Some(FROM)), FROM);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].address, "https://192.0.2.10:8443");
        assert_eq!(
            (f[0].name.as_str(), f[0].environment.as_str()),
            ("scherm-1", "Productie<b>")
        );
        // Without its address in the answer: where it came from.
        let f = answer(&packet("a", 8080, &[("tls", "0")], None), FROM);
        assert_eq!(f[0].address, "http://192.0.2.10:8080");
        // Passed on from another network.
        let far = Ipv4Addr::new(198, 51, 100, 7);
        let f = answer(&packet("a", 8443, &[], Some(far)), FROM);
        assert_eq!(f[0].address, "https://198.51.100.7:8443");
        let url = |u| answer(&packet("a", 8443, &[("url", u)], None), FROM);
        assert_eq!(
            url("https://scada.example/")[0].address,
            "https://scada.example"
        );
        assert!(url("javascript:alert(1)").is_empty());
        assert!(url("https://scada.example@evil.example").is_empty());
    }

    #[test]
    fn survives_nonsense() {
        let good = packet("a", 8443, &[("name", "x")], Some(FROM));
        for n in 0..good.len() {
            answer(&good[..n], FROM);
            for v in [0, 0x3f, 0xc0, 0xff] {
                let mut bad = good.clone();
                bad[n] = v;
                answer(&bad, FROM);
            }
        }
        // Somebody else's service.
        let mut p = Packet::new_reply(0);
        p.answers.push(ResourceRecord::new(
            Name::new_unchecked("_ipp._tcp.local"),
            CLASS::IN,
            10,
            RData::PTR(PTR(Name::new_unchecked("printer._ipp._tcp.local"))),
        ));
        assert!(answer(&p.build_bytes_vec().expect("packet"), FROM).is_empty());
    }

    #[test]
    fn screen_servers_first_and_each_server_once() {
        let f = |name: &str, role: &str, ip: u8| Found {
            address: format!("https://192.0.2.{ip}:8443"),
            name: name.into(),
            environment: String::new(),
            kind: String::new(),
            role: role.into(),
            instance: name.into(),
        };
        let list = tidy(vec![
            f("plc-1a", "plc", 1),
            f("scherm-2", "screen", 3),
            f("scherm-1", "screen", 2),
            f("scherm-1", "screen", 4),
        ]);
        let names: Vec<_> = list.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["scherm-1", "scherm-2", "plc-1a"]);
        assert_eq!(list[0].address, "https://192.0.2.2:8443");
    }

    #[test]
    fn asks_and_waits() {
        let server = UdpSocket::bind("127.0.0.1:0").expect("bind");
        let to = server.local_addr().expect("address");
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 1500];
            let (n, from) = server.recv_from(&mut buf).expect("question");
            let q = Packet::parse(&buf[..n]).expect("packet");
            assert_eq!(q.questions[0].qname.to_string(), SERVICE);
            server.send_to(b"nonsense", from).expect("send");
            let a = packet("a", 8443, &[("role", "screen")], None);
            server.send_to(&a, from).expect("send");
        });
        let found = ask(Ipv4Addr::LOCALHOST, to, Duration::from_millis(400)).expect("ask");
        t.join().expect("server");
        assert_eq!(found[0].address, "https://127.0.0.1:8443");
    }

    /// With a runtime on this network: `cargo test -p skipper-client -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a running server"]
    fn finds_a_running_server() {
        let found = search().expect("search");
        println!("{found:#?}");
        assert!(!found.is_empty());
    }
}
