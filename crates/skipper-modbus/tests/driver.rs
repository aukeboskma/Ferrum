//! The driver against a small Modbus device in this process, which can also be a gateway
//! with silent units, or a device that knows only part of the protocol.

use skipper_core::{BadReason, Quality, Value};
use skipper_driver::{DeviceError, Driver, LinkState, TagUpdate};
use skipper_modbus::{DriverConfig, LinkConfig, ModbusDriver, ScanGroup, TagDef};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast::Receiver;

#[derive(Default)]
struct Device {
    /// Holding registers per unit; what is not here does not exist.
    regs: HashMap<(u8, u16), u16>,
    coils: HashMap<u16, bool>,
    unknown_functions: HashSet<u8>,
    silent: HashSet<u8>,
    /// Function and offset of every request.
    log: Vec<(u8, u8, u16, u16)>,
    connections: usize,
    /// Hang up after this many requests on a connection.
    hang_up_after: Option<usize>,
}

type Shared = Arc<Mutex<Device>>;

fn lock(d: &Shared) -> std::sync::MutexGuard<'_, Device> {
    d.lock().unwrap_or_else(|e| panic!("{e}"))
}

fn answer(d: &mut Device, unit: u8, p: &[u8]) -> Option<Vec<u8>> {
    let (f, a) = (p[0], u16::from_be_bytes([p[1], p[2]]));
    let n = u16::from_be_bytes([p[3], p[4]]);
    d.log.push((unit, f, a, n));
    if d.silent.contains(&unit) {
        return None;
    }
    let error = |code| Some(vec![f | 0x80, code]);
    if d.unknown_functions.contains(&f) {
        return error(1);
    }
    Some(match f {
        1 => {
            let mut b = vec![0u8; usize::from(n).div_ceil(8)];
            for i in 0..n {
                match d.coils.get(&(a + i)) {
                    Some(true) => b[usize::from(i / 8)] |= 1 << (i % 8),
                    Some(false) => {}
                    None => return error(2),
                }
            }
            [vec![1, b.len() as u8], b].concat()
        }
        3 => {
            let mut out = vec![3, n as u8 * 2];
            for i in 0..n {
                match d.regs.get(&(unit, a + i)) {
                    Some(v) => out.extend(v.to_be_bytes()),
                    None => return error(2),
                }
            }
            out
        }
        5 => {
            d.coils.insert(a, n == 0xFF00);
            p.to_vec()
        }
        6 => {
            d.regs.insert((unit, a), n);
            p.to_vec()
        }
        16 => {
            for (i, c) in p[6..].chunks(2).enumerate() {
                let v = u16::from_be_bytes([c[0], c[1]]);
                d.regs.insert((unit, a + i as u16), v);
            }
            p[..5].to_vec()
        }
        22 => {
            let or = u16::from_be_bytes([p[5], p[6]]);
            let v = d.regs.entry((unit, a)).or_default();
            *v = (*v & n) | (or & !n);
            p.to_vec()
        }
        _ => return error(1),
    })
}

async fn serve(mut s: TcpStream, d: Shared) {
    lock(&d).connections += 1;
    let mut count = 0;
    loop {
        let mut h = [0u8; 7];
        if s.read_exact(&mut h).await.is_err() {
            return;
        }
        let mut p = vec![0; usize::from(u16::from_be_bytes([h[4], h[5]])) - 1];
        if s.read_exact(&mut p).await.is_err() {
            return;
        }
        let a = answer(&mut lock(&d), h[6], &p);
        if let Some(a) = a {
            let mut out = h[..4].to_vec();
            out.extend((a.len() as u16 + 1).to_be_bytes());
            out.push(h[6]);
            out.extend(a);
            // In two parts: an answer need not come in one piece.
            let (x, y) = out.split_at(5);
            let _ = s.write_all(x).await;
            let _ = s.flush().await;
            tokio::task::yield_now().await;
            let _ = s.write_all(y).await;
        }
        count += 1;
        if lock(&d).hang_up_after.is_some_and(|n| count >= n) {
            return;
        }
    }
}

async fn start(d: Device) -> (String, Shared) {
    let l = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = l.local_addr().unwrap_or_else(|e| panic!("{e}")).to_string();
    let d = Arc::new(Mutex::new(d));
    let shared = d.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve(s, d.clone()));
        }
    });
    (addr, shared)
}

fn regs(unit: u8, from: u16, values: &[u16]) -> HashMap<(u8, u16), u16> {
    (from..)
        .map(|o| (unit, o))
        .zip(values.iter().copied())
        .collect()
}

