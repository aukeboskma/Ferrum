//! A small lighting router: lamps, groups, scenes and a panel, as the manual describes it.
//! Also used by `examples/demo_router.rs`.
#![allow(dead_code)] // not everyone uses everything

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

pub struct Device {
    /// `None` for a panel: it has no level.
    pub level: Option<f64>,
    pub state: u32,
}

#[derive(Default)]
pub struct World {
    /// By address, `1.1.1.5`.
    pub devices: BTreeMap<String, Device>,
    pub groups: BTreeMap<u16, (String, Vec<String>)>,
    /// Group, block, scene: name and level.
    pub scenes: BTreeMap<(u16, u8, u8), (String, f64)>,
    /// What the last command was, per group and block.
    pub last: BTreeMap<(u16, u8), u16>,
    /// Everything received.
    pub log: Vec<String>,
    /// Answer nothing.
    pub mute: bool,
    /// Longest answer; the rest comes in parts.
    pub part: usize,
    pub delay: Duration,
}

impl World {
    pub fn lamp(&mut self, address: &str, level: f64) {
        let d = Device {
            level: Some(level),
            state: 0,
        };
        self.devices.insert(address.into(), d);
    }

    pub fn group(&mut self, group: u16, name: &str, members: &[&str]) {
        let m = members.iter().map(ToString::to_string).collect();
        self.groups.insert(group, (name.into(), m));
    }

    fn set(&mut self, group: u16, level: f64) {
        let Some((_, members)) = self.groups.get(&group) else {
            return;
        };
        for m in members {
            if let Some(d) = self.devices.get_mut(m) {
                d.level = d.level.map(|_| level);
            }
        }
    }

    /// The data of the answer, or a code.
    fn answer(&mut self, p: &BTreeMap<String, String>) -> Result<String, u32> {
        let n = |k: &str| p.get(k).and_then(|v| v.parse::<f64>().ok());
        let group = n("G").unwrap_or(1.0) as u16;
        let (block, scene) = (n("B").unwrap_or(1.0) as u8, n("S").unwrap_or(1.0) as u8);
        let address = p.get("@").cloned().unwrap_or_default();
        let level = n("L").unwrap_or(-1.0);
        match n("C").ok_or(17u32)? as u16 {
            11 => {
                if !(1..=16).contains(&scene) {
                    return Err(8);
                }
                self.last.insert((group, block), scene.into());
                if let Some((_, l)) = self.scenes.get(&(group, block, scene)).cloned() {
                    self.set(group, l);
                }
                Err(0)
            }
            13 => {
                self.last.insert((group, 1), 137 + level as u16);
                self.set(group, level);
                Err(0)
            }
            14 => {
                self.devices.get_mut(&address).ok_or(11u32)?.level = Some(level);
                Err(0)
            }
            103 => Ok(self.last.get(&(group, block)).unwrap_or(&128).to_string()),
            105 => Ok(self.groups.get(&group).ok_or(1u32)?.0.clone()),
            110 => Ok(self.devices.get(&address).ok_or(11u32)?.state.to_string()),
            152 => {
                let l = self.devices.get(&address).ok_or(11u32)?.level;
                Ok(l.ok_or(12u32)?.to_string())
            }
            160 => Ok("23".into()),
            161 => {
                let members = &self.groups.get(&group).ok_or(1u32)?.1;
                let on = |m: &&String| {
                    let d = self.devices.get(*m);
                    d.and_then(|d| d.level).is_some_and(|l| l > 0.0)
                };
                Ok((23 * members.iter().filter(on).count()).to_string())
            }
            164 => {
                let m = &self.groups.get(&group).ok_or(1u32)?.1;
                Ok(m.iter()
                    .map(|a| format!("@{a}"))
                    .collect::<Vec<_>>()
                    .join(","))
            }
            165 => {
                let g: Vec<String> = self.groups.keys().map(ToString::to_string).collect();
                Ok(g.join(","))
            }
            166 => Ok(self
                .scenes
                .iter()
                .map(|((g, b, s), (name, _))| format!("@{g}.{b}.{s}:{name}"))
                .collect()),
            191 => Ok("2".into()),
            _ => Err(15),
        }
    }
}

#[derive(Clone)]
pub struct Router {
    pub address: String,
    pub world: Arc<Mutex<World>>,
    push: broadcast::Sender<String>,
    drop: broadcast::Sender<()>,
}

