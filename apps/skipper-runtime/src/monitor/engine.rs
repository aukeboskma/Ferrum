//! What this runtime reads, for the dashboard, and the forced switch-over
//! ([`skipper_monitor::engines`]).

use super::{emit, report};
use serde_json::{json, Value as Jv};
use skipper_model::runtime::DeviceConfig;
use skipper_monitor::engines;
use skipper_monitor::{ComponentReport, Event, Health, Severity};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_postgres::Client;

/// The pair this runtime belongs to, and whether it runs scripts instead of reading PLCs.
static GROUP: RwLock<Option<(String, bool)>> = RwLock::new(None);
/// PLCs, scan groups and objects; with when it was last reported.
static LAYOUT: RwLock<Option<(Jv, Option<Instant>)>> = RwLock::new(None);
static HAND_OVER: Notify = Notify::const_new();
static HANDING_OVER: AtomicBool = AtomicBool::new(false);

/// Report what has not changed again after this, so the dashboard knows it is current.
const AGAIN: Duration = Duration::from_secs(600);

pub fn set_group(group: &str, scripts: bool) {
    if let Ok(mut g) = GROUP.write() {
        *g = Some((group.to_string(), scripts));
    }
}

pub fn group() -> Option<String> {
    GROUP
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|(g, _)| g.clone()))
}

/// The PLCs of a (new) deployment with their scan groups and the objects in each.
pub fn layout(drivers: &[DeviceConfig]) {
    let plcs: Vec<Jv> = drivers
        .iter()
        .map(|d| {
            let groups: Vec<Jv> = d
                .groups
                .iter()
                .map(|g| {
                    let objects: BTreeSet<&str> = g
                        .tags
                        .iter()
                        .map(|t| t.name.rsplit_once('.').map_or(t.name.as_str(), |(o, _)| o))
                        .collect();
                    json!({
                        "name": g.name,
                        "interval_ms": g.interval.as_millis() as u64,
                        "tags": g.tags.len(),
                        "objects": objects,
                    })
                })
                .collect();
            json!({ "name": d.name, "address": d.link.address(), "scan_groups": groups })
        })
        .collect();
    let new = json!({ "plcs": plcs });
    if let Ok(mut l) = LAYOUT.write() {
        if l.as_ref().map(|(v, _)| v) != Some(&new) {
            *l = Some((new, None));
        }
    }
}

/// Report the layout when it changed, and now and then.
pub fn report_layout(node: &str) {
    let data = {
        let Ok(mut l) = LAYOUT.write() else { return };
        let Some((v, at)) = l.as_mut() else { return };
        if at.is_some_and(|t| t.elapsed() < AGAIN) {
            return;
        }
        *at = Some(Instant::now());
        v.clone()
    };
    report(ComponentReport {
        node: skipper_monitor::hostname(),
        component: "engine".into(),
        health: Health::Ok,
        summary: format!("layout of {node}"),
        version: super::version().into(),
        interval_s: AGAIN.as_secs() as i32,
        data,
    });
}

/// Ends when somebody asked this server to hand over; see [`crate::shutdown_signal`].
pub async fn hand_over_requested() {
    HAND_OVER.notified().await;
}

/// The process stops because of a forced switch-over (systemd starts it again).
pub fn handing_over() -> bool {
    HANDING_OVER.load(Ordering::Relaxed)
}

/// Take a forced switch-over meant for this server, if it is the active one of its pair.
pub async fn poll(c: &Client, me: &str, active: bool) -> Result<(), tokio_postgres::Error> {
    let Some((group, scripts)) = GROUP.read().ok().and_then(|g| g.clone()) else {
        return Ok(());
    };
    if !active || handing_over() {
        return Ok(());
    }
    let Some((id, by)) = engines::take(c, &group, me).await? else {
        return Ok(());
    };
    // Look again: the standby may have gone since the request.
    let members = engines::members(c, &group).await?;
    if let Some(why) = engines::refuse(&members) {
        engines::done(c, id, why).await?;
        emit(
            Event::new(
                "runtime",
                "switch_refused",
                Severity::Warning,
                format!("{me} did not hand {group} over as {by} asked: {why}"),
            )
            .cause(why)
            .params(json!({ "group": group, "node": me, "by": by }))
            .object(group.clone()),
        );
        return Ok(());
    }
    engines::done(c, id, "handing_over").await?;
    let work = if scripts { "the scripts" } else { "the PLCs" };
    emit(
        Event::new(
            "runtime",
            "forced_switch",
            Severity::Warning,
            format!(
                "{by} asked {me} to hand {group} over: it stops {work} and starts again as standby"
            ),
        )
        .cause("forced")
        .params(json!({ "group": group, "node": me, "by": by }))
        .object(group.clone()),
    );
    HANDING_OVER.store(true, Ordering::Relaxed);
    HAND_OVER.notify_waiters();
    HAND_OVER.notify_one();
    Ok(())
}
