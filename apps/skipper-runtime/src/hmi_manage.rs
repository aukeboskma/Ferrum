//! Renaming and removing displays, symbols and faceplates (see [`crate::hmi`]).
//!
//! | Route                   | Role     | Purpose                                          |
//! |-------------------------|----------|--------------------------------------------------|
//! | `GET /hmi/template.js`  | viewer   | Visuals that belong to a template (`{me}`)       |
//! | `GET /api/hmi/uses`     | engineer | Visuals that open or show a visual               |
//! | `POST /api/hmi/rename`  | engineer | New name, with all versions; audited             |
//! | `POST /api/hmi/remove`  | engineer | Remove, all versions kept in `hmi_removed`; audited |

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::hmi::{check_name, client, db_err, err, DocKind};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use tokio_postgres::{Client, Error, Transaction};

type St = Arc<ApiState>;

/// Migration 2 of the `hmi` tables.
pub const SCHEMA: &str = "
    CREATE TABLE hmi_removed (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        kind       text NOT NULL,
        name       text NOT NULL,
        major      integer NOT NULL,
        minor      integer NOT NULL,
        patch      integer NOT NULL,
        doc        jsonb NOT NULL,
        comment    text,
        saved_by   text NOT NULL,
        saved_at   timestamptz NOT NULL,
        released   boolean NOT NULL,
        removed_by text NOT NULL,
        removed_at timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE hmi_removed IS 'Every version of the displays, symbols and faceplates that were removed';
";

/// A template and the ones it is derived from, nearest first.
pub fn template_chain(model: &skipper_model::deploy::Model, template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut next = Some(template);
    while let Some(name) = next.filter(|n| !out.iter().any(|o| o == n)) {
        out.push(name.to_string());
        next = model
            .templates
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.parent.as_deref());
    }
    out
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/hmi/template.js", get(template_js))
        .route("/api/hmi/uses", get(uses))
        .route("/api/hmi/rename", post(rename))
        .route("/api/hmi/remove", post(remove))
}

async fn template_js(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/hmi-template.js"),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct Doc {
    kind: DocKind,
    name: String,
}

#[derive(Debug, PartialEq, Serialize)]
struct Use {
    kind: String,
    name: String,
}

/// Visuals whose latest version names this one.
async fn find_uses(c: &Client, d: &Doc) -> Result<Vec<Use>, Error> {
    // The fields that name a visual of each kind.
    let path = match d.kind {
        DocKind::Display => "$.** ? (@.target == $name || @.display == $name)",
        DocKind::Symbol => "$.**.symbol ? (@ == $name)",
        DocKind::Faceplate => "$.**.faceplate ? (@ == $name)",
        // Nothing names a layout.
        DocKind::Layout => return Ok(Vec::new()),
    };
    let rows = c
        .query(
            "SELECT kind, name FROM (
                SELECT DISTINCT ON (kind, name) kind, name, doc FROM hmi_doc
                 ORDER BY kind, name, major DESC, minor DESC, patch DESC) l
              WHERE jsonb_path_exists(doc, $1::text::jsonpath, jsonb_build_object('name', $2::text))
                AND NOT (kind = $3 AND name = $2)",
            &[&path, &d.name, &d.kind.as_str()],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Use {
            kind: r.get(0),
            name: r.get(1),
        })
        .collect())
}

async fn uses(State(st): State<St>, headers: HeaderMap, Query(d): Query<Doc>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match find_uses(&c, &d).await {
        Ok(u) => Json(json!({ "uses": u })).into_response(),
        Err(e) => db_err(e),
    }
}

/// Lock the names of a kind, so that nobody saves one while it moves.
async fn lock(tx: &Transaction<'_>, kind: DocKind, names: &[&str]) -> Result<(), Error> {
    let mut names = names.to_vec();
    names.sort_unstable();
    for n in names {
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtext($1))",
            &[&format!("hmi/{}/{n}", kind.as_str())],
        )
        .await?;
    }
    Ok(())
}

/// False if there is no such visual.
async fn do_remove(tx: &Transaction<'_>, d: &Doc, user: &str) -> Result<bool, Error> {
    let kind = d.kind.as_str();
    lock(tx, d.kind, &[&d.name]).await?;
    let n = tx
        .execute(
            "INSERT INTO hmi_removed (kind, name, major, minor, patch, doc, comment, saved_by,
                                      saved_at, released, removed_by)
             SELECT d.kind, d.name, d.major, d.minor, d.patch, d.doc, d.comment, d.saved_by,
                    d.saved_at,
                    r.version IS NOT DISTINCT FROM format('%s.%s.%s', d.major, d.minor, d.patch), $3
               FROM hmi_doc d LEFT JOIN hmi_release r ON r.kind = d.kind AND r.name = d.name
              WHERE d.kind = $1 AND d.name = $2
              ORDER BY d.major, d.minor, d.patch",
            &[&kind, &d.name, &user],
        )
        .await?;
    for table in ["hmi_release", "hmi_doc"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE kind = $1 AND name = $2"),
            &[&kind, &d.name],
        )
        .await?;
    }
    Ok(n > 0)
}

