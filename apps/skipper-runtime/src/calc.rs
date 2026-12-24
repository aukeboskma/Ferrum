//! Calculated tags on this server: attributes with a formula (see [`skipper_model::calc`]).
//!
//! * [`store`] reads the inputs from the history and writes the results there.
//! * [`engine`] keeps the results up to date.
//! * [`api`] tries a formula in the trend tool and keeps it as a tag.
//! * [`events`] keeps the periods in which a result is true; [`events_page`] shows them.
//! * [`jobs`] are requests to calculate a tag over the past, made on the screen of [`page`].
//!
//! Everything is calculated from the stored values, never from the live ones. That is why a
//! result a few seconds old costs nothing to hand over: a server that takes over goes on
//! where the database says the other one stopped, a server that was off catches up, and
//! values that arrive late are worked into the results.

pub mod api;
pub mod engine;
pub mod events;
pub mod events_page;
pub mod jobs;
pub mod page;
pub mod store;
#[cfg(test)]
mod tests;

use crate::api::Live;
use crate::monitor;
use serde::Deserialize;
use serde_json::json;
use skipper_core::quality::BadReason;
use skipper_core::{DataType, Quality, Sample, Value};
use skipper_model::calc::DEVICE;
use skipper_model::ResolvedTag;
use skipper_monitor::{Event, Severity};
use skipper_s7::TagUpdate;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tracing::{info, warn};

/// How often there is something to do.
const TICK: Duration = Duration::from_secs(1);
/// Without new results for this long the shown values are no longer true.
const STALE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CalcConfig {
    /// Results are this many seconds behind the clock, so that the values of all servers have
    /// reached the database. Values that come later still are worked in afterwards.
    pub lag_s: u32,
    /// After a longer standstill than this the results start at the present.
    pub max_catch_up_h: u32,
    /// Whose midnight begins a `day`, `week` or `month`.
    pub time_zone: chrono_tz::Tz,
}

impl Default for CalcConfig {
    fn default() -> Self {
        Self {
            lag_s: 5,
            max_catch_up_h: 7 * 24,
            time_zone: chrono_tz::Europe::Amsterdam,
        }
    }
}

static ZONE: std::sync::OnceLock<chrono_tz::Tz> = std::sync::OnceLock::new();

/// Fixed at the start of the process, for the trend tool.
pub fn set_zone(cfg: &CalcConfig) {
    let _ = ZONE.set(cfg.time_zone);
}

pub(crate) fn zone() -> chrono_tz::Tz {
    ZONE.get()
        .copied()
        .unwrap_or_else(|| CalcConfig::default().time_zone)
}

/// The task that calculates. It can be stopped at any moment: results and progress reach the
/// database together.
pub struct Calculator(tokio::task::JoinHandle<()>);

impl Calculator {
    /// `None` when there is nothing to calculate.
    pub fn start(
        cfg: &CalcConfig,
        tags: &[ResolvedTag],
        conn: String,
        max_interval: Duration,
        live: Arc<Live>,
    ) -> Option<Self> {
        if tags.is_empty() {
            return None;
        }
        let engine = engine::Engine::new(cfg, tags, max_interval);
        info!(tags = tags.len(), "calculating values");
        Some(Self(tokio::spawn(run(engine, conn, live))))
    }

    pub async fn stop(self) {
        self.0.abort();
        let _ = self.0.await;
    }
}

async fn run(mut engine: engine::Engine, conn: String, live: Arc<Live>) {
    let mut client = None;
    let mut good_at = Instant::now();
    let mut stopped = false;
    loop {
        let result = step(&mut engine, &mut client, &conn).await;
        let more = match result {
            Ok(done) => {
                good_at = Instant::now();
                if std::mem::take(&mut stopped) {
                    monitor::emit(event(
                        "calc_resumed",
                        Severity::Info,
                        "values are calculated again; what was missed is caught up",
                    ));
                }
                for (tag, reason) in done.problems {
                    monitor::emit(
                        event(
                            "calc_refused",
                            Severity::Error,
                            &format!("{tag} is not calculated: {reason}"),
                        )
                        .cause(reason.clone())
                        .object(tag.split('.').next().unwrap_or(&tag))
                        .params(json!({ "tag": tag, "reason": reason })),
                    );
                }
                publish(&live, done.updates);
                done.more
            }
            Err(e) => {
                client = None;
                engine.forget();
                if !stopped && good_at.elapsed() >= STALE {
                    stopped = true;
                    publish(&live, engine.all_bad(chrono::Utc::now()));
                    monitor::emit(
                        event(
                            "calc_stopped",
                            Severity::Error,
                            &format!("no values are calculated: {e}"),
                        )
                        .cause("history_db")
                        .params(json!({ "error": e.to_string() })),
                    );
                } else if !stopped {
                    warn!(error = %e, "calculating values failed, trying again");
                }
                false
            }
        };
        if !more {
            tokio::time::sleep(TICK).await;
        }
    }
}

async fn step(
    engine: &mut engine::Engine,
    client: &mut Option<tokio_postgres::Client>,
    conn: &str,
) -> Result<engine::Done, tokio_postgres::Error> {
    if client.as_ref().is_none_or(|c| c.is_closed()) {
        let mut c = skipper_historian::connect(conn).await?;
        store::migrate(&mut c).await?;
        *client = Some(c);
    }
    match client {
        // The clock of the database: that is where the values of all servers come together.
        Some(c) => {
            let now = store::now(c).await?;
            engine.tick(c, now).await
        }
        None => Ok(engine::Done::default()),
    }
}

fn event(kind: &str, severity: Severity, message: &str) -> Event {
    Event::new("calc", kind, severity, message)
}

fn publish(live: &Live, updates: Vec<(Arc<str>, Sample)>) {
    if updates.is_empty() {
        return;
    }
    let device: Arc<str> = Arc::from(DEVICE);
    live.apply(Arc::new(
        updates
            .into_iter()
            .map(|(tag, sample)| TagUpdate {
                device: device.clone(),
                tag,
                sample,
            })
            .collect(),
    ));
}

/// A result as a value of the attribute's type; `None` when it does not fit.
fn typed(t: DataType, v: f64) -> Option<Value> {
    let whole = |lo: f64, hi: f64| {
        let r = v.round();
        (lo..=hi).contains(&r).then_some(r)
    };
    Some(match t {
        DataType::Bool => Value::Bool(v != 0.0),
        DataType::Byte => Value::Byte(whole(0.0, 255.0)? as u8),
        DataType::Word => Value::Word(whole(0.0, 65_535.0)? as u16),
        DataType::DWord => Value::DWord(whole(0.0, f64::from(u32::MAX))? as u32),
        DataType::Int => Value::Int(whole(f64::from(i16::MIN), f64::from(i16::MAX))? as i16),
        DataType::DInt => Value::DInt(whole(f64::from(i32::MIN), f64::from(i32::MAX))? as i32),
        _ if v.abs() <= f64::from(f32::MAX) => Value::Real(v as f32),
        _ => return None,
    })
}

/// No result: one of the inputs had no good value.
fn no_value(ts: chrono::DateTime<chrono::Utc>) -> Sample {
    Sample::bad(None, Quality::Bad(BadReason::DeviceFailure), ts)
}
