//! Requests to a database that run on command ([`skipper_model::procedure`]): a stored
//! procedure or statement, started by a button, a script, a change of a tag, a condition or
//! the clock.
//!
//! * [`Procedures`] knows the deployed ones. [`run`] is the one way to run any of them.
//! * [`start`] starts them by themselves, [`api`] is for the screens.
//!
//! Only an engineer can add or change one, and says for each whether it may change data. It
//! runs on the active server of the node that has the database. Whoever starts it finds the
//! values as far as it knows the tags: a screen or script server knows those of all nodes.
//! Nothing is ever sent twice after it reached the database, and nothing leaves a simulation.
//!
//! In the audit trail comes everything that a person starts, everything that may change data,
//! and what fails.

pub mod api;
pub mod start;

use crate::api::Live;
use crate::link::Refusal;
use crate::Audit;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use skipper_audit::{AuditEvent, Category};
use skipper_core::Sample;
use skipper_fetch::{plain, Arg, Data, Fault, FetchDriver, FetchError, Filled, Ran};
use skipper_model::fetch::{Source, SqlSettings};
use skipper_model::procedure::{params, pieces, Name, Param, Piece, Run, ME};
use skipper_model::runtime::{DeviceConfig, Link};
use skipper_monitor::{Event, Severity};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// Together on one server; more than this waits for something that does not answer.
const AT_ONCE: usize = 16;
/// Of a value or answer in the audit trail.
const SHOWN: usize = 200;

/// One that is deployed.
#[derive(Debug)]
pub struct Procedure {
    pub device: String,
    /// `ERP.report_batch`
    pub name: String,
    request: String,
    /// With the stored password.
    source: SqlSettings,
    pieces: Vec<Piece>,
    pub run: Run,
}

impl Procedure {
    fn all(d: &DeviceConfig) -> Vec<Procedure> {
        let Link::Fetch(Source::Sql(s)) = &d.link else {
            return Vec::new();
        };
        let one = |r: &skipper_model::fetch::Request| {
            Some(Procedure {
                device: d.name.clone(),
                name: format!("{}.{}", d.name, r.name),
                request: r.name.clone(),
                source: SqlSettings {
                    requests: Vec::new(),
                    ..s.clone()
                },
                pieces: pieces(&r.text, true).ok()?,
                run: r.run.clone()?,
            })
        };
        s.requests.iter().filter_map(one).collect()
    }

    pub fn params(&self) -> Vec<&Param> {
        params(&self.pieces)
    }

    /// Only these come from outside; tags are looked up here.
    fn check_given(&self, values: &BTreeMap<String, Json>) -> Result<(), String> {
        let params = self.params();
        for n in values.keys() {
            let wanted = |p: &&Param| p.name == Name::Given(n.clone());
            if !params.iter().any(wanted) {
                return Err(format!("{} has no value `{n}`", self.name));
            }
        }
        Ok(())
    }

    /// How long an answer can take.
    fn longest(&self) -> Duration {
        Duration::from_millis(self.source.timeout_ms) + Duration::from_secs(12)
    }
}

/// Ask for one run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Call {
    pub procedure: String,
    #[serde(default)]
    pub object: Option<String>,
    /// By name as in the text. `{"tag": "TA100100.Level"}` is the value of that tag.
    #[serde(default)]
    pub values: BTreeMap<String, Json>,
    /// A user, `script:...` or [`start::BY`].
    #[serde(default)]
    pub by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Json>>,
    pub ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub status: u16,
    pub error: String,
    /// It did not reach the database: later it may work.
    pub again: bool,
    /// The database does not accept the user: not too often, or it locks the account.
    pub login: bool,
}

impl Failure {
    fn new(status: StatusCode, error: impl Into<String>) -> Failure {
        Failure {
            status: status.as_u16(),
            error: error.into(),
            again: false,
            login: false,
        }
    }
}