fn config(addr: &str, tags: &[&str]) -> DriverConfig {
    let mut link = LinkConfig::new(addr);
    link.request_timeout = Duration::from_millis(100);
    let mut cfg = DriverConfig::new("METER1", link);
    cfg.reconnect_min = Duration::from_millis(50);
    cfg.groups.push(ScanGroup {
        name: "default".into(),
        interval: Duration::from_millis(20),
        // The address is the name, that is easy to read below.
        tags: tags
            .iter()
            .map(|t| TagDef::new(*t, t.parse().unwrap_or_else(|e| panic!("{t}: {e}"))))
            .collect(),
    });
    cfg
}

/// Follow the updates until `done` agrees with what is known so far.
async fn until(
    rx: &mut Receiver<Arc<Vec<TagUpdate>>>,
    seen: &mut HashMap<String, (Option<Value>, Quality)>,
    done: impl Fn(&HashMap<String, (Option<Value>, Quality)>) -> bool,
) {
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    while !done(seen) {
        let b = tokio::time::timeout_at(end, rx.recv()).await;
        let Ok(Ok(b)) = b else {
            panic!("did not happen; seen: {seen:#?}")
        };
        for u in b.iter() {
            let s = (u.sample.value.clone(), u.sample.quality);
            seen.insert(u.tag.to_string(), s);
        }
    }
}

fn good(v: Value) -> (Option<Value>, Quality) {
    (Some(v), Quality::Good)
}

#[tokio::test]
async fn reads_and_writes() {
    let mut dev = Device {
        regs: regs(1, 0, &[2305, 0x42F6, 0xE979, 0b100, 0, 0, 0]),
        coils: [(0, true), (1, false)].into(),
        ..Default::default()
    };
    // A device that only has the basic functions.
    dev.unknown_functions = [6, 22].into();
    let (addr, dev) = start(dev).await;
    let tags = [
        "HR0(INT*0.1)",
        "HR1:REAL",
        "HR3.2",
        "HR3.0",
        "HR4:DINT",
        "CO0",
        "CO1",
    ];
    let d = ModbusDriver::spawn(config(&addr, &tags));
    let (mut rx, mut seen) = (d.subscribe(), HashMap::new());
    until(&mut rx, &mut seen, |s| s.len() == tags.len()).await;
    assert_eq!(seen["HR0(INT*0.1)"], good(Value::Real(230.5)));
    assert_eq!(seen["HR1:REAL"], good(Value::Real(123.456)));
    assert_eq!(seen["HR3.2"], good(Value::Bool(true)));
    assert_eq!(seen["CO0"], good(Value::Bool(true)));
    assert_eq!(seen["CO1"], good(Value::Bool(false)));
    assert_eq!(
        lock(&dev).log[..2],
        [(1, 1, 0, 2), (1, 3, 0, 6)],
        "two requests"
    );

    for (tag, v) in [
        ("HR0(INT*0.1)", Value::Real(-4.2)),
        ("HR1:REAL", Value::Real(1.5)),
        ("HR3.0", Value::Bool(true)),
        ("HR4:DINT", Value::DInt(-70_000)),
        ("CO1", Value::Bool(true)),
    ] {
        assert_eq!(d.write_tag(tag, v).await, Ok(()), "{tag}");
    }
    until(&mut rx, &mut seen, |s| {
        s["HR0(INT*0.1)"] == good(Value::Real(-4.2))
            && s["HR1:REAL"] == good(Value::Real(1.5))
            && s["HR3.0"] == good(Value::Bool(true))
            && s["HR4:DINT"] == good(Value::DInt(-70_000))
            && s["CO1"] == good(Value::Bool(true))
    })
    .await;
    assert_eq!(lock(&dev).regs[&(1, 3)], 0b101, "the other bits stay");

    let r = d.write_tag("HR0(INT*0.1)", Value::Real(1e9)).await;
    assert!(matches!(r, Err(DeviceError::Value(_))), "{r:?}");
    let ir = "IR0:INT".parse().unwrap_or_else(|e| panic!("{e}"));
    let r = d.write(vec![(ir, Value::Int(1))]).await;
    assert!(matches!(r[0], Err(DeviceError::Refused(_))), "{r:?}");
    let r = d
        .read(vec!["HR4:DINT".parse().unwrap_or_else(|e| panic!("{e}"))])
        .await;
    assert_eq!(r, [Ok(Value::DInt(-70_000))]);
    d.shutdown().await;
}

