//! Simulated PLCs for a simulation environment (see [`crate::environments`]).
//!
//! A simulation environment uses the same templates, objects and addresses as the plant,
//! but must never reach a real PLC. That is arranged in one place: before a driver
//! starts, [`Simulator::redirect`] replaces the address of its PLC by a simulated PLC in
//! this process, which listens on the loopback address only. If that PLC cannot start,
//! the driver does not start either; there is no fallback to the configured address.
//!
//! The simulated PLC is plain memory that speaks enough S7 for the Skipper driver: what an
//! operator writes is what the screens read back, per bit. Measurements that nobody writes
//! move slowly, so trends and displays show life:
//!
//! * role `analog` or `flow`, or a read-only `REAL` without a role: a slow wave from 20 to 70;
//! * role `counter`: counts up;
//! * everything else keeps its value (zero until something is written).
//!
//! Valves, motors, phases and transfers react to their commands, see [`behaviour`].
//!
//! For a limited time every value can change, to see what the system can take: [`load`].
//!
//! A device of another kind than S7 is simulated in the same way, see [`places`].
//!
//! The memory survives a new deployment, not a restart of the runtime.

mod behaviour;
pub mod load;
mod places;

use crate::api::TagInfo;
use behaviour::Behaviour;
use bytes::{Buf, BufMut, Bytes, BytesMut};
pub use places::Places;
use skipper_core::{DataType, Value};
use skipper_model::runtime::{DeviceConfig, Link};
use skipper_model::TagRole;
use skipper_s7::{codec, Area, DriverConfig, LinkConfig, S7Address};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::{error, info};

/// Largest PDU offered, as an S7-400 does.
const PDU: u16 = 960;
/// Bytes per DB or other area.
const AREA_BYTES: usize = 65_536;
const STEP: Duration = Duration::from_secs(1);
/// Interval in which devices react.
const REACT: Duration = Duration::from_millis(200);

/// Memory of one simulated PLC: bytes per (area code, DB number).
#[derive(Default)]
struct Memory(Mutex<HashMap<(u8, u16), Vec<u8>>>);

impl Memory {
    fn read(&self, area: u8, db: u16, start: usize, len: usize) -> Option<Vec<u8>> {
        let end = start.checked_add(len).filter(|e| *e <= AREA_BYTES)?;
        let m = self.0.lock().ok()?;
        let mut out = vec![0; len];
        if let Some(b) = m.get(&(area, db)) {
            let have = b.len().min(end);
            if have > start {
                out[..have - start].copy_from_slice(&b[start..have]);
            }
        }
        Some(out)
    }

    fn update(
        &self,
        area: u8,
        db: u16,
        start: usize,
        len: usize,
        f: impl FnOnce(&mut [u8]),
    ) -> bool {
        let Some(end) = start.checked_add(len).filter(|e| *e <= AREA_BYTES) else {
            return false;
        };
        let Ok(mut m) = self.0.lock() else {
            return false;
        };
        let b = m.entry((area, db)).or_default();
        if b.len() < end {
            b.resize(end, 0);
        }
        f(&mut b[start..end]);
        true
    }

    fn write(&self, area: u8, db: u16, start: usize, data: &[u8]) -> bool {
        self.update(area, db, start, data.len(), |b| b.copy_from_slice(data))
    }

    fn write_bit(&self, area: u8, db: u16, start: usize, bit: u32, on: bool) -> bool {
        self.update(area, db, start, 1, |b| {
            if on {
                b[0] |= 1 << bit;
            } else {
                b[0] &= !(1 << bit);
            }
        })
    }

    fn value(&self, a: &S7Address) -> Option<Value> {
        let (start, len) = span(a);
        codec::decode(
            a.data_type,
            &self.read(a.area.code(), a.db, start, len)?,
            a.bit,
        )
        .ok()
    }

    fn set(&self, a: &S7Address, v: &Value) {
        let Ok(b) = codec::encode(v, a.data_type) else {
            return;
        };
        let (start, _) = span(a);
        if a.data_type == DataType::Bool {
            self.write_bit(a.area.code(), a.db, start, u32::from(a.bit), b == [1]);
        } else {
            self.write(a.area.code(), a.db, start, &b);
        }
    }
}

