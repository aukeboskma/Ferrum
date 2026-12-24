//! Users mail a screenshot from the screens.
//!
//! | Route                             | Role     | What                                          |
//! |-----------------------------------|----------|-----------------------------------------------|
//! | `GET /api/screenshots/mail`       | operator | Whether it is possible, to whom, last addresses |
//! | `POST /api/screenshots/{id}/mail` | operator | Mail a screenshot; audited                    |
//!
//! Sent at once, not through the queue of [`super::task`]: the user waits for the answer and
//! can try again. The mail is in the list of sent mails, without the picture.
//!
//! Plant data leaves Skipper here. So only operators and engineers do this, and only to the
//! domain of the sender address plus the domains that an engineer added.

use super::send::{address, Attachment, Failure, Sender};
use super::text::{escape, short};
use super::{bad, load, migrate_history, no_database, Loaded, Server, St};
use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::i18n::Texts;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use tokio_postgres::Client;
use tracing::warn;

const MAX_TO: usize = 10;
const MAX_TEXT: usize = 2000;
/// Addresses per user per hour. Enough for work, too few for a flood.
const MAX_HOUR: i64 = 60;
/// What `mail_out.rule` says for these mails.
const RULE: &str = "Screenshot";

pub fn routes() -> Router<St> {
    Router::new()
        .route("/api/screenshots/mail", get(show))
        .route("/api/screenshots/{id}/mail", post(mail))
}

/// `*.example.com` is not needed: a domain counts with everything below it. `*` is everybody.
pub(super) fn check_domain(d: &str) -> Result<(), String> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    if d == "*" || (d.contains('.') && !d.starts_with('.') && d.chars().all(ok)) {
        Ok(())
    } else {
        Err(format!("`{d}` is not a domain such as example.com"))
    }
}

/// The domains that users may mail to.
fn domains(s: &Server) -> Vec<String> {
    let own = address(&s.from).map(|a| a.email.domain().to_lowercase());
    let mut out: Vec<String> = own.into_iter().collect();
    out.extend(s.share_domains.iter().cloned());
    out.dedup();
    out
}

fn allowed(to: &str, domains: &[String]) -> bool {
    let to = to.to_lowercase();
    domains
        .iter()
        .any(|d| d == "*" || to == *d || to.strip_suffix(d).is_some_and(|r| r.ends_with('.')))
}

async fn history(st: &ApiState) -> anyhow::Result<Client> {
    let mut c = skipper_historian::connect(&st.historian_conn).await?;
    migrate_history(&mut c).await?;
    Ok(c)
}

