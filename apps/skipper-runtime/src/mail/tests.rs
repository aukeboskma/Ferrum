//! The whole way from an alarm to the mail server, with a mail server of its own.
//! Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.

use super::*;
use crate::test_support::{body, headers, state};
use serde_json::Value;
use skipper_alarms::{AlarmState, Phase};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Default)]
pub(super) struct Mailbox {
    got: Mutex<Vec<String>>,
    busy: AtomicBool,
}

impl Mailbox {
    pub(super) fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.got.lock().expect("lock"))
    }
}

/// A mail server that keeps what it gets, refuses `wrong@…`, and can be too busy.
pub(super) async fn mail_server() -> (u16, Arc<Mailbox>) {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("address").port();
    let mails = Arc::new(Mailbox::default());
    let keep = mails.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve(BufReader::new(s), keep.clone()));
        }
    });
    (port, mails)
}

async fn serve(
    mut s: BufReader<tokio::net::TcpStream>,
    mails: Arc<Mailbox>,
) -> std::io::Result<()> {
    s.write_all(b"220 test\r\n").await?;
    let (mut line, mut mail, mut data) = (String::new(), String::new(), false);
    loop {
        line.clear();
        if s.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        if data && line != ".\r\n" {
            mail.push_str(&line);
            continue;
        }
        let answer: &[u8] = if data {
            data = false;
            mails
                .got
                .lock()
                .expect("lock")
                .push(std::mem::take(&mut mail));
            b"250 ok\r\n"
        } else if line.starts_with("MAIL") && mails.busy.load(Ordering::Relaxed) {
            b"451 try again later\r\n"
        } else if line.starts_with("RCPT TO:<wrong@") {
            b"550 no such user\r\n"
        } else if line.starts_with("DATA") {
            data = true;
            b"354 go\r\n"
        } else {
            b"250 ok\r\n"
        };
        s.write_all(answer).await?;
    }
}

fn alarm(tag: &str) -> AlarmState {
    let ts = Utc::now() - chrono::Duration::seconds(30);
    AlarmState {
        tag: Arc::from(tag),
        alarm: "HI".into(),
        phase: Phase::ActiveUnacked,
        priority: 100,
        message: "Level high".into(),
        message_i18n: Default::default(),
        value: None,
        raised_at: ts,
        changed_at: ts,
        acked_by: None,
        shelved_until: None,
        count: 1,
    }
}

fn raise(st: &ApiState, tag: &str) {
    let mut e = st.live.alarms.lock().expect("lock");
    e.restore([alarm(tag)]);
}

pub(super) async fn database(schema: &str) -> Option<(Client, St)> {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return None;
    };
    let admin = skipper_historian::connect(&conn).await.expect("connect");
    let fresh = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}");
    admin.batch_execute(&fresh).await.expect("schema");
    let conn = format!("{conn} options='-c search_path={schema}'");
    let mut st = state(conn.clone());
    Arc::get_mut(&mut st).expect("one owner").config_conn = Some(conn);
    Some((admin, st))
}

pub(super) async fn put_server(st: &St, server: &Server, password: Option<&str>) -> Response {
    let req = ServerReq {
        server: server.clone(),
        password: password.map(Into::into),
        to: String::new(),
        lang: String::new(),
    };
    save_server(State(st.clone()), headers("engineer"), Json(req)).await
}

async fn shown(st: &St) -> Value {
    body(show(State(st.clone()), headers("engineer")).await).await
}