/// First byte and length in memory; timers and counters are two bytes per element.
fn span(a: &S7Address) -> (usize, usize) {
    let scale = if a.area.is_element_addressed() { 2 } else { 1 };
    (a.start as usize * scale, a.byte_len() as usize)
}

/// How a tag moves by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Wave,
    Count,
}

fn motion(t: &TagInfo) -> Option<Motion> {
    let number = matches!(
        t.data_type,
        DataType::Real | DataType::Int | DataType::DInt | DataType::Word | DataType::DWord
    );
    if t.writable || t.parameter || !number {
        return None;
    }
    match t.role {
        Some(TagRole::Analog | TagRole::Flow) => Some(Motion::Wave),
        Some(TagRole::Counter) => Some(Motion::Count),
        None if t.data_type == DataType::Real => Some(Motion::Wave),
        _ => None,
    }
}

type Moving = Arc<Mutex<Vec<(S7Address, Motion, u64)>>>;

struct Plc {
    addr: SocketAddr,
    memory: Arc<Memory>,
    moving: Moving,
    behaviour: Arc<Mutex<Behaviour>>,
    values: Arc<Mutex<load::Values>>,
    /// Where addresses of other kinds than S7 are.
    places: Places,
}

/// The simulated PLCs of this process, one per device name.
#[derive(Default)]
pub struct Simulator {
    plcs: tokio::sync::Mutex<HashMap<String, Plc>>,
    load: Arc<load::Load>,
}

impl Simulator {
    pub fn new(load: Arc<load::Load>) -> Simulator {
        Simulator {
            plcs: Default::default(),
            load,
        }
    }

    /// Point `cfg` at the simulated PLC for its device, starting that when needed.
    /// `None` when it cannot start: the driver must then not start at all.
    pub async fn redirect(
        &self,
        cfg: &DeviceConfig,
        tags: &[TagInfo],
    ) -> Option<(DriverConfig, Places)> {
        let mut plcs = self.plcs.lock().await;
        if !plcs.contains_key(&cfg.name) {
            match Plc::start(self.load.clone()).await {
                Ok(p) => {
                    info!(device = %cfg.name, addr = %p.addr, "simulated PLC started; the configured address is not used");
                    plcs.insert(cfg.name.clone(), p);
                }
                Err(e) => {
                    error!(device = %cfg.name, error = %e, "simulated PLC cannot start; this device stays off");
                    return None;
                }
            }
        }
        let plc = plcs.get(&cfg.name)?;
        let mut link = match &cfg.link {
            Link::S7 { link, .. } => link.clone(),
            #[allow(unreachable_patterns)] // S7 may be the only kind
            _ => LinkConfig::new(plc.addr, 0, 2),
        };
        link.addr = plc.addr;
        let groups = cfg
            .groups
            .iter()
            .map(|g| g.try_map(|a| plc.places.take(a).ok_or("no room in the simulated PLC")));
        let groups = match groups.collect::<Result<Vec<_>, _>>() {
            Ok(g) => g,
            Err(e) => {
                error!(device = %cfg.name, error = %e, "this device stays off");
                return None;
            }
        };
        let mut cfg = DriverConfig::new(cfg.name.clone(), link);
        cfg.groups = groups;
        let info: HashMap<&str, &TagInfo> = tags.iter().map(|t| (t.name.as_str(), t)).collect();
        let mut moving = Vec::new();
        let known: Vec<_> = cfg
            .groups
            .iter()
            .flat_map(|g| &g.tags)
            .filter_map(|t| Some((*info.get(t.name.as_str())?, &t.address)))
            .collect();
        let (behaviour, own) = Behaviour::new(&known, &plc.memory);
        for t in cfg.groups.iter().flat_map(|g| &g.tags) {
            // An all-zero DATE_AND_TIME is not a valid date.
            if plc.memory.value(&t.address).is_none() {
                if let Some(d) = chrono::DateTime::UNIX_EPOCH
                    .naive_utc()
                    .checked_add_days(chrono::Days::new(7305))
                {
                    plc.memory.set(&t.address, &Value::DateTime(d));
                }
            }
            let free = info.get(t.name.as_str()).filter(|i| !own.contains(&i.name));
            if let Some(m) = free.and_then(|i| motion(i)) {
                moving.push((t.address.clone(), m, seed(&t.name)));
            }
        }
        let values = load::Values::new(cfg.groups.iter().flat_map(|g| {
            let info = &info;
            g.tags
                .iter()
                .filter_map(|t| Some((g.interval, &t.address, *info.get(t.name.as_str())?)))
        }));
        if let Ok(mut v) = plc.values.lock() {
            *v = values;
        }
        if let Ok(mut m) = plc.moving.lock() {
            *m = moving;
        }
        if let Ok(mut b) = plc.behaviour.lock() {
            *b = behaviour;
        }
        let places = plc.places.clone();
        cfg.link.addr.ip().is_loopback().then_some((cfg, places))
    }
}

