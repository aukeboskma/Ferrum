//! Copies the journal of this VM to the `skipper_monitor` database, for the page *Logs*.
//!
//! `journalctl --follow` gives every line as JSON. Lines go to the database in groups, with
//! the place in the journal they came to, so after an outage this goes on exactly where it
//! was: the journal itself is the buffer. A service that floods its log is cut off per
//! minute, with a line that says how many are missing: the database is on the VM that also
//! decides which server is active.

use crate::config::Logs;
use chrono::{DateTime, Utc};
use serde_json::Value as Json;
use skipper_monitor::logs::{self, Line, Position};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{timeout, Instant};
use tokio_postgres::Client;

const BATCH: usize = 500;
/// Longer lines are cut off.
const MAX_CHARS: usize = 8000;
/// Without new lines, tell this often that the log is still followed.
const ALIVE: Duration = Duration::from_secs(30);
/// The log of before the first start of the agent goes along for this long.
const FIRST: &str = "-1d";
/// What journalctl says of a cursor that it cannot use.
const BAD_CURSOR: &str = "Failed to seek to cursor";

/// Never returns: what goes wrong is tried again, with the reason on the page.
pub async fn run(conn: String, node: String, cfg: Logs) {
    let mut warned = false;
    let mut wait = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let Err(e) = follow(&conn, &node, &cfg).await;
        if started.elapsed() > Duration::from_secs(60) {
            warned = false;
            wait = Duration::from_secs(1);
        }
        if !stopped(&e) && !std::mem::replace(&mut warned, true) {
            tracing::warn!(error = %e, "the log of this VM is not copied now; it goes on where it was");
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

/// A signal is systemd that stops the agent, journalctl along with it: nothing is wrong.
fn stopped(error: &str) -> bool {
    error.contains("stopped: signal")
}

async fn follow(conn: &str, node: &str, cfg: &Logs) -> Result<std::convert::Infallible, String> {
    let (mut db, connection) = skipper_pg::connect(conn).await.map_err(|e| e.to_string())?;
    tokio::spawn(connection);
    skipper_monitor::schema::migrate(&mut db)
        .await
        .map_err(|e| e.to_string())?;
    let mut at = logs::position(&db, node).await.map_err(|e| e.to_string())?;
    let r = copy(&mut db, node, cfg, &mut at).await;
    if let Some(e) = r.as_ref().err().filter(|e| !stopped(e)) {
        // The page shows it, if it was not the database itself. From the place that was
        // written: `at` can be past lines that were not.
        if let Ok(mut at) = logs::position(&db, node).await {
            if e.contains(BAD_CURSOR) {
                // From here on by time.
                at.cursor = None;
            }
            let _ = write(&mut db, node, &[], &at, Some(e)).await;
        }
    }
    r
}

async fn write(
    db: &mut Client,
    node: &str,
    lines: &[Line],
    at: &Position,
    error: Option<&str>,
) -> Result<(), String> {
    let w = logs::write(db, node, lines, at, error);
    match timeout(Duration::from_secs(30), w).await {
        Ok(r) => r.map_err(|e| e.to_string()),
        Err(_) => Err("the monitor database does not answer".into()),
    }
}

async fn copy(
    db: &mut Client,
    node: &str,
    cfg: &Logs,
    at: &mut Position,
) -> Result<std::convert::Infallible, String> {
    let from = match (&at.cursor, at.last_ts) {
        (Some(c), _) => format!("--after-cursor={c}"),
        (None, Some(t)) => format!("--since=@{}", t.timestamp()),
        (None, None) => format!("--since={FIRST}"),
    };
    // Without a cursor the first second can have lines that are there already.
    let known = at.last_ts.filter(|_| at.cursor.is_none());
    let mut child = tokio::process::Command::new("journalctl")
        .args([
            "--follow",
            "--no-tail",
            "--all",
            "--output=json",
            "--priority=info",
        ])
        .arg("--output-fields=MESSAGE,PRIORITY,UNIT,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,_COMM,_PID")
        .arg(from)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot run journalctl: {e}"))?;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("journalctl gives nothing".into());
    };
    // journalctl also says here that it may not see everything.
    let said = Arc::new(Mutex::new(None::<String>));
    let heard = said.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(err).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let mut s = heard.lock().unwrap_or_else(|e| e.into_inner());
            if s.is_none() && !l.trim().is_empty() {
                *s = Some(l.trim().to_string());
            }
        }
    });
    let said = || said.lock().unwrap_or_else(|e| e.into_inner()).clone();

    let mut entries = BufReader::new(out).lines();
    let mut limiter = Limiter::new(cfg.max_per_minute);
    let mut batch: Vec<Line> = Vec::new();
    let mut moved = false;
    let mut told: Option<Instant> = None;
    let mut purge_at = Instant::now() + Duration::from_secs(90);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let quiet = tokio::select! {
            l = entries.next_line() => {
                let Some(l) = l.map_err(|e| e.to_string())? else {
                    let status = child.wait().await.map_err(|e| e.to_string())?;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    return Err(said().unwrap_or_else(|| format!("journalctl stopped: {status}")));
                };
                let Some((cursor, line)) = parse(&l) else { continue };
                if known.is_some_and(|t| line.ts <= t) {
                    continue;
                }
                moved = true;
                at.cursor = Some(cursor);
                at.last_ts = Some(line.ts);
                limiter.pass(line, &mut batch);
                if batch.len() < BATCH {
                    continue;
                }
                false
            }
            _ = tick.tick() => true,
        };
        if quiet {
            // While it catches up the time of the log counts, not the clock.
            let now = if moved {
                at.last_ts.unwrap_or_else(Utc::now)
            } else {
                Utc::now()
            };
            limiter.close(now, &mut batch);
        }
        if moved || !batch.is_empty() || told.is_none_or(|t| t.elapsed() >= ALIVE) {
            write(db, node, &batch, at, said().as_deref()).await?;
            batch.clear();
            moved = false;
            told = Some(Instant::now());
        }
        if Instant::now() >= purge_at {
            purge_at = Instant::now() + Duration::from_secs(3600);
            logs::purge(db, node, cfg.days, cfg.max_lines)
                .await
                .map_err(|e| e.to_string())?;
        }
    }
}