impl Router {
    pub async fn start(bind: &str, world: World) -> Router {
        let listener = TcpListener::bind(bind).await.expect("bind");
        let router = Router {
            address: listener.local_addr().expect("address").to_string(),
            world: Arc::new(Mutex::new(world)),
            push: broadcast::channel(16).0,
            drop: broadcast::channel(16).0,
        };
        let r = router.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let r = r.clone();
                tokio::spawn(async move { r.serve(stream).await });
            }
        });
        router
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.world.lock().expect("lock"))
    }

    /// Somebody presses a button on the wall: the lamps change and the router tells it.
    pub fn press(&self, group: u16, block: u8, scene: u8) {
        let text = format!("V:1,C:11,G:{group},B:{block},S:{scene},F:10");
        self.with(|w| w.answer(&parameters(&text)))
            .expect_err("no data");
        let _ = self.push.send(format!(">{text}#"));
    }

    pub fn hang_up(&self) {
        let _ = self.drop.send(());
    }

    async fn serve(&self, mut stream: tokio::net::TcpStream) {
        let (mut push, mut drop) = (self.push.subscribe(), self.drop.subscribe());
        let (mut read, mut write) = stream.split();
        let mut buf = Vec::new();
        loop {
            let out = tokio::select! {
                n = read.read_buf(&mut buf) => match n {
                    Ok(1..) => String::new(),
                    _ => return,
                },
                Ok(p) = push.recv() => p,
                _ = drop.recv() => return,
            };
            if write.write_all(out.as_bytes()).await.is_err() {
                return;
            }
            while let Some(end) = buf.iter().position(|b| *b == b'#') {
                let text = String::from_utf8_lossy(&buf[..end]).to_string();
                buf.drain(..=end);
                let Some(head) = text.strip_prefix('>') else {
                    continue;
                };
                let (answer, part, delay) = self.with(|w| {
                    w.log.push(text.clone());
                    let r = (!w.mute).then(|| w.answer(&parameters(head)));
                    (r, w.part, w.delay)
                });
                tokio::time::sleep(delay).await;
                let out = match answer {
                    None => continue,
                    // Only asked for (`A:1`) when it is about a command.
                    Some(Err(0)) if !head.contains("A:1") => continue,
                    Some(Err(code)) => format!("!{head}={code}#").into_bytes(),
                    Some(Ok(data)) => {
                        let data: Vec<u8> = data.chars().map(|c| c as u8).collect();
                        let mut out = format!("?{head}=").into_bytes();
                        let parts: Vec<_> = data.chunks(part.max(1)).collect();
                        out.extend(parts.join(&b'$'));
                        out.push(b'#');
                        out
                    }
                };
                if write.write_all(&out).await.is_err() {
                    return;
                }
            }
        }
    }
}

fn parameters(head: &str) -> BTreeMap<String, String> {
    head.split(',')
        .filter_map(|p| match p.strip_prefix('@') {
            Some(a) => Some(("@".to_string(), a.to_string())),
            None => p.split_once(':').map(|(k, v)| (k.into(), v.into())),
        })
        .collect()
}

/// Two halls and a store room with made-up names, 20 lamps and a panel.
pub fn building() -> World {
    let mut w = World {
        part: 1400,
        ..Default::default()
    };
    let lamps: Vec<String> = (1..=20)
        .map(|n| format!("1.1.{}.{n}", 1 + n / 13))
        .collect();
    for l in &lamps {
        w.lamp(l, 0.0);
    }
    let panel = Device {
        level: None,
        state: 0,
    };
    w.devices.insert("1.1.1.60".into(), panel);
    let all: Vec<&str> = lamps.iter().map(String::as_str).collect();
    let mut hall = all[..8].to_vec();
    hall.push("1.1.1.60");
    w.group(1, "Hal 1", &hall);
    w.group(2, "Hal 2", &all[8..16]);
    w.group(3, "Magazijn", &all[16..]);
    w.group(100, "Alle verlichting", &all);
    for g in [1, 2] {
        for (s, name, level) in [
            (1, "Productie", 100.0),
            (2, "Schoonmaak", 80.0),
            (3, "Nacht", 10.0),
            (4, "Uit", 0.0),
        ] {
            w.scenes.insert((g, 1, s), (name.into(), level));
        }
    }
    w
}
