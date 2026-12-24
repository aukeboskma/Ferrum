//! The driver against a made-up router in this process.

mod common;

use common::{building, Router};
use skipper_core::Value;
use skipper_dali::{browse, DaliAddress, DaliDriver, DriverConfig, LinkConfig, ScanGroup, TagDef};
use skipper_driver::{DeviceError, Driver, LinkState, TagUpdate};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

fn a(s: &str) -> DaliAddress {
    DaliAddress::new(s, None).unwrap_or_else(|e| panic!("{e}"))
}

/// Every tag is named after its address.
fn start(router: &Router, interval_ms: u64, tags: &[&str]) -> DaliDriver {
    let mut link = LinkConfig::new(&router.address);
    link.fade = Duration::from_millis(100);
    link.request_timeout = Duration::from_millis(200);
    let mut cfg = DriverConfig::new("LIGHT1", link);
    cfg.reconnect_min = Duration::from_millis(50);
    cfg.groups = vec![ScanGroup {
        name: "default".into(),
        interval: Duration::from_millis(interval_ms),
        tags: tags.iter().map(|t| TagDef::new(*t, a(t))).collect(),
    }];
    DaliDriver::spawn(cfg)
}

struct Seen {
    rx: Receiver<Arc<Vec<TagUpdate>>>,
    /// `None` when the quality is bad.
    now: HashMap<String, Option<Value>>,
}

impl Seen {
    fn new(d: &DaliDriver) -> Seen {
        Seen {
            rx: d.subscribe(),
            now: HashMap::new(),
        }
    }