/// Counts the lines of each source per minute.
struct Limiter {
    max: u32,
    seen: HashMap<String, (i64, u32)>,
}

impl Limiter {
    fn new(max: u32) -> Limiter {
        Limiter {
            max: max.max(1),
            seen: HashMap::new(),
        }
    }

    fn missing(&self, source: &str, minute: i64, n: u32) -> Option<Line> {
        let more = n.checked_sub(self.max).filter(|m| *m > 0)?;
        Some(Line {
            ts: DateTime::from_timestamp((minute + 1) * 60, 0)? - chrono::TimeDelta::microseconds(1),
            source: source.to_string(),
            priority: 4,
            pid: None,
            message: format!(
                "[skipper-agent] {more} more lines in this minute are left out here; they are in the journal of this VM"
            ),
        })
    }

    fn pass(&mut self, line: Line, out: &mut Vec<Line>) {
        let minute = line.ts.timestamp().div_euclid(60);
        let was = self.seen.get(&line.source).copied();
        let n = match was {
            Some((m, n)) if m == minute => n + 1,
            Some((m, n)) => {
                out.extend(self.missing(&line.source, m, n));
                1
            }
            None => 1,
        };
        self.seen.insert(line.source.clone(), (minute, n));
        if n <= self.max {
            out.push(line);
        }
    }

    /// The minutes that are over at `now`.
    fn close(&mut self, now: DateTime<Utc>, out: &mut Vec<Line>) {
        let minute = now.timestamp().div_euclid(60);
        let over: Vec<_> = self
            .seen
            .iter()
            .filter(|(_, (m, _))| *m < minute)
            .map(|(s, (m, n))| (s.clone(), *m, *n))
            .collect();
        for (source, m, n) in over {
            out.extend(self.missing(&source, m, n));
            self.seen.remove(&source);
        }
    }
}