impl From<Refusal> for Failure {
    fn from(r: Refusal) -> Self {
        Failure {
            status: r.status,
            error: r.error,
            again: false,
            login: false,
        }
    }
}

impl From<Failure> for Refusal {
    fn from(f: Failure) -> Self {
        Refusal {
            status: f.status,
            error: f.error,
        }
    }
}

pub struct Procedures {
    list: RwLock<BTreeMap<String, Arc<Procedure>>>,
    /// Running drivers of databases, for the tags with a result.
    drivers: Mutex<HashMap<String, FetchDriver>>,
    running: Semaphore,
    audit: OnceLock<Arc<Audit>>,
}

impl Default for Procedures {
    fn default() -> Self {
        Procedures {
            list: RwLock::default(),
            drivers: Mutex::default(),
            running: Semaphore::new(AT_ONCE),
            audit: OnceLock::new(),
        }
    }
}

impl Procedures {
    /// Replace them after a deployment.
    pub fn install(&self, devices: &[DeviceConfig]) {
        if let Ok(mut l) = self.list.write() {
            let all = devices.iter().flat_map(Procedure::all);
            *l = all.map(|p| (p.name.clone(), Arc::new(p))).collect();
        }
    }

    pub fn audit(&self, audit: &Arc<Audit>) {
        let _ = self.audit.set(audit.clone());
    }

    pub fn attach(&self, device: &str, driver: &FetchDriver) {
        if let Ok(mut d) = self.drivers.lock() {
            d.insert(device.to_string(), driver.clone());
        }
    }

    pub fn all(&self) -> Vec<Arc<Procedure>> {
        let l = self.list.read();
        l.map(|l| l.values().cloned().collect()).unwrap_or_default()
    }

    fn get(&self, name: &str) -> Result<Arc<Procedure>, Failure> {
        let found = self.list.read().ok().and_then(|l| l.get(name).cloned());
        found.ok_or_else(|| {
            let e = format!("there is no procedure `{name}`; was it deployed?");
            Failure::new(StatusCode::NOT_FOUND, e)
        })
    }
}

/// Look up the values that are not known yet. Also when one is missing the others are kept,
/// so that they stay from the same moment.
fn fill(live: &Live, name: &str, params: &[&Param], call: &mut Call) -> Result<(), Failure> {
    let mut result = Ok(());
    for p in params {
        result = result.and(find(live, name, p, call));
    }
    result
}

fn find(live: &Live, name: &str, param: &Param, call: &mut Call) -> Result<(), Failure> {
    let wrong = |e: String| Failure::new(StatusCode::BAD_REQUEST, e);
    let now = |tag: &str| -> Option<Json> {
        let values = live.values.read().ok()?;
        let s: &Sample = values.get(tag).filter(|s| s.quality.is_good())?;
        plain(s.value.as_ref()?)
    };
    let alone = || wrong(format!("{name} needs an object"));
    let key = param.name.to_string();
    let tag = match (&param.name, call.values.get(&key)) {
        (Name::Object, _) => {
            let o = call.object.clone().ok_or_else(alone)?;
            call.values.insert(ME.into(), json!(o));
            return Ok(());
        }
        (Name::Given(_), Some(v)) => match v.get("tag").and_then(Json::as_str) {
            Some(t) => Some(t.to_string()),
            None => {
                if v.is_null() && !param.optional {
                    return Err(wrong(format!("`{key}` has no value")));
                }
                Arg::from_json(v).map_err(|e| wrong(format!("`{key}`: {e}")))?;
                return Ok(());
            }
        },
        (Name::Given(_), None) => None,
        // Known already: from the server that asks.
        (_, Some(_)) => return Ok(()),
        (n, None) => Some(n.tag(call.object.as_deref()).ok_or_else(alone)?),
    };
    let v = match (tag.as_deref().and_then(now), tag) {
        (Some(v), _) => v,
        (None, _) if param.optional => Json::Null,
        (None, Some(t)) => {
            let known = live.tags.read().is_ok_and(|k| k.contains_key(&t));
            let e = if known {
                format!("`{t}` has no good value now")
            } else {
                format!("there is no tag `{t}` on this server")
            };
            return Err(Failure {
                again: known,
                ..wrong(e)
            });
        }
        (None, None) => return Err(wrong(format!("`{key}` has no value"))),
    };
    call.values.insert(key, v);
    Ok(())
}

