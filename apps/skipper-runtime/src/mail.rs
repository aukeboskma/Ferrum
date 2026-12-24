//! Mails about alarms and about Skipper itself.
//!
//! | Route                        | Role     | What                                         |
//! |------------------------------|----------|----------------------------------------------|
//! | `GET /mail`                  | engineer | Screen: mail server, rules, sent mails       |
//! | `GET /api/mail`              | engineer | All of that; never the password              |
//! | `PUT /api/mail/server`       | engineer | Change the mail server; audited              |
//! | `POST /api/mail/test`        | engineer | Send a test mail with settings, before saving |
//! | `PUT /api/mail/rules`        | engineer | Make a rule (`id` 0) or change one; audited  |
//! | `DELETE /api/mail/rules/{id}`| engineer | Delete a rule; audited                       |
//!
//! A rule says who gets which alarms ([`Rule`]); [`watch`] applies it and [`task`] sends.
//! [`periods`] finds the events that a rule asks for.
//! Only the active server of a node sends, about its own alarms. The settings are in the
//! configuration database. They are not copied to a new environment: a simulation must not
//! wake up anybody by itself.

mod periods;
mod send;
mod share;
mod task;
mod text;
mod watch;

pub use task::spawn;

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::secrets::{is_encrypted, Secrets};
use anyhow::Context;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_core::alarm::MAX_PRIORITY;
use std::sync::Arc;
use tokio_postgres::Client;
use watch::Topic;

type St = Arc<ApiState>;

const MAX_RULES: usize = 100;

const CONFIG_MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE mail_server (
        only_row   boolean PRIMARY KEY DEFAULT true CHECK (only_row),
        settings   jsonb NOT NULL,
        password   text NOT NULL DEFAULT '',
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE mail_server IS 'Mail server for the mails about alarms. The password must be readable: the mail server asks for it';
    CREATE TABLE mail_rule (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        definition jsonb NOT NULL,
        since      timestamptz NOT NULL DEFAULT now(),
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE mail_rule IS 'Who gets a mail about which alarms';
    COMMENT ON COLUMN mail_rule.since IS 'Alarms from before this moment are not mailed';
    "#,
), (
    2,
    "COMMENT ON TABLE mail_server IS 'Mail server for the mails about alarms. The password is encrypted with a key that is on the servers';",
)];

const HISTORY_MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE mail_out (
        id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        node      text NOT NULL,
        rule      text NOT NULL,
        recipient text NOT NULL,
        subject   text NOT NULL,
        body      text NOT NULL,
        html      text NOT NULL,
        made_at   timestamptz NOT NULL,
        state     text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'sent', 'failed')),
        tries     integer NOT NULL DEFAULT 0,
        error     text,
        sent_at   timestamptz
    );
    CREATE INDEX mail_out_queued ON mail_out (node, id) WHERE state = 'queued';
    CREATE INDEX mail_out_made ON mail_out (made_at);
    COMMENT ON TABLE mail_out IS 'Mails about alarms, one row per address; kept for 90 days';
    CREATE TABLE mail_told (
        node      text NOT NULL,
        rule      bigint NOT NULL,
        tag       text NOT NULL,
        alarm     text NOT NULL,
        raised_at timestamptz NOT NULL,
        priority  smallint NOT NULL,
        message   text NOT NULL,
        over      boolean NOT NULL,
        PRIMARY KEY (node, rule, tag, alarm)
    );
    COMMENT ON TABLE mail_told IS 'Alarms in the list now that a rule has mailed already';
    "#,
    ),
    (
        2,
        r#"
    ALTER TABLE mail_out ADD COLUMN user_name text;
    COMMENT ON COLUMN mail_out.user_name IS 'Who sent it from the screens; empty for a rule';
    "#,
    ),
    (
        3,
        r#"
    CREATE TABLE mail_event (
        rule  bigint NOT NULL,
        event bigint NOT NULL,
        done  boolean NOT NULL,
        at    timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (rule, event)
    );
    CREATE INDEX mail_event_open ON mail_event (event) WHERE NOT done;
    COMMENT ON TABLE mail_event IS 'Events that a rule has mailed already';
    COMMENT ON COLUMN mail_event.done IS 'No mail follows when it is over, or that was sent too';
    "#,
    ),
];