    async fn until(&mut self, what: &str, f: impl Fn(&HashMap<String, Option<Value>>) -> bool) {
        let done = async {
            while !f(&self.now) {
                for u in self.rx.recv().await.expect("updates").iter() {
                    let good = u.sample.quality.is_good();
                    let v = u.sample.value.clone().filter(|_| good);
                    self.now.insert(u.tag.to_string(), v);
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(5), done)
            .await
            .is_err()
        {
            panic!("waiting for {what}: {:?}", self.now);
        }
    }

    async fn value(&mut self, tag: &str, v: Value) {
        let want = Some(Some(v));
        self.until(&format!("{tag} = {want:?}"), |n| {
            n.get(tag).cloned() == want
        })
        .await;
    }

    async fn bad(&mut self, tag: &str) {
        self.until(&format!("{tag} bad"), |n| n.get(tag) == Some(&None))
            .await;
    }
}

#[tokio::test]
async fn switches_dims_and_recalls_scenes() {
    let r = Router::start("127.0.0.1:0", building()).await;
    // A long interval: what is seen comes from reading back.
    let d = start(
        &r,
        60_000,
        &[
            "dali:G1.level",
            "dali:G1.on",
            "dali:G1.scene",
            "dali:G100.level",
            "dali:1.1.1.2.level",
            "dali:G1.power",
        ],
    );
    let mut s = Seen::new(&d);
    s.value("dali:G1.level", Value::Real(0.0)).await;
    s.value("dali:G1.scene", Value::Int(0)).await;
    s.value("dali:G1.power", Value::Real(0.0)).await;

    assert_eq!(d.write_tag("dali:G1.scene", Value::Int(2)).await, Ok(()));
    s.value("dali:G1.scene", Value::Int(2)).await;
    s.value("dali:G1.level", Value::Real(80.0)).await;
    s.value("dali:G1.on", Value::Bool(true)).await;
    // The same lamps in another group, and one of them alone: 8 of 20 on 80%.
    s.value("dali:G100.level", Value::Real(32.0)).await;
    s.value("dali:1.1.1.2.level", Value::Real(80.0)).await;

    let write = d.write_tag("dali:G1.level", Value::Real(45.0));
    assert_eq!(write.await, Ok(()));
    s.value("dali:G1.level", Value::Real(45.0)).await;
    s.value("dali:G1.scene", Value::Int(0)).await;
    let write = d.write_tag("dali:1.1.1.2.level", Value::Real(5.0));
    assert_eq!(write.await, Ok(()));
    s.value("dali:G1.level", Value::Real(40.0)).await;
    let write = d.write_tag("dali:G1.on", Value::Bool(false));
    assert_eq!(write.await, Ok(()));
    s.value("dali:G1.on", Value::Bool(false)).await;

    let sent = r.with(|w| w.log.clone());
    assert!(sent.contains(&">V:1,C:11,G:1,B:1,S:2,F:10,A:1".to_string()));
    assert!(sent.contains(&">V:1,C:14,L:5,F:10,A:1,@1.1.1.2".to_string()));
    let refused = d
        .write(vec![
            (a("dali:G1.fault"), Value::Bool(true)),
            (a("dali:G1.level"), Value::Real(120.0)),
            (a("dali:1.1.4.9.level"), Value::Real(20.0)),
        ])
        .await;
    assert!(matches!(refused[0], Err(DeviceError::Refused(_))));
    assert!(matches!(refused[1], Err(DeviceError::Value(_))));
    assert!(matches!(&refused[2], Err(DeviceError::Refused(e)) if e.contains("code 11")));
    d.shutdown().await;
}

#[tokio::test]
async fn a_wall_panel_shows_at_once() {
    let r = Router::start("127.0.0.1:0", building()).await;
    let d = start(&r, 60_000, &["dali:G2.level", "dali:G2.scene"]);
    let mut s = Seen::new(&d);
    s.value("dali:G2.scene", Value::Int(0)).await;
    r.press(2, 1, 1);
    s.value("dali:G2.level", Value::Real(100.0)).await;
    s.value("dali:G2.scene", Value::Int(1)).await;
}

#[tokio::test]
async fn failures() {
    let r = Router::start("127.0.0.1:0", building()).await;
    // Longer than one message: the members come in parts.
    r.with(|w| w.part = 50);
    let d = start(
        &r,
        100,
        &[
            "dali:G100.fault",
            "dali:G100.faults",
            "dali:G100.faultlist",
            "dali:G100.lampfault",
            "dali:G100.missing",
            "dali:G1.level",
            "dali:1.1.1.3.state",
            "dali:G77.fault",
        ],
    );
    let mut s = Seen::new(&d);
    s.value("dali:G100.faults", Value::Int(0)).await;
    s.value("dali:G100.faultlist", Value::String(String::new()))
        .await;
    s.bad("dali:G77.fault").await;
    r.with(|w| {
        w.devices.get_mut("1.1.1.3").expect("lamp").state = 2;
        // Switched off on purpose: no failure.
        w.devices.get_mut("1.1.1.5").expect("lamp").state = 1;
        w.devices.remove("1.1.2.20");
    });
    s.value("dali:G100.lampfault", Value::Bool(true)).await;
    s.value("dali:G100.missing", Value::Bool(true)).await;
    s.value("dali:G100.faults", Value::Int(2)).await;
    let list = Value::String("1.1.1.3 1.1.2.20".into());
    s.value("dali:G100.faultlist", list).await;
    s.value("dali:1.1.1.3.state", Value::DWord(2)).await;
    // The panel in the group does not spoil the level, and is not asked for it again.
    s.value("dali:G1.level", Value::Real(0.0)).await;
    let asked = |w: &mut common::World| {
        let q = |m: &&String| m.contains("C:152") && m.contains("1.1.1.60");
        w.log.iter().filter(q).count()
    };
    assert_eq!(r.with(asked), 1);
}

#[tokio::test]
async fn connection_lost_and_back() {
    let r = Router::start("127.0.0.1:0", building()).await;
    let d = start(&r, 100, &["dali:G3.level"]);
    let mut s = Seen::new(&d);
    s.value("dali:G3.level", Value::Real(0.0)).await;
    r.hang_up();
    s.bad("dali:G3.level").await;
    s.value("dali:G3.level", Value::Real(0.0)).await;
    // It takes the connection but says nothing any more.
    r.with(|w| w.mute = true);
    s.bad("dali:G3.level").await;
    let mut status = d.status();
    let gone = status.wait_for(|s| matches!(s.state, LinkState::Disconnected { .. }));
    let gone = tokio::time::timeout(Duration::from_secs(5), gone)
        .await
        .is_ok();
    assert!(gone);
    let write = d.write_tag("dali:G3.level", Value::Real(10.0)).await;
    assert!(write.is_err());
    r.with(|w| w.mute = false);
    s.value("dali:G3.level", Value::Real(0.0)).await;
    d.shutdown().await;
}

/// A slow router with a long cycle: a command does not wait for the end of it.
#[tokio::test]
async fn commands_go_first() {
    let r = Router::start("127.0.0.1:0", building()).await;
    r.with(|w| w.delay = Duration::from_millis(60));
    let d = start(&r, 100, &["dali:G100.fault"]);
    let mut status = d.status();
    let up = status.wait_for(|s| matches!(s.state, LinkState::Connected { .. }));
    assert!(up.await.is_ok());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let begin = std::time::Instant::now();
    let on = vec![(a("dali:G3.on"), Value::Bool(true))];
    assert_eq!(d.write(on).await, [Ok(())]);
    // The cycle takes 21 × 70 ms.
    assert!(begin.elapsed() < Duration::from_millis(700));
    let read = d.read(vec![a("dali:G3.on")]).await;
    assert_eq!(read, [Ok(Value::Bool(true))]);
}

#[tokio::test]
async fn names_of_groups_and_scenes() {
    let mut w = building();
    w.part = 30;
    w.groups.insert(4, ("Café".into(), vec![]));
    let r = Router::start("127.0.0.1:0", w).await;
    let found = browse(&LinkConfig::new(&r.address)).await.expect("browse");
    let names: Vec<_> = found.iter().map(|g| (g.group, g.name.as_str())).collect();
    assert_eq!(
        names,
        [
            (1, "Hal 1"),
            (2, "Hal 2"),
            (3, "Magazijn"),
            (4, "Café"),
            (100, "Alle verlichting")
        ]
    );
    let s = &found[0].scenes[1];
    assert_eq!((s.block, s.scene, s.name.as_str()), (1, 2, "Schoonmaak"));
    assert!(found[2].scenes.is_empty());
}
