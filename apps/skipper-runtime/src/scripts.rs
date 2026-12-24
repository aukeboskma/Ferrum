//! Supervision of the Python script host (`scripthost.py`, embedded in this binary).
//!
//! The host is a separate process so a script cannot crash or block the runtime. It runs
//! one script at a time; a run that exceeds its timeout gets the process killed and
//! restarted. Tag changes are streamed to the host so scripts read current values
//! without a round trip; writes come back as events and go through the normal write path.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use skipper_model::ResolvedScript;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{sleep_until, Instant};
use tracing::{info, warn};

use crate::api::Live;

pub mod api;
mod clock;
mod first_scan;
mod history;
pub mod memory;
mod trigger;
pub mod values;

pub use values::value_text;

const HOST_PY: &str = concat!(
    include_str!("scripts/memory.py"),
    include_str!("scripts/values.py"),
    include_str!("scripts/call.py"),
    include_str!("scripts/history.py"),
    include_str!("scripts/shared.py"),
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
        /// `info`, `warn` or `error`.
        level: String,
    },
    Done {
        script: String,
        ms: f64,
    },
    Error {
        script: String,
        msg: String,
        line: Option<u64>,
        /// Exception type, the text of the failing line and the script's frames.
        detail: Json,
        /// What started this run: an interval, or a change of a tag to a value.
        trigger: Option<String>,
    },
    /// The host process stopped (crash or timeout) and will be restarted. A script that
    /// exceeded its timeout is disabled until the next deployment.
    Restart {
        reason: String,
        disabled: Option<String>,
        /// For a timeout: the line the script was on, read from Python's stack dump.
        hang: Option<Json>,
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
        let ids = with_memory(&scripts);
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

/// Shared functions have none.
fn with_memory(scripts: &[ResolvedScript]) -> Vec<String> {
    let own = scripts.iter().filter(|s| !s.shared);
    own.map(|s| s.id.clone()).collect()
}

async fn supervise(
    python: String,
    scripts: Vec<ResolvedScript>,
    live: Arc<Live>,
    events: mpsc::Sender<ScriptEvent>,
    mut stop: watch::Receiver<bool>,
) {
    let ids = with_memory(&scripts);
    tokio::select! {
        () = live.script_memory.take(&ids) => {}
        _ = stop.changed() => return,
    }
    live.script_memory.begin(&scripts);
    let mut backoff = Duration::from_millis(500);
    let mut disabled: HashSet<String> = HashSet::new();
    loop {
        let started = Instant::now();
        let active: Vec<ResolvedScript> = scripts
            .iter()
            .filter(|s| !disabled.contains(&s.id))
            .cloned()
            .collect();
        let (reason, culprit, hang) =
            match session(&python, &active, &live, &events, &mut stop).await {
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
                hang,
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
    live: &Arc<Live>,
    events: &mpsc::Sender<ScriptEvent>,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), (String, Option<String>, Option<Json>)> {
    session_inner(python, scripts, live, events, stop)
        .await
        .map_err(|e| match e {
            Ended::Other(r) => (r, None, None),
            Ended::Timeout(id, hang) => (
                format!("script `{id}` exceeded its timeout"),
                Some(id),
                hang,
            ),
        })
}

enum Ended {
    Other(String),
    Timeout(String, Option<Json>),
}

/// Last lines the host wrote to stderr (Python warnings, stack dumps).
type ErrLines = Arc<std::sync::Mutex<VecDeque<String>>>;

/// Where `script` was in the last stack dump: `{"line": 3, "text": "while True:"}`.
fn hang_location(lines: &VecDeque<String>, script: &ResolvedScript) -> Option<Json> {
    let start = lines
        .iter()
        .rposition(|l| l.contains("most recent call first"))?;
    let needle = format!("File \"{}\", line ", script.id);
    let line: u64 = lines.iter().skip(start).find_map(|l| {
        let rest = &l[l.find(&needle)? + needle.len()..];
        rest.split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    })?;
    let text = script
        .code
        .lines()
        .nth(usize::try_from(line).ok()?.checked_sub(1)?)
        .map(str::trim);
    Some(json!({ "line": line, "text": text }))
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
    live: &Arc<Live>,
    events: &mpsc::Sender<ScriptEvent>,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), Ended> {
    let mut child = Command::new(python)
        .args(["-I", "-u", "-c", HOST_PY])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start `{python}`: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let err_lines: ErrLines = Arc::default();
    if let Some(stderr) = child.stderr.take() {
        let keep = err_lines.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                warn!(target: "scripthost", "{l}");
                if let Ok(mut k) = keep.lock() {
                    k.push_back(l);
                    while k.len() > 200 {
                        k.pop_front();
                    }
                }
            }
        });
    }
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
        .map(|s| json!({ "id": s.id, "instance": s.instance, "code": s.code, "shared": s.shared, "state": live.script_memory.get(&s.id).state }))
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
    send(&mut stdin, &values::snapshot(live)).await?;

    let runnable = scripts
        .iter()
        .filter(|s| !s.shared && !broken.contains(&s.id));
    let mut clocks = clock::Clocks::new(live, runnable.clone(), clock::now());
    let mut every_second = tokio::time::interval(Duration::from_secs(1));
    every_second.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let history = Arc::new(history::Reader::new(live.script_memory.conn()));
    let mut first = first_scan::FirstScan::new(live, runnable.clone());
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
    let mut emptied = live.script_memory.forgotten();
    // A trigger that changed while no server ran the script.
    let mut queue: VecDeque<&str> = seen.missed(live, &on_change);
    for id in first.starting(live).into_iter().rev() {
        queue.push_front(id);
    }
    let mut queued: HashSet<&str> = queue.iter().copied().collect();
    const MISSED: &str = "a change while it did not run";
    let mut triggers: HashMap<&str, String> =
        queue.iter().map(|id| (*id, MISSED.to_string())).collect();
    for id in first.starting(live) {
        triggers.insert(id, "the start".to_string());
    }
    let mut running: Option<(&str, Instant)> = None;
    let mut running_trigger: Option<String> = None;
    let far = || Instant::now() + Duration::from_secs(3600);
    // Answers of procedures and the history. The time a script waits for one does not count.
    let (answered, mut answers) = mpsc::unbounded_channel::<Json>();
    let mut left = Duration::ZERO;

    loop {
        if running.is_none() {
            while let Some(id) = queue.pop_front() {
                if first.hold(live, id) {
                    continue;
                }
                queued.remove(id);
                let timeout = timeouts[id];
                send(
                    &mut stdin,
                    &json!({ "op": "run", "id": id, "timeout_ms": timeout.as_millis() as u64, "first": live.script_memory.is_first(id) }),
                )
                .await?;
                running = Some((id, Instant::now() + timeout));
                running_trigger = triggers.remove(id);
                break;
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
            Some(mut answer) = answers.recv() => {
                answer["left_ms"] = json!(left.as_millis() as u64);
                if let Some(r) = &mut running {
                    r.1 = Instant::now() + left;
                }
                send(&mut stdin, &answer).await?;
            }
            _ = sleep_until(deadline), if running.is_some() => {
                let id = running.map(|r| r.0).unwrap_or_default();
                // The stack dump was written at 80 % of the timeout; give the reader a moment.
                tokio::time::sleep(Duration::from_millis(50)).await;
                let hang = scripts.iter().find(|s| s.id == id).and_then(|s| {
                    let lines = err_lines.lock().ok()?;
                    let mut h = hang_location(&lines, s).unwrap_or_else(|| json!({}));
                    h["trigger"] = json!(running_trigger);
                    h["timeout_ms"] = json!(timeouts[id].as_millis() as u64);
                    Some(h)
                });
                return Err(Ended::Timeout(id.to_string(), hang));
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
                        triggers.insert(t.0, format!("interval {} ms", t.1.as_millis()));
                    }
                }
            }
            _ = every_second.tick(), if !clocks.is_empty() => {
                for (id, at) in clocks.due(live, clock::now()) {
                    if queued.insert(id) {
                        queue.push_back(id);
                    }
                    triggers.insert(id, format!("time {at}"));
                }
            }
            Ok(id) = emptied.recv() => first.again(&id),
            _ = sleep_until(first.next().unwrap_or_else(far)) => {
                for id in first.due() {
                    // What waited for values is still in `queued`.
                    queued.insert(id);
                    if !queue.contains(&id) {
                        queue.push_back(id);
                    }
                }
            }
            batch = rx.recv() => match batch {
                Ok(batch) => {
                    let msg = values::message(batch.iter().map(|u| (u.tag.as_ref(), &u.sample)));
                    send(&mut stdin, &msg).await?;
                    for u in batch.iter().filter(|u| seen.is_new(u)) {
                        for id in on_change.get(u.tag.as_ref()).into_iter().flatten() {
                            if queued.insert(id) {
                                queue.push_back(id);
                            }
                            let v = u.sample.value.as_ref().map_or_else(|| "no value".to_string(), |v| value_text(&values::plain(v)));
                            triggers.insert(id, format!("change of {} to {v}", u.tag));
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!(missed = n, "script host lagged behind tag changes; resending snapshot");
                    send(&mut stdin, &values::snapshot(live)).await?;
                    for id in seen.missed(live, &on_change) {
                        if queued.insert(id) {
                            queue.push_back(id);
                            triggers.insert(id, MISSED.to_string());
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
                    Some(op @ ("run" | "history")) => {
                        let past = (op == "history").then(|| history.clone());
                        let answer = (msg["wait"] != false).then(|| answered.clone());
                        if let (Some(r), Some(_)) = (&mut running, &answer) {
                            left = r.1.saturating_duration_since(Instant::now());
                            r.1 = far();
                        }
                        let live = live.clone();
                        // On its own: once it is sent, it is also written down.
                        tokio::spawn(async move {
                            let a = match past {
                                Some(h) => h.answer(&live, &msg).await,
                                None => crate::procedures::from_script(&live, &msg).await,
                            };
                            answer.map(|tx| tx.send(a))
                        });
                        continue;
                    }
                    Some("log") => ScriptEvent::Log { script: s("script"), msg: s("msg"), level: msg["level"].as_str().unwrap_or("info").to_string() },
                    Some("done") => {
                        running = None;
                        ScriptEvent::Done { script: s("id"), ms: msg["ms"].as_f64().unwrap_or(0.0) }
                    }
                    Some("error") => {
                        running = None;
                        let detail = json!({ "type": msg["type"], "text": msg["text"], "trace": msg["trace"] });
                        ScriptEvent::Error { script: s("id"), msg: s("msg"), line: msg["line"].as_u64(), detail, trigger: running_trigger.take() }
                    }
                    Some("ran") => {
                        let id = s("id");
                        seen.ran(live, &id, &msg, queued.contains(id.as_str()));
                        clocks.ran(live, &id);
                        if let Some(id) = first.starter(&id) {
                            first.ended(live, id);
                        }
                        continue;
                    }
                    _ => continue,
                };
                let _ = events.send(ev).await;
            }
        }
    }
}

/// The status of scripts that are about to start.
pub fn not_run_yet(scripts: &[ResolvedScript]) -> std::collections::BTreeMap<String, ScriptStatus> {
    let trigger = |s: &ResolvedScript| match (&s.interval_ms, &s.on_change) {
        (Some(ms), _) => format!("every {ms} ms"),
        (_, Some(t)) => format!("on change of {t}"),
        _ if s.on_start => "at the start".to_string(),
        _ => match &s.clock {
            Some(c) => format!("at {c}"),
            None => String::new(),
        },
    };
    let status = |s| ScriptStatus {
        trigger: trigger(s),
        ..Default::default()
    };
    let own = scripts.iter().filter(|s| !s.shared);
    own.map(|s| (s.id.clone(), status(s))).collect()
}

/// Log the host starting at info level once.
pub fn announce(scripts: &[ResolvedScript]) {
    if !scripts.is_empty() {
        info!(scripts = scripts.len(), "starting script host");
    }
}

#[cfg(test)]
#[path = "scripts/tests.rs"]
mod abilities;

#[cfg(test)]
mod tests {
    use super::*;

    fn hang_script() -> ResolvedScript {
        ResolvedScript {
            id: "TA100100.Dosing".into(),
            instance: "TA100100".into(),
            code: "x = 1\nwhile True:\n    pass\n".into(),
            interval_ms: Some(1000),
            on_change: None,
            on_start: false,
            clock: None,
            shared: false,
            version: String::new(),
            timeout_ms: 300,
        }
    }

    #[test]
    fn hang_line_from_a_stack_dump() {
        let dump: VecDeque<String> = [
            "Thread 0x00007f (most recent call first):",
            "  File \"TA100100.Dosing\", line 2 in <module>",
            "  File \"<string>\", line 133 in _run",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let h = hang_location(&dump, &hang_script()).expect("test value");
        assert_eq!(h["line"], 2);
        assert_eq!(h["text"], "while True:");
    }
    use skipper_core::{Sample, Value};
    use skipper_s7::TagUpdate;

    fn script(id: &str, code: &str, interval: Option<u64>, change: Option<&str>) -> ResolvedScript {
        ResolvedScript {
            id: id.into(),
            instance: id.split('.').next().unwrap_or_default().into(),
            code: code.into(),
            interval_ms: interval,
            on_change: change.map(str::to_string),
            on_start: false,
            clock: None,
            shared: false,
            version: String::new(),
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
                script("T1.Div", "y = 0\nz = 1 / y", Some(300), None),
            ],
            live.clone(),
            tx,
        );
        let loaded = next(&mut rx, |e| matches!(e, ScriptEvent::Loaded { .. })).await;
        assert!(
            matches!(loaded, ScriptEvent::Loaded { count: 3, ref errors } if errors[0].0 == "T1.Bad")
        );
        // The hanging script gets the host restarted and is then left out.
        let r = next(&mut rx, |e| matches!(e, ScriptEvent::Restart { .. })).await;
        assert!(
            matches!(r, ScriptEvent::Restart { disabled: Some(ref id), .. } if id == "T1.Hang")
        );
        // ... and says on which line it hung, and what started it.
        match &r {
            ScriptEvent::Restart { hang: Some(h), .. } => {
                // Python reports the loop's line or its body, depending on the version.
                assert!(
                    matches!(h["text"].as_str(), Some("while True:" | "pass")),
                    "{h}"
                );
                assert_eq!(h["trigger"], "interval 200 ms");
            }
            other => panic!("no hang location: {other:?}"),
        }
        let loaded = next(&mut rx, |e| matches!(e, ScriptEvent::Loaded { .. })).await;
        assert!(matches!(loaded, ScriptEvent::Loaded { count: 2, .. }));
        // A run time error carries the failing line's text and what started the run.
        let e = next(&mut rx, |e| matches!(e, ScriptEvent::Error { .. })).await;
        match e {
            ScriptEvent::Error {
                script,
                line,
                detail,
                trigger,
                ..
            } => {
                assert_eq!((script.as_str(), line), ("T1.Div", Some(2)));
                assert_eq!(detail["text"], "z = 1 / y");
                assert_eq!(detail["type"], "ZeroDivisionError");
                assert_eq!(trigger.as_deref(), Some("interval 300 ms"));
            }
            other => panic!("{other:?}"),
        }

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