async fn migrate_history(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(c, "mail_out", 7_202_652, HISTORY_MIGRATIONS).await
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Security {
    /// Not encrypted, for a server inside the plant that asks for no password.
    None,
    #[default]
    StartTls,
    Tls,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Server {
    enabled: bool,
    host: String,
    port: u16,
    security: Security,
    /// Empty: log in without a name and password.
    user: String,
    from: String,
    /// Extra certificates to trust (PEM).
    ca_pem: String,
    /// Address of the screens, for the link in a mail.
    url: String,
    /// Time zone of the times in a mail and of the hours in a rule.
    zone: String,
    /// Domains that users may mail screenshots to, next to that of the sender. Left out when
    /// empty: a server with an older version then still reads the settings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    share_domains: Vec<String>,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            enabled: false,
            host: String::new(),
            port: 587,
            security: Security::default(),
            user: String::new(),
            from: String::new(),
            ca_pem: String::new(),
            url: String::new(),
            zone: "UTC".into(),
            share_domains: Vec::new(),
        }
    }
}

impl Server {
    fn zone(&self) -> chrono_tz::Tz {
        self.zone.parse().unwrap_or(chrono_tz::UTC)
    }

    fn tidy(mut self) -> Server {
        for s in [
            &mut self.host,
            &mut self.user,
            &mut self.from,
            &mut self.ca_pem,
            &mut self.url,
        ] {
            *s = s.trim().to_string();
        }
        for d in &mut self.share_domains {
            *d = d.trim().trim_start_matches('@').to_lowercase();
        }
        self.share_domains.retain(|d| !d.is_empty());
        self
    }

    fn check(&self) -> Result<(), String> {
        if self.zone.parse::<chrono_tz::Tz>().is_err() {
            return Err("unknown time zone".into());
        }
        if !self.url.is_empty()
            && !(self.url.starts_with("https://") || self.url.starts_with("http://"))
        {
            return Err("address of the screens: start with https:// or http://".into());
        }
        for d in &self.share_domains {
            share::check_domain(d)?;
        }
        if self.security == Security::None && !self.user.is_empty() {
            return Err("a password only goes over an encrypted connection".into());
        }
        if !self.enabled && self.host.is_empty() {
            return Ok(());
        }
        let host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
        if self.host.is_empty() || !self.host.chars().all(host) {
            return Err("give the name of the mail server".into());
        }
        // Also checks the certificate and the sender.
        send::Sender::new(self, "").map(|_| ())
    }
}

/// Who gets which alarms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rule {
    id: i64,
    #[serde(skip)]
    since: DateTime<Utc>,
    name: String,
    enabled: bool,
    to: Vec<String>,
    lang: String,
    /// Mail about alarms at all.
    alarms: bool,
    /// Alarms with this priority or a more urgent one.
    priority: u16,
    /// These objects and everything below them. Empty: the whole plant.
    objects: Vec<String>,
    /// Only when the alarm lasts this long.
    delay_min: u16,
    /// Only when nobody has acknowledged it by then.
    unacked: bool,
    /// Also when it is over.
    cleared: bool,
    /// At most one mail in this time; what comes in between goes together in the next.
    every_min: u16,
    /// Monday is 1.
    days: Vec<u8>,
    /// Equal to `till`: the whole day.
    from: NaiveTime,
    till: NaiveTime,
    /// Messages of Skipper itself.
    topics: Vec<Topic>,
    /// Events, such as a line that stands still. Left out when not asked for: a server with an
    /// older version then still reads the rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    events: Option<periods::EventRule>,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            id: 0,
            since: DateTime::UNIX_EPOCH,
            name: String::new(),
            enabled: true,
            to: Vec::new(),
            lang: "en".into(),
            alarms: true,
            priority: 250,
            objects: Vec::new(),
            delay_min: 0,
            unacked: false,
            cleared: false,
            every_min: 5,
            days: (1..=7).collect(),
            from: watch::midnight(),
            till: watch::midnight(),
            topics: Vec::new(),
            events: None,
        }
    }
}

impl Rule {
    fn tidy(mut self) -> Rule {
        self.name = self.name.trim().to_string();
        for l in [&mut self.to, &mut self.objects] {
            for s in l.iter_mut() {
                *s = s.trim().to_string();
            }
            l.retain(|s| !s.is_empty());
        }
        self.days.sort_unstable();
        self.days.dedup();
        self
    }