/// The text with its values, for the database.
fn filled(pieces: &[Piece], values: &BTreeMap<String, Json>) -> Result<Vec<Filled>, Failure> {
    let one = |piece: &Piece| match piece {
        Piece::Text(t) => Ok(Filled::Text(t.clone())),
        Piece::Value(v) => {
            let v = values.get(&v.name.to_string()).unwrap_or(&Json::Null);
            Arg::from_json(v).map(Filled::Value)
        }
    };
    let all: Result<_, String> = pieces.iter().map(one).collect();
    all.map_err(|e| Failure::new(StatusCode::BAD_REQUEST, e))
}

/// The text of a request with the values of now, to try it. `typed`: what the engineer filled
/// in for the names that have to be given.
pub fn try_values(
    live: &Live,
    text: &str,
    sql: bool,
    object: Option<String>,
    typed: &BTreeMap<String, String>,
) -> Result<Vec<Filled>, String> {
    let pieces = pieces(text, sql)?;
    let own = |v: &String| start::typed(v, object.as_deref());
    let mut call = Call {
        values: typed.iter().map(|(k, v)| (k.clone(), own(v))).collect(),
        object: object.clone(),
        ..Default::default()
    };
    let done = fill(live, "this request", &params(&pieces), &mut call);
    done.and_then(|()| filled(&pieces, &call.values))
        .map_err(|f| f.error)
}

/// Run one, here or on the server that has the database. `call` gets the values that were
/// used.
pub async fn run(live: &Live, call: &mut Call) -> Result<Answer, Failure> {
    let p = live.procedures.get(&call.procedure)?;
    if live.simulation {
        let e = "a simulation environment never reaches another system: nothing was carried out";
        return Err(Failure::new(StatusCode::CONFLICT, e));
    }
    fill(live, &p.name, &p.params(), call)?;
    if let Some(screen) = live.screen.get() {
        let answer = screen.run(&p.device, call.clone(), p.longest()).await;
        return Ok(answer?);
    }
    let away = |e: &str| Failure::new(StatusCode::SERVICE_UNAVAILABLE, e);
    if live.role.read().is_ok_and(|r| *r == "standby") {
        return Err(away("this node is standby; run it via the active node"));
    }
    if !live.drivers.read().is_ok_and(|d| d.contains_key(&p.device)) {
        return Err(away("this database is not in use on this server now"));
    }
    let _permit = live
        .procedures
        .running
        .try_acquire()
        .map_err(|_| away("too many procedures run at the same time"))?;
    let filled = filled(&p.pieces, &call.values)?;
    let start = Instant::now();
    let result = match crate::fetch::readable(&p.source) {
        Ok(s) => skipper_fetch::run(&s, &filled, p.run.writes).await,
        Err(text) => Err(skipper_fetch::NotRun {
            error: FetchError {
                fault: Fault::Settings,
                text,
            },
            again: false,
        }),
    };
    let driver = live.procedures.drivers.lock().ok();
    let driver = driver.and_then(|d| d.get(&p.device).cloned());
    if let Some(d) = driver {
        let result = result.as_ref().map(|t| Data::Table(t.clone()));
        d.ran(Ran {
            request: p.request.clone(),
            object: call.object.clone(),
            result: result.map_err(|e| e.error.clone()),
        })
        .await;
    }
    match result {
        Ok(t) => Ok(Answer {
            columns: t.columns,
            rows: t.rows,
            ms: start.elapsed().as_millis() as u64,
        }),
        Err(e) => {
            let status = match e.error.fault {
                Fault::Timeout => StatusCode::GATEWAY_TIMEOUT,
                _ => StatusCode::BAD_GATEWAY,
            };
            Err(Failure {
                again: e.again && e.error.fault != Fault::Settings,
                login: e.error.fault == Fault::Login,
                ..Failure::new(status, e.error.text)
            })
        }
    }
}