/// A field of the journal: text, or bytes when it has other characters (such as colours).
fn field(v: &Json) -> Option<String> {
    match v {
        Json::String(s) => Some(s.clone()),
        Json::Array(a) if a.first().is_some_and(Json::is_number) => {
            let bytes: Vec<u8> = a
                .iter()
                .filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                .collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        // The same field more than once.
        Json::Array(a) => a.first().and_then(field),
        _ => None,
    }
}

/// One line of `journalctl --output=json`: the cursor and the line.
fn parse(json: &str) -> Option<(String, Line)> {
    let v: Json = serde_json::from_str(json).ok()?;
    let get = |k: &str| field(&v[k]);
    let cursor = get("__CURSOR")?;
    let ts = DateTime::from_timestamp_micros(get("__REALTIME_TIMESTAMP")?.parse().ok()?)?;
    let program = get("SYSLOG_IDENTIFIER")
        .or_else(|| get("_COMM"))
        .filter(|s| !s.is_empty());
    let service = |u: String| u.strip_suffix(".service").map(str::to_string);
    let source = get("UNIT")
        .filter(|_| program.as_deref() == Some("systemd"))
        .or_else(|| get("_SYSTEMD_UNIT"))
        .and_then(service)
        .or(program)
        .unwrap_or_else(|| "?".into());
    let priority = get("PRIORITY").and_then(|p| p.parse().ok()).unwrap_or(6);
    let (found, message) = level(&plain(&get("MESSAGE").unwrap_or_default()));
    let message = hide_passwords(&message);
    let message = match message.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => format!("{}…", &message[..i]),
        None => message,
    };
    Some((
        cursor,
        Line {
            ts,
            source,
            priority: found.unwrap_or(priority).clamp(0, 7),
            pid: get("_PID").and_then(|p| p.parse().ok()),
            message,
        },
    ))
}

/// Without colours and other characters for a terminal.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn severity(word: &str) -> Option<i16> {
    Some(match word {
        "TRACE" | "DEBUG" => 7,
        "INFO" | "NOTICE" | "LOG" => 6,
        "WARN" | "WARNING" => 4,
        "ERROR" | "FATAL" => 3,
        "CRITICAL" | "PANIC" => 2,
        _ => return None,
    })
}

/// Programs that write to their standard output (Skipper itself, Patroni, etcd) have no
/// severity in the journal; it is in their text. The time and severity at the start go,
/// because the page has them already.
fn level(s: &str) -> (Option<i16>, String) {
    let all = || s.to_string();
    // Skipper: `2026-12-24T10:00:00.123456Z  WARN skipper_runtime: text`,
    // Patroni: `2026-12-24 10:00:00,123 WARNING: text`.
    if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let stamp = |w: &str| {
            w.len() >= 8 && w.contains([':', '-']) && w.starts_with(|c: char| c.is_ascii_digit())
        };
        let mut rest = s;
        while let Some((_, r)) = rest.split_once(' ').filter(|(w, _)| stamp(w)) {
            rest = r.trim_start_matches(' ');
        }
        let (word, text) = rest.split_once(' ').unwrap_or((rest, ""));
        if let Some(p) = severity(word.trim_end_matches(':')) {
            return (Some(p), text.trim_start_matches(' ').to_string());
        }
        // PostgreSQL has the process and the user in between, and two spaces after it.
        let head = s.lines().next().unwrap_or("");
        let found = head
            .split_once(":  ")
            .and_then(|(before, _)| severity(before.rsplit(' ').next()?));
        return (found, all());
    }
    // etcd: `{"level":"warn","ts":...}`.
    if let Some(r) = s.strip_prefix("{\"level\":\"") {
        let word = r.split('"').next().unwrap_or("").to_ascii_uppercase();
        return (severity(&word), all());
    }
    (None, all())
}