/// Stable number per tag, so waves differ from each other but not between restarts.
fn seed(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Plc {
    async fn start(load: Arc<load::Load>) -> std::io::Result<Plc> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let memory = Arc::new(Memory::default());
        let moving = Moving::default();
        let m = memory.clone();
        tokio::spawn(async move {
            loop {
                if let Ok((s, _)) = listener.accept().await {
                    let m = m.clone();
                    tokio::spawn(async move {
                        // Ends when the driver disconnects.
                        let _ = serve(s, &m).await;
                    });
                }
            }
        });
        let values = Arc::new(Mutex::new(load::Values::default()));
        let busy = Arc::new(AtomicBool::new(false));
        load::spawn(load, memory.clone(), values.clone(), busy.clone());
        let (m, list, wait) = (memory.clone(), moving.clone(), busy.clone());
        tokio::spawn(async move {
            let start = tokio::time::Instant::now();
            let mut tick = tokio::time::interval(STEP);
            loop {
                tick.tick().await;
                if wait.load(Relaxed) {
                    continue;
                }
                if let Ok(l) = list.lock() {
                    step(&m, &l, start.elapsed().as_secs_f64());
                }
            }
        });
        let behaviour = Arc::new(Mutex::new(Behaviour::default()));
        let (m, b) = (memory.clone(), behaviour.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(REACT);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                if busy.load(Relaxed) {
                    continue;
                }
                if let Ok(mut b) = b.lock() {
                    b.step(&m, REACT.as_secs_f64());
                }
            }
        });
        Ok(Plc {
            addr,
            memory,
            moving,
            behaviour,
            values,
            places: Places::default(),
        })
    }
}

/// Move the measurements to where they are after `t` seconds.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn step(m: &Memory, list: &[(S7Address, Motion, u64)], t: f64) {
    for (a, motion, seed) in list {
        let v = match motion {
            Motion::Wave => {
                let period = 120.0 + (seed % 480) as f64;
                let phase = (seed / 480 % 628) as f64 / 100.0;
                45.0 + 25.0 * (t * std::f64::consts::TAU / period + phase).sin()
            }
            Motion::Count => {
                let now = m.value(a).and_then(|v| v.as_f64()).unwrap_or(0.0);
                if now >= 30_000.0 {
                    0.0
                } else {
                    now + 1.0
                }
            }
        };
        let v = match a.data_type {
            DataType::Real => Value::Real(v as f32),
            _ => Value::DInt(v as i32),
        };
        m.set(a, &v);
    }
}

/// One TPKT frame without its header.
async fn frame(s: &mut TcpStream) -> std::io::Result<Bytes> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await?;
    let len = usize::from(u16::from_be_bytes([h[2], h[3]]));
    if h[0] != 3 || len < 7 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; len - 4];
    s.read_exact(&mut b).await?;
    Ok(b.into())
}