fn short(v: &Json) -> Json {
    match v {
        Json::String(s) if s.chars().count() > SHOWN => {
            json!(s.chars().take(SHOWN).chain(['…']).collect::<String>())
        }
        v => v.clone(),
    }
}

/// How a run looks in the audit trail.
fn event(category: Category, call: &Call, result: &Result<Answer, Failure>) -> AuditEvent {
    let values: BTreeMap<&String, Json> = call.values.iter().map(|(k, v)| (k, short(v))).collect();
    let mut details = json!({ "values": values });
    if let Some(o) = &call.object {
        details["object"] = json!(o);
    }
    if let Ok(a) = result {
        details["ms"] = json!(a.ms);
        details["rows"] = json!(a.rows.len());
        if let Some(r) = a.rows.first() {
            let first = a.columns.iter().zip(r).take(20);
            let first: serde_json::Map<String, Json> =
                first.map(|(c, v)| (c.clone(), short(v))).collect();
            details["result"] = first.into();
        }
    }
    let e = AuditEvent::new(category, "procedure", &call.by)
        .object(call.procedure.clone())
        .details(details);
    match result {
        Ok(_) => e,
        Err(f) => e.failed(&f.error),
    }
}

/// Write down a run that no person started, and say it when it failed.
async fn note(live: &Live, call: &Call, result: &Result<Answer, Failure>, started_by: &str) {
    if let Err(f) = result {
        crate::monitor::emit(
            Event::new(
                format!("procedure:{}", call.procedure),
                "procedure_failed",
                Severity::Warning,
                format!(
                    "{} failed: {}; started by {started_by}",
                    call.procedure, f.error
                ),
            )
            .cause("database")
            .object(call.object.as_deref().unwrap_or(&call.procedure))
            .params(json!({ "procedure": call.procedure, "error": f.error, "trigger": started_by }))
            .repeats(format!("procedure_failed:{}:{}", call.procedure, f.error)),
        );
    }
    let writes = live.procedures.get(&call.procedure);
    if result.is_ok() && !writes.is_ok_and(|p| p.run.writes) {
        return;
    }
    if let Some(a) = live.procedures.audit.get() {
        let mut e = event(Category::Script, call, result);
        if let Some(d) = e.details.as_mut() {
            d["trigger"] = json!(started_by);
        }
        a.record(e).await;
    }
}

/// `run()` in a Python script. The answer goes back to the script host.
pub async fn from_script(live: &Live, msg: &Json) -> Json {
    let script = msg["script"].as_str().unwrap_or_default();
    let mut call = Call {
        procedure: msg["procedure"].as_str().unwrap_or_default().to_string(),
        object: msg["object"].as_str().map(str::to_string),
        values: BTreeMap::new(),
        by: format!("script:{script}"),
    };
    if let Json::Object(v) = &msg["values"] {
        call.values = v.clone().into_iter().collect();
    }
    let known = live.procedures.get(&call.procedure).and_then(|p| {
        p.check_given(&call.values)
            .map_err(|e| Failure::new(StatusCode::BAD_REQUEST, e))
    });
    let result = match known {
        Ok(()) => run(live, &mut call).await,
        Err(e) => Err(e),
    };
    note(live, &call, &result, &format!("script {script}")).await;
    match result {
        Ok(a) => json!({ "op": "answer", "columns": a.columns, "rows": a.rows }),
        Err(f) => json!({ "op": "answer", "error": f.error }),
    }
}

#[cfg(test)]
mod tests;