    fn check(&self) -> Result<(), String> {
        if self.name.is_empty() || self.name.chars().count() > 100 {
            return Err("name: 1 to 100 characters".into());
        }
        if self.to.is_empty() || self.to.len() > 50 {
            return Err("give 1 to 50 e-mail addresses".into());
        }
        for a in &self.to {
            send::address(a)?;
        }
        if self.objects.len() > 200 {
            return Err("at most 200 objects".into());
        }
        if !(1..=MAX_PRIORITY).contains(&self.priority) {
            return Err(format!("priority: 1 to {MAX_PRIORITY}"));
        }
        if self.delay_min > 1440 || self.every_min > 1440 {
            return Err("at most 1440 minutes".into());
        }
        if self.days.is_empty() || self.days.iter().any(|d| !(1..=7).contains(d)) {
            return Err("choose at least one day".into());
        }
        if let Some(e) = &self.events {
            e.check()?;
        }
        if !self.alarms && self.topics.is_empty() && self.events.is_none() {
            return Err("choose what the mails are about".into());
        }
        Ok(())
    }

    /// Whether it can be about other alarms than `old`. Those from before the change are
    /// then left alone; otherwise the change would mail everything that is in the list.
    fn reaches_other_than(&self, old: &Rule) -> bool {
        let mut events = self.events.clone();
        if let (Some(e), Some(old)) = (&mut events, &old.events) {
            e.over = old.over;
        }
        let same = Rule {
            name: old.name.clone(),
            to: old.to.clone(),
            lang: old.lang.clone(),
            topics: old.topics.clone(),
            every_min: old.every_min,
            cleared: old.cleared,
            enabled: self.enabled && old.enabled,
            since: old.since,
            events,
            ..self.clone()
        };
        same != *old
    }
}

/// The settings as the task uses them.
#[derive(Clone, Default)]
struct Loaded {
    /// With the password itself; empty when there is a `problem`.
    server: Option<(Server, String)>,
    /// The password as it is in the database, see [`crate::secrets`].
    stored: String,
    /// Why the stored password cannot be used.
    problem: Option<String>,
    rules: Vec<Rule>,
}

impl Loaded {
    fn is_readable(&self) -> bool {
        !self.stored.is_empty() && !is_encrypted(&self.stored)
    }
}

async fn config(st: &ApiState) -> anyhow::Result<Client> {
    let conn = st.config_conn.as_ref();
    let conn = conn.context("no configuration database ([config_db]) configured")?;
    let mut c = skipper_historian::connect(conn).await?;
    crate::trendlib::migrate(&mut c, "mail", 7_202_651, CONFIG_MIGRATIONS).await?;
    Ok(c)
}

async fn read(c: &Client, secrets: &Secrets) -> anyhow::Result<Loaded> {
    let server = c
        .query_opt("SELECT settings, password FROM mail_server", &[])
        .await?;
    let mut loaded = Loaded::default();
    if let Some(r) = server {
        loaded.stored = r.get(1);
        let password = secrets
            .open(PASSWORD, &loaded.stored)
            .map_err(|e| loaded.problem = Some(e.to_string()));
        let server = serde_json::from_value(r.get(0))?;
        loaded.server = Some((server, password.unwrap_or_default()));
    }
    let rows = c
        .query(
            "SELECT id, definition, since FROM mail_rule ORDER BY id",
            &[],
        )
        .await?;
    for r in rows {
        let mut rule: Rule = serde_json::from_value(r.get(1))?;
        rule.id = r.get(0);
        rule.since = r.get(2);
        loaded.rules.push(rule);
    }
    Ok(loaded)
}

/// Where the password belongs, for [`crate::secrets`].
const PASSWORD: &str = "mail_server.password";

/// Encrypt a password that was stored readable, by a version without encryption or before
/// this server had a key.
async fn protect(st: &ApiState, set: &mut Loaded) -> anyhow::Result<()> {
    if !set.is_readable() || !st.secrets.has_key() {
        return Ok(());
    }
    let closed = st.secrets.close(PASSWORD, &set.stored)?;
    let c = config(st).await?;
    let sql = "UPDATE mail_server SET password = $1 WHERE password = $2";
    if c.execute(sql, &[&closed, &set.stored]).await? > 0 {
        // The old text stays in the file of the table until it is written anew.
        c.batch_execute("VACUUM FULL mail_server").await?;
        tracing::info!("the password of the mail server is now stored encrypted");
    }
    set.stored = closed;
    Ok(())
}