async fn serve(mut s: TcpStream, m: &Memory) -> std::io::Result<()> {
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    s.set_nodelay(true)?;
    // COTP connection request -> confirm.
    let cr = frame(&mut s).await?;
    if cr[1] != 0xE0 {
        return Err(bad());
    }
    let mut cc = BytesMut::new();
    cc.put_slice(&[3, 0, 0, 11, 6, 0xD0]);
    cc.put_slice(&cr[4..6]);
    cc.put_slice(&[0, 1, 0]);
    s.write_all(&cc).await?;
    loop {
        let f = frame(&mut s).await?;
        // COTP data (3 bytes), then the S7 header of a job (10 bytes).
        if f.len() < 13 || f[1] != 0xF0 || f[3] != 0x32 || f[4] != 1 {
            return Err(bad());
        }
        let len = |i: usize| usize::from(u16::from_be_bytes([f[i], f[i + 1]]));
        let (plen, dlen) = (len(9), len(11));
        if f.len() < 13 + plen + dlen || plen < 2 {
            return Err(bad());
        }
        let param = f.slice(13..13 + plen);
        let data = f.slice(13 + plen..13 + plen + dlen);
        let answer = match param[0] {
            0xF0 if plen >= 8 => {
                let pdu = u16::from_be_bytes([param[6], param[7]]).min(PDU);
                let mut p = BytesMut::from(&param[..6]);
                p.put_u16(pdu);
                Some((p.freeze(), Bytes::new()))
            }
            4 => read(&param, m),
            5 => write(&param, data, m),
            _ => None,
        };
        let (err, (p, d)) = match answer {
            Some(a) => ([0, 0], a),
            None => ([0x81, 0x04], Default::default()),
        };
        let mut out = BytesMut::with_capacity(19 + p.len() + d.len());
        out.put_slice(&[3, 0]);
        out.put_u16((19 + p.len() + d.len()) as u16);
        out.put_slice(&[2, 0xF0, 0x80, 0x32, 3, 0, 0]);
        out.put_slice(&f[7..9]);
        out.put_u16(p.len() as u16);
        out.put_u16(d.len() as u16);
        out.put_slice(&err);
        out.put_slice(&p);
        out.put_slice(&d);
        s.write_all(&out).await?;
    }
}

/// One S7ANY address of a request.
struct Item {
    bit_access: bool,
    len: usize,
    db: u16,
    area: u8,
    start: usize,
    bit: u32,
}

fn items(param: &Bytes) -> Option<Vec<Item>> {
    let n = usize::from(param[1]);
    let mut p = param.slice(2..);
    if p.len() < n * 12 {
        return None;
    }
    Some(
        (0..n)
            .map(|_| {
                p.advance(3);
                let transport = p.get_u8();
                let len = usize::from(p.get_u16());
                let db = p.get_u16();
                let area = p.get_u8();
                let addr = p.get_uint(3) as u32;
                let element = area == Area::Timer.code() || area == Area::Counter.code();
                Item {
                    bit_access: transport == 1,
                    len: if element { len * 2 } else { len },
                    db,
                    area,
                    start: if element { addr * 2 } else { addr >> 3 } as usize,
                    bit: addr & 7,
                }
            })
            .collect(),
    )
}

fn read(param: &Bytes, m: &Memory) -> Option<(Bytes, Bytes)> {
    let list = items(param)?;
    let mut d = BytesMut::new();
    let n = list.len();
    for (i, it) in list.iter().enumerate() {
        match m.read(it.area, it.db, it.start, it.len) {
            Some(b) => {
                d.put_slice(&[0xFF, 0x09]); // octet string: length in bytes
                d.put_u16(b.len() as u16);
                d.put_slice(&b);
                if b.len() % 2 == 1 && i + 1 < n {
                    d.put_u8(0);
                }
            }
            None => d.put_slice(&[0x05, 0, 0, 0]),
        }
    }
    Some((param.slice(..2), d.freeze()))
}

