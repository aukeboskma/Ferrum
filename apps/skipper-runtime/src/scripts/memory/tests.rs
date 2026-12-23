use super::super::{ScriptEvent, ScriptHost};
use super::*;
use crate::api::Live;
use skipper_core::{BadReason, Quality, Sample, Value};
use skipper_model::ResolvedScript;
use skipper_s7::TagUpdate;
use tokio::sync::mpsc;

/// A database schema of its own; `None` without SKIPPER_TEST_PG.
async fn database(name: &str) -> Option<String> {
    let base = std::env::var("SKIPPER_TEST_PG").ok()?;
    let schema = format!("sm_{name}_{}", std::process::id());
    let c = skipper_historian::connect(&base).await.expect("connect");
    let sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};");
    c.batch_execute(&sql).await.expect("schema");
    Some(format!("{base} options='-csearch_path={schema}'"))
}

fn text(s: &str) -> Option<String> {
    Some(s.to_string())
}

/// A server; the background tasks do not matter here.
fn server(conn: &str) -> Arc<Store> {
    let s = Arc::new(Store::default());
    let _ = s.conn.set(conn.to_string());
    s.redundant.store(true, Relaxed);
    s
}

#[tokio::test]
async fn a_late_write_of_the_previous_server_does_nothing() {
    let Some(conn) = database("late").await else {
        return;
    };
    let ids = ["T1.Count".to_string()];
    let (a, b) = (server(&conn), server(&conn));
    a.take(&ids).await;
    assert_eq!(a.get("T1.Count"), Memory::default());
    a.ran("T1.Count", text("{\"n\":1}"), text("true"));
    a.flush().await.expect("flush");

    // A hangs, B takes over and counts on.
    b.take(&ids).await;
    assert_eq!(b.get("T1.Count").state, text("{\"n\":1}"));
    assert_eq!(b.get("T1.Count").seen, text("true"));
    b.ran("T1.Count", text("{\"n\":2}"), None);
    b.flush().await.expect("flush");
    a.ran("T1.Count", text("{\"n\":99}"), None);
    a.release(&ids).await;
    let now = stored(&conn, "T1.Count").await.expect("stored");
    assert_eq!(now.and_then(|n| n.0), text("{\"n\":2}"));

    // And back: not what A had left.
    b.release(&ids).await;
    a.take(&ids).await;
    assert_eq!(a.get("T1.Count").state, text("{\"n\":2}"));
}

#[tokio::test]
async fn without_the_database_the_last_known_memory_counts() {
    let Some(conn) = database("away").await else {
        return;
    };
    let ids = ["T1.Count".to_string()];
    let a = server(&conn);
    a.take(&ids).await;
    a.ran("T1.Count", text("{\"n\":1}"), None);
    a.flush().await.expect("flush");

    // The database is away, and the scripts start again on the same server.
    let away = |s: &Store| -> Arc<Store> {
        let broken = server("host=127.0.0.1 port=1 user=x dbname=x");
        let entries = std::mem::take(&mut *s.entries.lock().expect("lock"));
        *broken.entries.lock().expect("lock") = entries;
        *broken.copy.lock().expect("lock") = s.copy.lock().expect("lock").take();
        broken
    };
    let gone = away(&a);
    gone.ran("T1.Count", text("{\"n\":5}"), None);
    gone.release(&ids).await;
    gone.take(&ids).await;
    assert_eq!(gone.get("T1.Count").state, text("{\"n\":5}"));
    gone.release(&ids).await;

    // It is back, and nobody else ran the script: what could not be stored counts.
    let copy = gone.copy.lock().expect("lock").take();
    let back = server(&conn);
    let mut copy = copy.expect("copy");
    // Taken without the database, so without a claim: another server may have been active.
    assert_eq!(copy["T1.Count"].epoch, None);
    copy.get_mut("T1.Count").expect("entry").epoch = a
        .with_db(|c| Box::pin(newer(c, None)))
        .await
        .expect("rows")
        .1[0]
        .1
        .epoch;
    *back.copy.lock().expect("lock") = Some(copy);
    back.take(&ids).await;
    assert_eq!(back.get("T1.Count").state, text("{\"n\":5}"));
    back.flush().await.expect("flush");
    let now = stored(&conn, "T1.Count").await.expect("stored");
    assert_eq!(now.and_then(|n| n.0), text("{\"n\":5}"));
}

fn script(id: &str, code: &str, interval: Option<u64>, change: Option<&str>) -> ResolvedScript {
    ResolvedScript {
        id: id.into(),
        instance: "T1".into(),
        code: code.into(),
        interval_ms: interval,
        on_change: change.map(str::to_string),
        timeout_ms: 1000,
    }
}