async fn load(st: &ApiState) -> anyhow::Result<Loaded> {
    read(&config(st).await?, &st.secrets).await
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/mail", get(page))
        .route("/api/mail", get(show))
        .route("/api/mail/server", put(save_server))
        .route("/api/mail/test", post(test))
        .route("/api/mail/rules", put(save_rule))
        .route("/api/mail/rules/{id}", delete(remove_rule))
        .merge(share::routes())
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Engineer) {
        Ok(_) => Html(include_str!("../web/mail.html")).into_response(),
        Err(r) => r,
    }
}

fn bad(e: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, e.into()).into_response()
}

fn no_database(e: impl std::fmt::Display) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response()
}

/// The last mails, newest first, and the conditions with events.
async fn sent(st: &ApiState) -> anyhow::Result<(Vec<serde_json::Value>, Vec<String>)> {
    let mut c = skipper_historian::connect(&st.historian_conn).await?;
    migrate_history(&mut c).await?;
    let conditions = periods::conditions(&c).await?;
    let rows = c
        .query(
            "SELECT id, node, rule, recipient, subject, body, made_at, state, tries, error, sent_at
               FROM mail_out ORDER BY id DESC LIMIT 200",
            &[],
        )
        .await?;
    let row = |r: &tokio_postgres::Row| {
        json!({
            "id": r.get::<_, i64>(0), "node": r.get::<_, String>(1), "rule": r.get::<_, String>(2),
            "to": r.get::<_, String>(3), "subject": r.get::<_, String>(4),
            "body": r.get::<_, String>(5), "made": r.get::<_, DateTime<Utc>>(6),
            "state": r.get::<_, String>(7), "tries": r.get::<_, i32>(8),
            "error": r.get::<_, Option<String>>(9),
            "sent": r.get::<_, Option<DateTime<Utc>>>(10),
        })
    };
    Ok((rows.iter().map(row).collect(), conditions))
}