/// One register that does not exist must not take its neighbours along, and the device
/// must not be asked tag by tag for ever.
#[tokio::test]
async fn a_missing_register_stands_alone() {
    let mut dev = Device {
        regs: regs(1, 0, &[1, 2, 3, 4, 5, 6]),
        ..Default::default()
    };
    dev.regs.remove(&(1, 2));
    let (addr, dev) = start(dev).await;
    let mut cfg = config(
        &addr,
        &["HR0:INT", "HR1:INT", "HR2:INT", "HR3:INT", "HR5:INT"],
    );
    cfg.link.max_gap = 10;
    let d = ModbusDriver::spawn(cfg);
    let (mut rx, mut seen) = (d.subscribe(), HashMap::new());
    until(&mut rx, &mut seen, |s| s.len() == 5).await;
    assert_eq!(seen["HR3:INT"], good(Value::Int(4)));
    assert_eq!(seen["HR2:INT"].1, Quality::Bad(BadReason::DeviceFailure));
    let from = lock(&dev).log.len();
    let cycles = d.status().borrow().cycles;
    while d.status().borrow().cycles < cycles + 3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let log: HashSet<_> = lock(&dev).log[from..].iter().map(|r| (r.2, r.3)).collect();
    assert_eq!(log, [(0, 2), (2, 1), (3, 1), (5, 1)].into());
    d.shutdown().await;
}

/// Behind a gateway, a unit that is off must not slow down or take along the others.
#[tokio::test]
async fn a_silent_unit_is_left_alone() {
    let mut dev = Device {
        regs: regs(1, 0, &[7]),
        silent: [2].into(),
        ..Default::default()
    };
    dev.regs.extend(regs(2, 0, &[8, 9]));
    let (addr, dev) = start(dev).await;
    let d = ModbusDriver::spawn(config(&addr, &["HR0:INT", "2/HR0:INT", "2/HR50:INT"]));
    let (mut rx, mut seen) = (d.subscribe(), HashMap::new());
    until(&mut rx, &mut seen, |s| s.len() == 3).await;
    assert_eq!(seen["HR0:INT"], good(Value::Int(7)));
    assert_eq!(seen["2/HR0:INT"].1, Quality::Bad(BadReason::CommFailure));
    lock(&dev).regs.insert((1, 0), 70);
    until(&mut rx, &mut seen, |s| s["HR0:INT"] == good(Value::Int(70))).await;
    assert_eq!(d.status().borrow().connects, 1);
    let asked = lock(&dev).log.iter().filter(|r| r.0 == 2).count();
    assert_eq!(asked, 1, "one try, then a rest");
    d.shutdown().await;
}

/// A gateway that takes the connection while nothing answers is not `Connected`, and
/// everything comes back by itself.
#[tokio::test]
async fn silence_is_not_connected() {
    let dev = Device {
        regs: regs(1, 0, &[7]),
        silent: [1].into(),
        ..Default::default()
    };
    let (addr, dev) = start(dev).await;
    let d = ModbusDriver::spawn(config(&addr, &["HR0:INT"]));
    let (mut rx, mut seen) = (d.subscribe(), HashMap::new());
    until(&mut rx, &mut seen, |s| s.len() == 1).await;
    assert_eq!(seen["HR0:INT"].1, Quality::Bad(BadReason::NotConnected));
    assert_eq!(d.status().borrow().connects, 0);
    assert!(
        d.write_tag("HR0:INT", Value::Int(1)).await.is_err(),
        "a write must not wait for the device"
    );
    lock(&dev).silent.clear();
    until(&mut rx, &mut seen, |s| s["HR0:INT"] == good(Value::Int(7))).await;
    assert!(matches!(
        d.status().borrow().state,
        LinkState::Connected { .. }
    ));
    d.shutdown().await;
    until(&mut rx, &mut seen, |s| {
        s["HR0:INT"].1 == Quality::Bad(BadReason::OutOfService)
    })
    .await;
}

#[tokio::test]
async fn reconnects_after_a_lost_connection() {
    let dev = Device {
        regs: regs(1, 0, &[7]),
        hang_up_after: Some(3),
        ..Default::default()
    };
    let (addr, dev) = start(dev).await;
    let d = ModbusDriver::spawn(config(&addr, &["HR0:INT"]));
    let (mut rx, mut seen) = (d.subscribe(), HashMap::new());
    until(&mut rx, &mut seen, |s| !s.is_empty()).await;
    until(&mut rx, &mut seen, |s| !s["HR0:INT"].1.is_good()).await;
    lock(&dev).hang_up_after = None;
    until(&mut rx, &mut seen, |s| s["HR0:INT"].1.is_good()).await;
    assert!(lock(&dev).connections >= 2);
    d.shutdown().await;
}