fn write(param: &Bytes, mut data: Bytes, m: &Memory) -> Option<(Bytes, Bytes)> {
    let mut d = BytesMut::new();
    for it in items(param)? {
        if data.len() < 4 {
            return None;
        }
        data.advance(1);
        let kind = data.get_u8();
        let len = usize::from(data.get_u16());
        let len = match kind {
            3 => len.div_ceil(8),
            4 | 5 => len / 8,
            _ => len,
        };
        if data.len() < len || len == 0 {
            return None;
        }
        let b = data.split_to(len);
        if len % 2 == 1 && !data.is_empty() {
            data.advance(1);
        }
        let ok = if it.bit_access {
            m.write_bit(it.area, it.db, it.start, it.bit, b[0] != 0)
        } else {
            m.write(it.area, it.db, it.start, &b)
        };
        d.put_u8(if ok { 0xFF } else { 0x05 });
    }
    Some((param.slice(..2), d.freeze()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_s7::{S7Driver, TagDef};

    pub(super) fn tag(name: &str, address: &str, writable: bool) -> (TagDef, TagInfo) {
        let a: S7Address = address.parse().unwrap_or_else(|e| panic!("{e}"));
        let info = TagInfo {
            name: name.into(),
            device: "PLC1".into(),
            address: address.into(),
            data_type: a.data_type,
            writable,
            internal: false,
            sim_only: false,
            operate: None,
            historize: false,
            publish: false,
            parameter: false,
            unit: None,
            description: String::new(),
            description_i18n: Default::default(),
            alarms: Vec::new(),
            role: None,
        };
        (TagDef::new(name, a), info)
    }

    /// The driver of a simulation talks to the simulated PLC, never to the configured one.
    #[tokio::test]
    async fn driver_only_reaches_the_simulated_plc() {
        // Stands in for the real PLC: it must not see a connection.
        let real = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let real_addr = real.local_addr().unwrap_or_else(|e| panic!("{e}"));
        let (defs, infos): (Vec<_>, Vec<_>) = [
            tag("V.Open", "DB10.DBX4.0", true),
            tag("V.Auto", "DB10.DBX4.1", true),
            tag("T.SP", "DB10.DBD8:REAL", true),
            tag("T.PV", "DB10.DBD12:REAL", false),
            tag("B.Id", "DB10.DBB20:STRING[11]", true),
            tag("B.Start", "DB10.DBB40:DATE_AND_TIME", false),
            tag("Timer", "T5", false),
        ]
        .into_iter()
        .unzip();
        let cfg = crate::test_support::device(real_addr, Duration::from_millis(50), defs);
        let sim = Simulator::default();
        let cfg = match sim.redirect(&cfg, &infos).await {
            Some((c, _)) => c,
            None => panic!("no simulated PLC"),
        };
        assert_ne!(cfg.link.addr, real_addr);
        let driver = S7Driver::spawn(cfg);
        let mut rx = driver.subscribe();
        let mut seen: HashMap<String, Value> = HashMap::new();
        let until = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut wrote = false;
        loop {
            if !wrote && seen.len() == 7 {
                wrote = true;
                for (t, v) in [
                    ("V.Open", Value::Bool(true)),
                    ("V.Auto", Value::Bool(true)),
                    ("T.SP", Value::Real(4.5)),
                    ("B.Id", Value::String("B0001".into())),
                ] {
                    driver
                        .write_tag(t, v)
                        .await
                        .unwrap_or_else(|e| panic!("{t}: {e}"));
                }
            }
            let done = seen.get("V.Open") == Some(&Value::Bool(true))
                && seen.get("V.Auto") == Some(&Value::Bool(true))
                && seen.get("T.SP") == Some(&Value::Real(4.5))
                && seen.get("B.Id") == Some(&Value::String("B0001".into()));
            if done {
                break;
            }
            let batch = tokio::time::timeout_at(until, rx.recv()).await;
            let Ok(Ok(batch)) = batch else {
                panic!("timeout, seen {seen:?}")
            };
            for u in batch.iter() {
                if let (true, Some(v)) = (u.sample.quality.is_good(), &u.sample.value) {
                    seen.insert(u.tag.to_string(), v.clone());
                }
            }
        }
        driver.shutdown().await;
        let real = tokio::time::timeout(Duration::from_millis(100), real.accept()).await;
        assert!(real.is_err(), "the real PLC got a connection");
    }

    #[test]
    fn only_measurements_move() {
        let (_, pv) = tag("PV", "DB1.DBD0:REAL", false);
        let (_, sp) = tag("SP", "DB1.DBD4:REAL", true);
        let (_, state) = tag("State", "DB1.DBW8:INT", false);
        assert_eq!(motion(&pv), Some(Motion::Wave));
        assert_eq!(motion(&sp), None);
        assert_eq!(motion(&state), None);
        assert_eq!(
            motion(&TagInfo {
                role: Some(TagRole::Counter),
                ..state
            }),
            Some(Motion::Count)
        );
    }
}