fn say(live: &Live, value: f32, good: bool) {
    let mut sample = Sample::good(Value::Real(value), chrono::Utc::now());
    if !good {
        sample.quality = Quality::Bad(BadReason::NotConnected);
    }
    live.apply(Arc::new(vec![TagUpdate {
        device: "PLC1".into(),
        tag: "T1.In".into(),
        sample,
    }]));
}

async fn next_write(rx: &mut mpsc::Receiver<ScriptEvent>) -> f64 {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await {
                Some(ScriptEvent::Write { value, .. }) => return value.as_f64().unwrap_or(-1.0),
                Some(ScriptEvent::Error { msg, .. }) => panic!("{msg}"),
                Some(ScriptEvent::Log { msg, .. }) => panic!("{msg}"),
                Some(_) => {}
                None => panic!("closed"),
            }
        }
    })
    .await
    .expect("a write")
}

const COUNT: &str = "state['n'] = state.get('n', 0) + 1\nme.Out = state['n']";

#[tokio::test]
async fn a_counter_goes_on_on_another_server() {
    let Some(conn) = database("switch").await else {
        return;
    };
    let start = |live: &Arc<Live>| {
        live.script_memory.persist(&conn, true);
        let (tx, rx) = mpsc::channel(256);
        let list = vec![script("T1.Count", COUNT, None, Some("T1.In"))];
        let host = ScriptHost::spawn("python3".into(), list, live.clone(), tx);
        (host, rx)
    };
    let settle = || tokio::time::sleep(Duration::from_millis(300));

    let a = Live::new(false);
    say(&a, 1.0, true);
    let (host, mut rx) = start(&a);
    assert_eq!(next_write(&mut rx).await, 1.0);
    say(&a, 2.0, true);
    assert_eq!(next_write(&mut rx).await, 2.0);
    // The connection to the PLC fails for a moment: that is no pulse.
    say(&a, 2.0, false);
    say(&a, 2.0, true);
    settle().await;
    assert!(
        !std::iter::from_fn(|| rx.try_recv().ok()).any(|e| matches!(e, ScriptEvent::Write { .. }))
    );
    host.shutdown().await;

    // Nothing changed in between: B has nothing to do until the next pulse.
    let b = Live::new(false);
    let (host, mut rx) = start(&b);
    say(&b, 2.0, true);
    settle().await;
    assert!(
        !std::iter::from_fn(|| rx.try_recv().ok()).any(|e| matches!(e, ScriptEvent::Write { .. }))
    );
    say(&b, 3.0, true);
    assert_eq!(next_write(&mut rx).await, 3.0);
    host.shutdown().await;

    // A pulse that nobody saw still counts.
    say(&a, 4.0, true);
    let a2 = Live::new(false);
    say(&a2, 4.0, true);
    let (host, mut rx) = start(&a2);
    assert_eq!(next_write(&mut rx).await, 4.0);
    // Emptied while it runs.
    assert!(a2.script_memory.forget("T1.Count"));
    settle().await;
    say(&a2, 5.0, true);
    assert_eq!(next_write(&mut rx).await, 1.0);
    host.shutdown().await;
}

#[tokio::test]
async fn memory_survives_a_restart_of_the_host_with_all_its_types() {
    let live = Live::new(false);
    let (tx, mut rx) = mpsc::channel(256);
    let code = "import collections, datetime, os
if 'pid' not in state:
    state.update(pid=os.getpid(), t=(1, 'a'), k={1: {2, 3}}, inf=float('inf'), big=2**80, nul='\\0',
        q=collections.deque([1, 2], 5), d=datetime.datetime(2026, 1, 2, 3, 4), s={'$': 1})
    me.Out = 1
elif state['pid'] != os.getpid():
    ok = (state['t'] == (1, 'a') and state['k'] == {1: {2, 3}} and state['inf'] == float('inf') and state['big'] == 2**80
        and state['nul'] == '\\0' and state['q'].maxlen == 5 and list(state['q']) == [1, 2]
        and state['d'].minute == 4 and state['s'] == {'$': 1})
    me.Out = 2 if ok else repr(state)
else:
    os._exit(1)
";
    let list = vec![script("T1.Types", code, Some(50), None)];
    let host = ScriptHost::spawn("python3".into(), list, live, tx);
    assert_eq!(next_write(&mut rx).await, 1.0);
    assert_eq!(next_write(&mut rx).await, 2.0);
    host.shutdown().await;
}

#[tokio::test]
async fn says_what_cannot_be_kept() {
    let live = Live::new(false);
    let (tx, mut rx) = mpsc::channel(256);
    let list = vec![script(
        "T1.Odd",
        "state['f'] = {'a': object()}",
        Some(50),
        None,
    )];
    let host = ScriptHost::spawn("python3".into(), list, live, tx);
    let msg = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(ScriptEvent::Log { msg, .. }) = rx.recv().await {
                return msg;
            }
        }
    });
    let msg = msg.await.expect("a message");
    assert!(msg.contains("state['f']['a'] is a object"), "{msg}");
    host.shutdown().await;
}