/// None if there is no such visual, false if the new name is taken.
async fn do_rename(tx: &Transaction<'_>, d: &Doc, to: &str) -> Result<Option<bool>, Error> {
    let kind = d.kind.as_str();
    lock(tx, d.kind, &[&d.name, to]).await?;
    let taken = tx
        .query_opt(
            "SELECT 1 FROM hmi_doc WHERE kind = $1 AND name = $2 LIMIT 1",
            &[&kind, &to],
        )
        .await?;
    if taken.is_some() {
        return Ok(Some(false));
    }
    crate::packages::renamed(tx, kind, &d.name, to).await?;
    let mut n = 0;
    for table in ["hmi_release", "hmi_doc"] {
        n = tx
            .execute(
                &format!("UPDATE {table} SET name = $3 WHERE kind = $1 AND name = $2"),
                &[&kind, &d.name, &to],
            )
            .await?;
    }
    Ok((n > 0).then_some(true))
}

async fn remove(State(st): State<St>, headers: HeaderMap, Json(d): Json<Doc>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match crate::packages::holding(&c, d.kind.as_str(), &d.name).await {
        Ok(None) => {}
        Ok(Some(p)) => return crate::packages::held(&d.name, &p),
        Err(e) => return db_err(e),
    }
    let done = async {
        let tx = c.transaction().await?;
        let found = do_remove(&tx, &d, &user).await?;
        tx.commit().await?;
        Ok::<_, Error>(found)
    }
    .await;
    match done {
        Ok(true) => {}
        Ok(false) => return err(StatusCode::NOT_FOUND, "deze visualisatie bestaat niet"),
        Err(e) => return db_err(e),
    }
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "hmi_remove", &user).object(format!(
                "{}/{}",
                d.kind.as_str(),
                d.name
            )),
        )
        .await;
    Json(json!({})).into_response()
}

#[derive(Debug, Deserialize)]
struct RenameReq {
    #[serde(flatten)]
    doc: Doc,
    to: String,
}

async fn rename(State(st): State<St>, headers: HeaderMap, Json(req): Json<RenameReq>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(e) = check_name(&req.to) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    let mut c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let done = async {
        let tx = c.transaction().await?;
        let r = do_rename(&tx, &req.doc, &req.to).await?;
        if r == Some(true) {
            tx.commit().await?;
        }
        Ok::<_, Error>(r)
    }
    .await;
    match done {
        Ok(Some(true)) => {}
        Ok(Some(false)) => return err(StatusCode::CONFLICT, "deze naam is al in gebruik"),
        Ok(None) => return err(StatusCode::NOT_FOUND, "deze visualisatie bestaat niet"),
        Err(e) => return db_err(e),
    }
    let kind = req.doc.kind.as_str();
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "hmi_rename", &user)
                .object(format!("{kind}/{}", req.to))
                .change(Some(json!(req.doc.name)), Some(json!(req.to))),
        )
        .await;
    Json(json!({})).into_response()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn rename_and_remove_keep_the_versions() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("hmi_manage_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        crate::hmi::migrate(&mut c).await.unwrap();
        c.batch_execute(
            r#"INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by) VALUES
                ('display', 'A', 1, 0, 0, '{"elements": []}', 'x'),
                ('display', 'A', 1, 1, 0, '{"elements": [{"action": {"target": "A"}}]}', 'x'),
                ('display', 'B', 1, 0, 0, '{"elements": [{"action": {"target": "A"}}]}', 'x'),
                ('display', 'C', 1, 0, 0, '{"elements": [{"text": "A"}]}', 'x'),
                ('layout', 'L', 1, 0, 0, '{"areas": [{"id": "top", "display": "A"}]}', 'x');
               INSERT INTO hmi_release (kind, name, version, released_by) VALUES
                ('display', 'A', '1.0.0', 'x')"#,
        )
        .await
        .unwrap();
        let doc = |name: &str| Doc {
            kind: DocKind::Display,
            name: name.into(),
        };
        let used = find_uses(&c, &doc("A")).await.unwrap();
        let used: Vec<&str> = used.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(used, ["B", "L"]);

        let tx = c.transaction().await.unwrap();
        assert_eq!(do_rename(&tx, &doc("A"), "B").await.unwrap(), Some(false));
        assert_eq!(do_rename(&tx, &doc("nope"), "D").await.unwrap(), None);
        assert_eq!(do_rename(&tx, &doc("A"), "D").await.unwrap(), Some(true));
        assert!(!do_remove(&tx, &doc("A"), "eng").await.unwrap());
        assert!(do_remove(&tx, &doc("D"), "eng").await.unwrap());
        let kept: Vec<(i32, bool)> = tx
            .query("SELECT minor, released FROM hmi_removed ORDER BY id", &[])
            .await
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        assert_eq!(kept, [(0, true), (1, false)]);
        let left: i64 = tx
            .query_one("SELECT count(*) FROM hmi_release", &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(left, 0);
        tx.commit().await.unwrap();
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
