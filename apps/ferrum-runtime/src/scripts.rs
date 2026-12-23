//! Supervision of the Python script host (`scripthost.py`, embedded in this binary).
//!
//! The host is a separate process so a script cannot crash or block the runtime. It runs
//! one script at a time; a run that exceeds its timeout gets the process killed and
//! restarted. Tag changes are streamed to the host so scripts read current values
//! without a round trip; writes come back as events and go through the normal write path.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use ferrum_model::ResolvedScript;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{sleep_until, Instant};
use tracing::{info, warn};

use crate::api::{plain, Live};

pub mod api;
pub mod memory;
mod trigger;

const HOST_PY: &str = concat!(
    include_str!("scripts/memory.py"),
    include_str!("scripthost.py")
);

/// How long a run gets to finish when the scripts must stop. Short: the server may be losing
/// its lease, and then has to be done before another one takes over.
const LAST_RUN: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptEvent {
    Loaded {
        count: usize,
        errors: Vec<(String, String)>,
    },
    Write {
        script: String,
        tag: String,
        value: Json,
    },
    Log {
        script: String,
        msg: String,
    },
    Done {
        script: String,
        ms: f64,
    },
    Error {
        script: String,
        msg: String,
        line: Option<u64>,
    },
    /// The host process stopped (crash or timeout) and will be restarted. A script that
    /// exceeded its timeout is disabled until the next deployment.
    Restart {
        reason: String,
        disabled: Option<String>,
    },
}

/// Per-script counters for the API.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptStatus {
    pub trigger: String,
    pub runs: u64,
    pub errors: u64,
    pub last_ms: Option<f64>,
    pub last_error: Option<String>,
}

pub struct ScriptHost {
    live: Arc<Live>,
    ids: Vec<String>,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl ScriptHost {
    pub fn spawn(
        python: String,
        scripts: Vec<ResolvedScript>,
        live: Arc<Live>,
        events: mpsc::Sender<ScriptEvent>,
    ) -> ScriptHost {
        let (stop, stop_rx) = watch::channel(false);
        let ids = scripts.iter().map(|s| s.id.clone()).collect();
        let task = tokio::spawn(supervise(python, scripts, live.clone(), events, stop_rx));
        ScriptHost {
            live,
            ids,
            stop,
            task,
        }
    }

    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
        self.live.script_memory.release(&self.ids).await;
    }
}

async fn supervise(
    python: String,
    scripts: Vec<ResolvedScript>,
    live: Arc<Live>,
    events: mpsc::Sender<ScriptEvent>,
    mut stop: watch::Receiver<bool>,
) {
    let ids: Vec<String> = scripts.iter().map(|s| s.id.clone()).collect();
    tokio::select! {
        () = live.script_memory.take(&ids) => {}
        _ = stop.changed() => return,
    }
    let mut backoff = Duration::from_millis(500);
    let mut disabled: HashSet<String> = HashSet::new();
    loop {
        let started = Instant::now();
        let active: Vec<ResolvedScript> = scripts
            .iter()
            .filter(|s| !disabled.contains(&s.id))
            .cloned()
            .collect();
        let (reason, culprit) = match session(&python, &active, &live, &events, &mut stop).await {
            Ok(()) => return, // asked to stop
            Err(e) => e,
        };
        if let Some(id) = &culprit {
            disabled.insert(id.clone());
            backoff = Duration::from_millis(100); // not the host's fault: restart at once
        }
        let _ = events
            .send(ScriptEvent::Restart {
                reason,
                disabled: culprit,
            })
            .await;
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_millis(500);
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = stop.changed() => return,
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

async fn send(stdin: &mut ChildStdin, msg: &Json) -> Result<(), String> {
    let mut line = msg.to_string();
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("script host stdin: {e}"))
}

fn values_msg<'a>(it: impl Iterator<Item = (&'a str, Option<Json>)>) -> Json {
    let v: serde_json::Map<String, Json> = it
        .map(|(k, v)| (k.to_string(), v.unwrap_or(Json::Null)))
        .collect();
    json!({ "op": "values", "v": v })
}