async fn show(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let set = match load(&st).await {
        Ok(s) => s,
        Err(e) => return no_database(e),
    };
    let ((log, conditions), log_error) = match sent(&st).await {
        Ok(l) => (l, None),
        Err(e) => (Default::default(), Some(e.to_string())),
    };
    Json(json!({
        "has_password": !set.stored.is_empty(),
        "password_readable": set.is_readable(),
        "password_error": set.problem,
        "server": set.server.map(|(s, _)| s).unwrap_or_default(),
        "rules": set.rules,
        "conditions": conditions,
        "sent": log,
        "sent_error": log_error,
        "simulation": st.live.simulation,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ServerReq {
    server: Server,
    /// Left out: the password that is stored.
    password: Option<String>,
    /// Only for a test: who gets the mail.
    #[serde(default)]
    to: String,
    #[serde(default)]
    lang: String,
}

impl ServerReq {
    /// The settings and the password to use. The stored password is only for the server and
    /// the user that it was given for.
    async fn complete(
        self,
        c: &Client,
        secrets: &Secrets,
    ) -> anyhow::Result<Result<(Server, String), String>> {
        let server = self.server.tidy();
        if let Err(e) = server.check() {
            return Ok(Err(e));
        }
        if server.user.is_empty() {
            return Ok(Ok((server, String::new())));
        }
        if let Some(p) = self.password.filter(|p| !p.is_empty()) {
            return Ok(Ok((server, p)));
        }
        let old = read(c, secrets).await?;
        if let Some(e) = old.problem {
            return Ok(Err(format!("password: {e}")));
        }
        Ok(match old.server {
            Some((old, p))
                if !p.is_empty() && old.host == server.host && old.user == server.user =>
            {
                Ok((server, p))
            }
            _ => Err("give the password for this mail server and user".into()),
        })
    }
}

async fn save_server(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ServerReq>,
) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let stored = async {
        let c = config(&st).await?;
        let old = read(&c, &st.secrets).await?;
        let (server, password) = match req.complete(&c, &st.secrets).await? {
            Ok(x) => x,
            Err(e) => return Ok(Err(e)),
        };
        // The same password stays as it is stored.
        let same =
            old.problem.is_none() && old.server.as_ref().is_some_and(|(_, p)| *p == password);
        let stored = if same && !old.is_readable() {
            old.stored
        } else {
            st.secrets.close(PASSWORD, &password)?
        };
        c.execute(
            "INSERT INTO mail_server (settings, password, changed_by) VALUES ($1, $2, $3)
             ON CONFLICT (only_row) DO UPDATE
                SET settings = $1, password = $2, changed_by = $3, changed_at = now()",
            &[&json!(server), &stored, &user],
        )
        .await?;
        anyhow::Ok(Ok((old.server, server, same)))
    };
    let (old, new, same) = match stored.await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return bad(e),
        Err(e) => return no_database(e),
    };
    let e = AuditEvent::new(Category::Engineering, "mail_server_changed", user)
        .change(old.map(|(o, _)| json!(o)), Some(json!(new)))
        .details(json!({ "password_changed": !same }));
    st.audit.record(e).await;
    Json(json!({ "ok": true })).into_response()
}

async fn test(State(st): State<St>, headers: HeaderMap, Json(req): Json<ServerReq>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let (to, lang) = (req.to.trim().to_string(), req.lang.clone());
    if let Err(e) = send::address(&to) {
        return bad(e);
    }
    let complete = async { req.complete(&config(&st).await?, &st.secrets).await };
    let (server, password) = match complete.await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return bad(e),
        Err(e) => return no_database(e),
    };
    if server.host.is_empty() {
        return bad("give the name of the mail server");
    }
    let t = crate::i18n::Texts::new(&st.i18n, &lang);
    let subject = t.get("mail.test_subject", &[]);
    let body = t.get("mail.test_body", &[("user", &user), ("node", &st.node)]);
    let sent = match send::Sender::new(&server, &password) {
        Ok(s) => {
            s.send(&to, &subject, &body, &format!("<p>{body}</p>"))
                .await
        }
        Err(e) => return bad(e),
    };
    Json(match sent {
        Ok(()) => json!({ "ok": true }),
        Err(f) => json!({ "ok": false, "error": f.error }),
    })
    .into_response()
}

async fn save_rule(State(st): State<St>, headers: HeaderMap, Json(new): Json<Rule>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let new = new.tidy();
    if let Err(e) = new.check() {
        return bad(e);
    }
    let stored = async {
        let c = config(&st).await?;
        let rules = read(&c, &st.secrets).await?.rules;
        let def = json!(new);
        if new.id == 0 {
            if rules.len() >= MAX_RULES {
                return Ok(Err(bad(format!("at most {MAX_RULES} rules"))));
            }
            c.execute(
                "INSERT INTO mail_rule (definition, changed_by) VALUES ($1, $2)",
                &[&def, &user],
            )
            .await?;
            return Ok(Ok(None));
        }
        let Some(old) = rules.into_iter().find(|r| r.id == new.id) else {
            return Ok(Err(gone()));
        };
        c.execute(
            "UPDATE mail_rule SET definition = $2, changed_by = $3, changed_at = now(),
                    since = CASE WHEN $4 THEN now() ELSE since END
              WHERE id = $1",
            &[&new.id, &def, &user, &new.reaches_other_than(&old)],
        )
        .await?;
        anyhow::Ok(Ok(Some(old)))
    };
    let old = match stored.await {
        Ok(Ok(o)) => o,
        Ok(Err(r)) => return r,
        Err(e) => return no_database(e),
    };
    let e = AuditEvent::new(Category::Engineering, "mail_rule_changed", user)
        .object(new.name.clone())
        .change(old.map(|o| json!(o)), Some(json!(new)));
    st.audit.record(e).await;
    Json(json!({ "ok": true })).into_response()
}

fn gone() -> Response {
    (StatusCode::NOT_FOUND, "this rule no longer exists").into_response()
}

async fn remove_rule(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let removed = async {
        let c = config(&st).await?;
        let sql = "DELETE FROM mail_rule WHERE id = $1 RETURNING definition";
        let r = c.query_opt(sql, &[&id]).await?;
        anyhow::Ok(r.map(|r| r.get::<_, serde_json::Value>(0)))
    };
    let old = match removed.await {
        Ok(Some(o)) => o,
        Ok(None) => return gone(),
        Err(e) => return no_database(e),
    };
    let e = AuditEvent::new(Category::Engineering, "mail_rule_deleted", user)
        .object(old["name"].as_str().unwrap_or_default())
        .change(Some(old.clone()), None);
    st.audit.record(e).await;
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod period_tests;
#[cfg(test)]
mod tests;