#[tokio::test]
async fn password_is_never_shown_nor_sent_to_another_server() {
    let Some((admin, st)) = database("mail_password_test").await else {
        return;
    };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let r = show(State(st.clone()), headers("viewer")).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let mut server = Server {
        host: "mail.example.com".into(),
        user: "scada".into(),
        from: "Skipper <scada@example.com>".into(),
        ..Server::default()
    };
    let r = put_server(&st, &server, None).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "no password yet");
    body(put_server(&st, &server, Some("s3cret-Word")).await).await;
    server.port = 465;
    body(put_server(&st, &server, None).await).await;
    let v = shown(&st).await;
    assert_eq!(
        (&v["has_password"], &v["server"]["port"]),
        (&json!(true), &json!(465))
    );
    assert!(!v.to_string().contains("s3cret-Word"));
    assert_eq!(v["password_readable"], json!(true), "no key");

    // A server that has the key encrypts what is there, and uses it.
    let key = |c: &str| crate::secrets::Secrets::from_text(&c.repeat(40)).expect("key");
    let stored = async || -> String {
        let c = config(&st).await.expect("config");
        let sql = "SELECT password FROM mail_server";
        c.query_one(sql, &[]).await.expect("row").get(0)
    };
    assert_eq!(stored().await, "s3cret-Word");
    let mut keyed = state(st.historian_conn.clone());
    let s = Arc::get_mut(&mut keyed).expect("one owner");
    (s.config_conn, s.secrets) = (st.config_conn.clone(), key("a"));
    let mut set = load(&keyed).await.expect("load");
    protect(&keyed, &mut set).await.expect("protect");
    let closed = stored().await;
    assert!(is_encrypted(&closed) && !closed.contains("s3cret"));
    let used = async || load(&keyed).await.expect("load").server;
    assert_eq!(used().await.expect("server").1, "s3cret-Word");
    // Another setting keeps it; a new one is stored encrypted at once.
    body(put_server(&keyed, &server, None).await).await;
    assert_eq!(stored().await, closed);
    body(put_server(&keyed, &server, Some("0ther-Word")).await).await;
    assert!(is_encrypted(&stored().await));
    let v = shown(&keyed).await;
    assert_eq!(v["password_readable"], json!(false));
    assert_eq!(v["password_error"], Value::Null);
    assert_eq!(used().await.expect("server").1, "0ther-Word");
    // Without the right key it says why.
    let v = shown(&st).await;
    assert!(v["password_error"].to_string().contains("no key"));
    let s = Arc::get_mut(&mut keyed).expect("one owner");
    s.secrets = key("b");
    let v = shown(&keyed).await;
    assert!(v["password_error"].to_string().contains("another"));
    // Somebody who changes the host must know the password.
    server.host = "mail.example.org".into();
    let r = put_server(&st, &server, None).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    server.security = Security::None;
    let r = put_server(&st, &server, Some("x")).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "password in the clear");
    let drop = "DROP SCHEMA mail_password_test CASCADE";
    admin.batch_execute(drop).await.expect("drop");
}

#[tokio::test]
async fn from_alarm_to_mail() {
    let Some((admin, st)) = database("mail_test").await else {
        return;
    };
    let (port, mails) = mail_server().await;
    let server = Server {
        enabled: true,
        host: "127.0.0.1".into(),
        port,
        security: Security::None,
        from: "Skipper <scada@example.com>".into(),
        ..Server::default()
    };
    body(put_server(&st, &server, None).await).await;
    let to = ["wrong@example.com", "duty@example.com"];
    let rule = Rule {
        name: "Duty".into(),
        to: to.map(Into::into).into(),
        every_min: 0,
        ..Rule::default()
    };
    body(save_rule(State(st.clone()), headers("engineer"), Json(rule)).await).await;
    // As if the rule was made yesterday.
    let c = config(&st).await.expect("config");
    c.execute("UPDATE mail_rule SET since = now() - interval '1 day'", &[])
        .await
        .expect("since");
    let set = load(&st).await.expect("load");

    // One wrong address does not stop the other.
    raise(&st, "TA100100.Level");
    let mut m = task::Mailer::default();
    m.load(&st).await.expect("load");
    m.look(&st, &set, &server, task::epoch(&st.live));
    m.save(&st).await.expect("save");
    m.send(&st, &server, "").await;
    let got = mails.take();
    assert_eq!(got.len(), 1);
    assert!(got[0].contains("To: duty@example.com") && got[0].contains("Level high"));
    let v = shown(&st).await;
    let states = |v: &Value| {
        let l = v["sent"].as_array().expect("list").clone();
        let s = |m: &Value| format!("{} {}", m["to"], m["state"]).replace('"', "");
        l.iter().map(s).collect::<Vec<_>>()
    };
    assert_eq!(
        states(&v),
        ["duty@example.com sent", "wrong@example.com queued"]
    );
    assert!(v["sent"][1]["error"].to_string().contains("no such user"));

    // The server is busy, and this node stops with the mail still in the queue.
    c.execute(
        "UPDATE mail_out SET state = 'failed' WHERE state = 'queued'",
        &[],
    )
    .await
    .expect("no more tries");
    mails.busy.store(true, Ordering::Relaxed);
    raise(&st, "TA100200.Level");
    m.look(&st, &set, &server, task::epoch(&st.live));
    m.save(&st).await.expect("save");
    m.send(&st, &server, "").await;
    assert!(mails.take().is_empty());

    // The next one sends it, and nothing about the alarm that was mailed already.
    mails.busy.store(false, Ordering::Relaxed);
    let mut m = task::Mailer::default();
    m.load(&st).await.expect("load");
    m.look(&st, &set, &server, task::epoch(&st.live));
    m.save(&st).await.expect("save");
    m.send(&st, &server, "").await;
    let got = mails.take();
    assert_eq!(got.len(), 1);
    assert!(got[0].contains("TA100200") && !got[0].contains("TA100100"));

    // Another list than the one that was looked at (switchover): nothing is over.
    let old = task::epoch(&st.live);
    st.live.alarms.lock().expect("lock").clear_states();
    m.look(&st, &set, &server, old);
    let n = c.query("SELECT 1 FROM mail_told", &[]).await.expect("told");
    assert_eq!(n.len(), 2);
    admin
        .batch_execute("DROP SCHEMA mail_test CASCADE")
        .await
        .expect("drop");
}