fn snapshot(live: &Live) -> Json {
    let v = live.values.read();
    match v {
        Ok(v) => values_msg(
            v.iter()
                .map(|(k, s)| (k.as_ref(), s.value.as_ref().map(plain))),
        ),
        Err(_) => json!({ "op": "values", "v": {} }),
    }
}

struct Session {
    child: Child,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// One life of the host process. `Ok` means stop was requested; `Err` carries why it
/// ended and, for a timeout, which script caused it.
async fn session(
    python: &str,
    scripts: &[ResolvedScript],
    live: &Live,
    events: &mpsc::Sender<ScriptEvent>,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), (String, Option<String>)> {
    session_inner(python, scripts, live, events, stop)
        .await
        .map_err(|e| match e {
            Ended::Other(r) => (r, None),
            Ended::Timeout(id) => (format!("script `{id}` exceeded its timeout"), Some(id)),
        })
}

enum Ended {
    Other(String),
    Timeout(String),
}

impl From<String> for Ended {
    fn from(s: String) -> Self {
        Ended::Other(s)
    }
}

impl From<&str> for Ended {
    fn from(s: &str) -> Self {
        Ended::Other(s.to_string())
    }
}

async fn session_inner(
    python: &str,
    scripts: &[ResolvedScript],
    live: &Live,
    events: &mpsc::Sender<ScriptEvent>,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), Ended> {
    let mut child = Command::new(python)
        .args(["-I", "-u", "-c", HOST_PY])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start `{python}`: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let _guard = Session { child };
    let mut lines = BufReader::new(stdout).lines();

    let mut read = async |timeout: Duration| -> Result<Json, String> {
        match tokio::time::timeout(timeout, lines.next_line()).await {
            Err(_) => Err("script host does not answer".into()),
            Ok(Err(e)) => Err(format!("script host stdout: {e}")),
            Ok(Ok(None)) => Err("script host exited".into()),
            Ok(Ok(Some(l))) => {
                serde_json::from_str(&l).map_err(|e| format!("bad line from host: {e}: {l}"))
            }
        }
    };
    let hello = read(Duration::from_secs(10)).await?;
    if hello["op"] != "ready" {
        return Err(format!("unexpected greeting {hello}").into());
    }
    let defs: Vec<Json> = scripts
        .iter()
        .map(|s| json!({ "id": s.id, "instance": s.instance, "code": s.code, "state": live.script_memory.get(&s.id).state }))
        .collect();
    send(&mut stdin, &json!({ "op": "load", "scripts": defs })).await?;
    let loaded = read(Duration::from_secs(30)).await?;
    let errors: Vec<(String, String)> = loaded["errors"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| {
                    (
                        e["id"].as_str().unwrap_or_default().to_string(),
                        e["msg"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let broken: HashSet<String> = errors.iter().map(|e| e.0.clone()).collect();
    let _ = events
        .send(ScriptEvent::Loaded {
            count: loaded["count"].as_u64().unwrap_or(0) as usize,
            errors,
        })
        .await;

    // Subscribe before the snapshot so no change falls between the two.
    let mut rx = live.tx.subscribe();
    send(&mut stdin, &snapshot(live)).await?;

    let runnable = scripts.iter().filter(|s| !broken.contains(&s.id));
    let mut timers: Vec<(&str, Duration, Instant)> = Vec::new();
    let mut on_change: HashMap<&str, Vec<&str>> = HashMap::new();
    let timeouts: HashMap<&str, Duration> = scripts
        .iter()
        .map(|s| (s.id.as_str(), Duration::from_millis(s.timeout_ms)))
        .collect();
    let now = Instant::now();
    for s in runnable {
        if let Some(ms) = s.interval_ms {
            let p = Duration::from_millis(ms);
            timers.push((&s.id, p, now + p));
        }
        if let Some(t) = &s.on_change {
            on_change.entry(t.as_str()).or_default().push(&s.id);
        }
    }
    let mut seen = trigger::Seen::new(live, scripts);
    let mut forgotten = live.script_memory.forgotten();
    // A trigger that changed while no server ran the script.
    let mut queue: VecDeque<&str> = seen.missed(live, &on_change);
    let mut queued: HashSet<&str> = queue.iter().copied().collect();
    let mut running: Option<(&str, Instant)> = None;
    let far = || Instant::now() + Duration::from_secs(3600);

    loop {
        if running.is_none() {
            if let Some(id) = queue.pop_front() {
                queued.remove(id);
                send(&mut stdin, &json!({ "op": "run", "id": id })).await?;
                running = Some((id, Instant::now() + timeouts[id]));
            }
        }
        let next_timer = timers.iter().map(|t| t.2).min().unwrap_or_else(far);
        let deadline = running.map_or_else(far, |r| r.1);
        tokio::select! {
            _ = stop.changed() => {
                // A run that is almost ready may finish, so that its memory goes along.
                if let Some((id, _)) = running {
                    let _ = tokio::time::timeout(LAST_RUN, async {
                        while let Ok(m) = read(LAST_RUN).await {
                            if m["op"] == "ran" {
                                seen.ran(live, id, &m, false);
                                break;
                            }
                            if m["op"] == "write" {
                                let _ = events.send(ScriptEvent::Write {
                                    script: id.to_string(),
                                    tag: m["tag"].as_str().unwrap_or_default().to_string(),
                                    value: m["value"].clone(),
                                }).await;
                            }
                        }
                    }).await;
                }
                return Ok(());
            }
            Ok(id) = forgotten.recv() => send(&mut stdin, &json!({ "op": "forget", "id": id })).await?,
            _ = sleep_until(deadline), if running.is_some() => {
                let id = running.map(|r| r.0).unwrap_or_default();
                return Err(Ended::Timeout(id.to_string()));
            }
            _ = sleep_until(next_timer) => {
                let now = Instant::now();
                for t in timers.iter_mut().filter(|t| t.2 <= now) {
                    t.2 += t.1;
                    if t.2 <= now {
                        t.2 = now + t.1; // fell behind: skip missed runs
                    }
                    if queued.insert(t.0) {
                        queue.push_back(t.0);
                    }
                }
            }
            batch = rx.recv() => match batch {
                Ok(batch) => {
                    let msg = values_msg(batch.iter().map(|u| (u.tag.as_ref(), u.sample.value.as_ref().map(plain))));
                    send(&mut stdin, &msg).await?;
                    for u in batch.iter().filter(|u| seen.is_new(u)) {
                        for id in on_change.get(u.tag.as_ref()).into_iter().flatten() {
                            if queued.insert(id) {
                                queue.push_back(id);
                            }
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!(missed = n, "script host lagged behind tag changes; resending snapshot");
                    send(&mut stdin, &snapshot(live)).await?;
                    for id in seen.missed(live, &on_change) {
                        if queued.insert(id) {
                            queue.push_back(id);
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            msg = read(Duration::from_secs(24 * 3600)) => {
                let msg = msg?;
                let s = |k: &str| msg[k].as_str().unwrap_or_default().to_string();
                let ev = match msg["op"].as_str() {
                    Some("write") => ScriptEvent::Write { script: s("script"), tag: s("tag"), value: msg["value"].clone() },
                    Some("log") => ScriptEvent::Log { script: s("script"), msg: s("msg") },
                    Some("done") => {
                        running = None;
                        ScriptEvent::Done { script: s("id"), ms: msg["ms"].as_f64().unwrap_or(0.0) }
                    }
                    Some("error") => {
                        running = None;
                        ScriptEvent::Error { script: s("id"), msg: s("msg"), line: msg["line"].as_u64() }
                    }
                    Some("ran") => {
                        let id = s("id");
                        seen.ran(live, &id, &msg, queued.contains(id.as_str()));
                        continue;
                    }
                    _ => continue,
                };
                let _ = events.send(ev).await;
            }
        }
    }
}

/// Text form of a JSON value as written by a script, for `Value::parse_as`.
pub fn value_text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The status of scripts that are about to start.
pub fn not_run_yet(scripts: &[ResolvedScript]) -> std::collections::BTreeMap<String, ScriptStatus> {
    let trigger = |s: &ResolvedScript| match (&s.interval_ms, &s.on_change) {
        (Some(ms), _) => format!("every {ms} ms"),
        (_, Some(t)) => format!("on change of {t}"),
        _ => String::new(),
    };
    let status = |s| ScriptStatus {
        trigger: trigger(s),
        ..Default::default()
    };
    scripts.iter().map(|s| (s.id.clone(), status(s))).collect()
}

/// Log the host starting at info level once.
pub fn announce(scripts: &[ResolvedScript]) {
    if !scripts.is_empty() {
        info!(scripts = scripts.len(), "starting script host");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_core::{Sample, Value};
    use ferrum_s7::TagUpdate;

    fn script(id: &str, code: &str, interval: Option<u64>, change: Option<&str>) -> ResolvedScript {
        ResolvedScript {
            id: id.into(),
            instance: id.split('.').next().unwrap_or_default().into(),
            code: code.into(),
            interval_ms: interval,
            on_change: change.map(str::to_string),
            timeout_ms: 300,
        }
    }

    fn update(tag: &str, v: f64) -> Arc<Vec<TagUpdate>> {
        Arc::new(vec![TagUpdate {
            device: Arc::from("PLC"),
            tag: Arc::from(tag),
            sample: Sample::good(Value::Real(v as f32), chrono::Utc::now()),
        }])
    }

    async fn next(
        rx: &mut mpsc::Receiver<ScriptEvent>,
        f: impl Fn(&ScriptEvent) -> bool,
    ) -> ScriptEvent {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match rx.recv().await {
                    Some(e) if f(&e) => return e,
                    Some(_) => {}
                    None => panic!("event channel closed"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no matching event"))
    }

    #[tokio::test]
    async fn runs_scripts_and_survives_a_hanging_one() {
        if std::process::Command::new("python3")
            .arg("-V")
            .output()
            .is_err()
        {
            eprintln!("python3 not available; skipped");
            return;
        }
        let live = Live::new(false);
        let (tx, mut rx) = mpsc::channel(256);
        let host = ScriptHost::spawn(
            "python3".into(),
            vec![
                script("T1.Double", "me.Out = me.In * 2", None, Some("T1.In")),
                script("T1.Hang", "while True:\n    pass", Some(200), None),
                script("T1.Bad", "x = (", Some(1000), None),
            ],
            live.clone(),
            tx,
        );
        let loaded = next(&mut rx, |e| matches!(e, ScriptEvent::Loaded { .. })).await;
        assert!(
            matches!(loaded, ScriptEvent::Loaded { count: 2, ref errors } if errors[0].0 == "T1.Bad")
        );

        // The hanging script gets the host restarted and is then left out.
        let r = next(&mut rx, |e| matches!(e, ScriptEvent::Restart { .. })).await;
        assert!(
            matches!(r, ScriptEvent::Restart { disabled: Some(ref id), .. } if id == "T1.Hang")
        );
        let loaded = next(&mut rx, |e| matches!(e, ScriptEvent::Loaded { .. })).await;
        assert!(matches!(loaded, ScriptEvent::Loaded { count: 1, .. }));

        // Change trigger: a new value of T1.In makes the script write T1.Out.
        tokio::time::sleep(Duration::from_millis(200)).await;
        live.apply(update("T1.In", 21.0));
        let w = next(&mut rx, |e| matches!(e, ScriptEvent::Write { .. })).await;
        match w {
            ScriptEvent::Write { script, tag, value } => {
                assert_eq!((script.as_str(), tag.as_str()), ("T1.Double", "T1.Out"));
                assert_eq!(value.as_f64(), Some(42.0));
            }
            other => panic!("{other:?}"),
        }
        host.shutdown().await;
    }
}