/// `password=...`, `PASSWORD '...'` and `"password": "..."` lose their value: a command or a
/// statement that failed can have one.
fn hide_passwords(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut done = 0;
    for (i, w) in lower.match_indices("password") {
        let start = i + w.len();
        if start < done {
            continue;
        }
        let after = &s[start..];
        let value = after.trim_start_matches(['"', '\'', ' ', '=', ':']);
        let between = &after[..after.len() - value.len()];
        let quote = between.chars().last().filter(|c| matches!(c, '"' | '\''));
        if !between.contains(['=', ':']) && quote.is_none() {
            continue;
        }
        let end = match quote {
            Some(q) => value.find(q),
            None => value.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';')),
        }
        .unwrap_or(value.len());
        if end == 0 {
            continue;
        }
        let from = start + between.len();
        out.push_str(&s[done..from]);
        out.push_str("***");
        done = from + end;
    }
    out.push_str(&s[done..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(more: Json) -> Line {
        let mut v = json!({ "__CURSOR": "s=1;i=2", "__REALTIME_TIMESTAMP": "1798106400123456", "PRIORITY": "6" });
        for (k, x) in more.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        let (cursor, line) = parse(&v.to_string()).expect("a line");
        assert_eq!(cursor, "s=1;i=2");
        line
    }

    #[test]
    fn a_line_of_skipper_with_colours() {
        let text = "\x1b[2m2026-12-24T10:00:00.123456Z\x1b[0m \x1b[33m WARN\x1b[0m \x1b[2mskipper_runtime\x1b[0m\x1b[2m:\x1b[0m lease is late \x1b[3mms\x1b[0m=12";
        let l = entry(
            json!({ "MESSAGE": text.as_bytes(), "_SYSTEMD_UNIT": "skipper-runtime.service", "SYSLOG_IDENTIFIER": "skipper-runtime", "_PID": "812" }),
        );
        assert_eq!(l.source, "skipper-runtime");
        assert_eq!((l.priority, l.pid), (4, Some(812)));
        assert_eq!(l.message, "skipper_runtime: lease is late ms=12");
        assert_eq!(l.ts.timestamp_subsec_micros(), 123_456);
    }

    #[test]
    fn the_source_is_the_service_a_line_is_about() {
        let l = entry(
            json!({ "MESSAGE": "Started x.", "UNIT": "x.service", "_SYSTEMD_UNIT": "init.scope", "SYSLOG_IDENTIFIER": "systemd" }),
        );
        assert_eq!(l.source, "x");
        let l = entry(
            json!({ "MESSAGE": "a", "_SYSTEMD_UNIT": "session-3.scope", "SYSLOG_IDENTIFIER": "sudo" }),
        );
        assert_eq!(l.source, "sudo");
        let l = entry(json!({ "MESSAGE": null, "PRIORITY": "3", "SYSLOG_IDENTIFIER": "kernel" }));
        assert_eq!((l.source.as_str(), l.priority), ("kernel", 3));
        assert!(parse("no json").is_none());
    }

    #[test]
    fn severity_from_the_text() {
        let f = |s: &str| level(s);
        assert_eq!(
            f("2026-12-24 10:00:00,123 ERROR: no votes"),
            (Some(3), "no votes".into())
        );
        let pg = "2026-12-24 10:00:00.123 CET [812] skipper@skipper_config FATAL:  the database system is starting up";
        assert_eq!(f(pg), (Some(3), pg.into()));
        let pg = "2026-12-24 10:00:00.123 CET [812] LOG:  checkpoint complete: wrote 3 buffers";
        assert_eq!(f(pg), (Some(6), pg.into()));
        assert_eq!(f("{\"level\":\"warn\",\"msg\":\"slow\"}").0, Some(4));
        assert_eq!(f("ERROR in the middle of nothing").0, None);
        assert_eq!(f("10 lines"), (None, "10 lines".into()));
        assert_eq!(f("é"), (None, "é".into()));
    }

    #[test]
    fn passwords_do_not_go_along() {
        let h = hide_passwords;
        assert_eq!(
            h("host=x password=geheim dbname=y"),
            "host=x password=*** dbname=y"
        );
        assert_eq!(
            h("ALTER ROLE a PASSWORD 'ge heim' b"),
            "ALTER ROLE a PASSWORD '***' b"
        );
        assert_eq!(
            h("{\"password\": \"x\", \"b\": 1}"),
            "{\"password\": \"***\", \"b\": 1}"
        );
        assert_eq!(h("SKIPPER_DB_PASSWORD=x"), "SKIPPER_DB_PASSWORD=***");
        let same = "Failed password for é from 192.0.2.1; password";
        assert_eq!(h(same), same);
    }

    #[test]
    fn a_flood_is_cut_off_and_counted() {
        let line = |s: i64, source: &str| Line {
            ts: DateTime::from_timestamp(1_800_000_000 + s, 0).expect("time"),
            source: source.into(),
            priority: 6,
            pid: None,
            message: "x".into(),
        };
        let (mut l, mut out) = (Limiter::new(3), Vec::new());
        for i in 0..10 {
            l.pass(line(i, "a"), &mut out);
        }
        l.pass(line(10, "b"), &mut out);
        assert_eq!(out.len(), 4);
        // The next minute tells what is missing, before its own line.
        out.clear();
        l.pass(line(60, "a"), &mut out);
        assert_eq!(out.len(), 2);
        assert!(
            out[0].message.contains("7 more lines"),
            "{}",
            out[0].message
        );
        assert!(out[0].ts < out[1].ts);
        // And without a next line, the clock does.
        out.clear();
        for _ in 0..4 {
            l.pass(line(61, "a"), &mut out);
        }
        out.clear();
        l.close(line(100, "a").ts, &mut out);
        assert!(out.is_empty());
        l.close(line(120, "a").ts, &mut out);
        assert!(out[0].message.contains("2 more lines"));
        assert!(l.seen.is_empty());
    }
}