async fn show(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Operator) {
        return r;
    }
    // Without a configuration database there is no mail server either.
    let server = match load(&st).await {
        Ok(s) => s.server.map(|(s, _)| s).filter(|s| s.enabled),
        Err(_) => None,
    };
    let Some(server) = server else {
        return Json(json!({ "enabled": false })).into_response();
    };
    let domains = domains(&server);
    // Handy, not necessary: without the database the user types the address.
    let recent = async {
        let rows = history(&st)
            .await?
            .query(
                "SELECT recipient FROM mail_out WHERE user_name IS NOT NULL AND state = 'sent'
                  GROUP BY recipient ORDER BY max(id) DESC LIMIT 30",
                &[],
            )
            .await?;
        anyhow::Ok(rows.iter().map(|r| r.get(0)).collect::<Vec<String>>())
    };
    let mut recent = recent.await.unwrap_or_default();
    recent.retain(|a| address(a).is_ok_and(|a| allowed(a.email.domain(), &domains)));
    Json(json!({ "enabled": true, "domains": domains, "recent": recent })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Req {
    to: Vec<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    lang: String,
}

struct Shot {
    ts: DateTime<Utc>,
    by: String,
    title: String,
    image: Vec<u8>,
}

struct Mail {
    subject: String,
    text: String,
    html: String,
    file: String,
}

fn compose(
    t: &Texts,
    server: &Server,
    place: Option<&str>,
    id: i64,
    shot: &Shot,
    user: &str,
    own: &str,
) -> Mail {
    let ts = shot.ts.with_timezone(&server.zone());
    let when = ts.format("%d-%m-%Y %H:%M:%S").to_string();
    let place = place
        .map(|p| format!("[{}] ", short(p)))
        .unwrap_or_default();
    let what = t.get(
        "shot.mail.made",
        &[
            ("title", &short(&shot.title)),
            ("time", &when),
            ("user", &shot.by),
        ],
    );
    let foot = t.get("shot.mail.foot", &[("user", user)]);
    let (mut text, mut html) = (String::new(), String::new());
    if !own.is_empty() {
        text += &format!("{own}\n\n");
        html += &format!("<p style=\"white-space:pre-wrap\">{}</p>", escape(own));
    }
    text += &format!("{what}\n");
    html += &format!("<p>{}</p>", escape(&what));
    if !server.url.is_empty() {
        let link = format!("{}/screenshots?id={id}", server.url.trim_end_matches('/'));
        text += &format!("{link}\n");
        let label = t.get("shot.mail.open", &[]);
        html += &format!(
            "<p><a href=\"{}\">{}</a></p>",
            escape(&link),
            escape(&label)
        );
    }
    text += &format!("\n{foot}");
    html += &format!(
        "<p style=\"color:#777;font-size:12px\">{}</p>",
        escape(&foot)
    );
    Mail {
        subject: format!("{place}{}", short(&format!("Screenshot: {}", shot.title))),
        text,
        html: format!(
            "<html><body style=\"font-family:sans-serif;font-size:14px\">{html}</body></html>"
        ),
        file: format!("screenshot-{}.png", ts.format("%Y%m%d-%H%M%S")),
    }
}

async fn mail(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<Req>,
) -> Response {
    let user = match require(&st, &headers, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let (server, password) = match load(&st).await {
        Ok(Loaded {
            problem: Some(e), ..
        }) => return bad(format!("password: {e}")),
        Ok(s) => match s.server.filter(|(s, _)| s.enabled) {
            Some(x) => x,
            None => return bad("no mail server is set up"),
        },
        Err(e) => return no_database(e),
    };
    let own = req.text.trim();
    if own.chars().count() > MAX_TEXT {
        return bad(format!("text: at most {MAX_TEXT} characters"));
    }
    let domains = domains(&server);
    let mut to: Vec<String> = Vec::new();
    for a in req.to.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        let a = match address(a) {
            Ok(a) => a.email,
            Err(e) => return bad(e),
        };
        if !allowed(a.domain(), &domains) {
            let list = domains.join(", ");
            return bad(format!("{a}: mailing is only allowed to {list}"));
        }
        let a = a.to_string();
        if !to.contains(&a) {
            to.push(a);
        }
    }
    if to.is_empty() || to.len() > MAX_TO {
        return bad(format!("give 1 to {MAX_TO} e-mail addresses"));
    }
    let read = async {
        // Makes the table when nobody made a screenshot yet.
        let c = history(&st).await?;
        let used: i64 = c
            .query_one(
                "SELECT count(*) FROM mail_out WHERE user_name = $1 AND made_at > now() - interval '1 hour'",
                &[&user],
            )
            .await?
            .get(0);
        let shot = c
            .query_opt(
                "SELECT ts, user_name, title, image FROM screenshot WHERE id = $1",
                &[&id],
            )
            .await?;
        anyhow::Ok((c, used, shot))
    };
    let (c, used, shot) = match read.await {
        Ok(x) => x,
        Err(e) => return no_database(e),
    };
    let Some(shot) = shot else {
        return (StatusCode::NOT_FOUND, "no such screenshot").into_response();
    };
    if used + to.len() as i64 > MAX_HOUR {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            format!("at most {MAX_HOUR} mails per hour; try again later"),
        )
            .into_response();
    }
    let shot = Shot {
        ts: shot.get(0),
        by: shot.get(1),
        title: shot.get(2),
        image: shot.get(3),
    };
    let place = st.environments.id().map(|_| st.environments.name());
    let texts = Texts::new(&st.i18n, &req.lang);
    let m = compose(&texts, &server, place.as_deref(), id, &shot, &user, own);
    let sender = match Sender::new(&server, &password) {
        Ok(s) => s,
        Err(e) => return bad(e),
    };
    let file = Attachment {
        name: m.file.clone(),
        kind: "image/png",
        data: shot.image,
    };
    let (mut sent, mut failed) = (Vec::new(), Vec::new());
    let mut away: Option<String> = None;
    for a in to {
        // One mail per address, so that a wrong one does not stop the others. A server that
        // does not answer is not tried again for each of them.
        let r = match &away {
            Some(error) => Err(Failure {
                error: error.clone(),
                answered: false,
            }),
            None => {
                sender
                    .send_with(&a, &m.subject, &m.text, &m.html, Some(&file))
                    .await
            }
        };
        let error = match r {
            Ok(()) => None,
            Err(f) => {
                if !f.answered {
                    away = Some(f.error.clone());
                }
                Some(f.error)
            }
        };
        let state = if error.is_none() { "sent" } else { "failed" };
        let stored = c
            .execute(
                "INSERT INTO mail_out (node, rule, recipient, subject, body, html, made_at, state, tries, error, sent_at, user_name)
                 VALUES ($1, $2, $3, $4, $5, $6, now(), $7, 1, $8, CASE WHEN $7 = 'sent' THEN now() END, $9)",
                &[&st.node, &RULE, &a, &m.subject, &m.text, &m.html, &state, &error, &user],
            )
            .await;
        if let Err(e) = stored {
            warn!(error = %e, "mail of a screenshot not in the list of sent mails");
        }
        match error {
            None => sent.push(a),
            Some(e) => failed.push(json!({ "to": a, "error": e })),
        }
    }
    let mut e = AuditEvent::new(Category::OperatorAction, "screenshot_mail", user)
        .object(format!("screenshot:{id}"))
        .details(json!({ "title": shot.title, "sent": sent, "failed": failed }));
    if sent.is_empty() {
        e = e.failed(failed[0]["error"].as_str().unwrap_or_default());
    }
    st.audit.record(e).await;
    Json(json!({ "sent": sent, "failed": failed })).into_response()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{database, mail_server, put_server};
    use super::super::Security;
    use super::*;
    use crate::test_support::{body, headers};

    #[test]
    fn only_to_known_domains() {
        let mut s = Server {
            from: "Skipper <scada@Example.com>".into(),
            ..Server::default()
        };
        let own = domains(&s);
        assert_eq!(own, ["example.com"]);
        assert!(allowed("example.com", &own) && allowed("PLANT.example.com", &own));
        assert!(!allowed("badexample.com", &own) && !allowed("example.com.evil.org", &own));
        s.share_domains = vec!["*".into()];
        assert!(allowed("example.org", &domains(&s)));
        assert!(check_domain("example.org").is_ok() && check_domain("*").is_ok());
        for d in ["", "a@example.com", ".com", "example", "*.example.com"] {
            assert!(check_domain(d).is_err(), "{d}");
        }
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn mails_the_picture() {
        let Some((admin, st)) = database("mail_share_test").await else {
            return;
        };
        let ask = |user: &str, id, to: &[&str]| {
            let req = Req {
                to: to.iter().map(|s| s.to_string()).collect(),
                text: "Look <here>".into(),
                lang: "en".into(),
            };
            mail(State(st.clone()), headers(user), Path(id), Json(req))
        };
        let (port, mails) = mail_server().await;
        let server = Server {
            enabled: true,
            host: "127.0.0.1".into(),
            port,
            security: Security::None,
            from: "Skipper <scada@example.com>".into(),
            url: "https://scada.example.com/".into(),
            ..Server::default()
        };
        // Nothing set up yet.
        let v = body(show(State(st.clone()), headers("engineer")).await).await;
        assert_eq!(v["enabled"], false);
        body(put_server(&st, &server, None).await).await;

        let c = crate::screenshots::connect(&st).await.expect("connect");
        let id: i64 = c
            .query_one(
                "INSERT INTO screenshot (user_name, title, page, width, height, bytes, image, thumb)
                 VALUES ('viewer', E'Tanks\r\nBcc: x@example.org', '/hmi', 1, 1, 3, '\\xff504e47', 'jpg') RETURNING id",
                &[],
            )
            .await
            .expect("insert")
            .get(0);

        let status = |r: Response| r.status();
        assert_eq!(
            status(ask("viewer", id, &["a@example.com"]).await),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(ask("engineer", id, &["a@example.org"]).await),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(ask("engineer", id, &[" "]).await),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(ask("engineer", 99, &["a@example.com"]).await),
            StatusCode::NOT_FOUND
        );
        assert!(mails.take().is_empty());

        // A wrong address does not stop the other.
        let r = body(ask("engineer", id, &["wrong@example.com", "duty@example.com"]).await).await;
        assert_eq!(r["sent"], json!(["duty@example.com"]));
        assert!(r["failed"][0]["error"].to_string().contains("no such user"));
        let got = mails.take();
        assert_eq!(got.len(), 1);
        assert!(
            got[0].contains("image/png") && got[0].contains("/1BORw=="),
            "{}",
            got[0]
        );
        assert!(got[0].contains("Look &lt;here&gt;"));
        assert!(!got[0].lines().any(|l| l.starts_with("Bcc:")), "{}", got[0]);

        // Offered the next time, and never sent again by the queue.
        let v = body(show(State(st.clone()), headers("engineer")).await).await;
        assert_eq!(v["recent"], json!(["duty@example.com"]));
        let n = c
            .query("SELECT 1 FROM mail_out WHERE state = 'queued'", &[])
            .await
            .expect("queue");
        assert!(n.is_empty());
        let drop = "DROP SCHEMA mail_share_test CASCADE";
        admin.batch_execute(drop).await.expect("drop");
    }
}
