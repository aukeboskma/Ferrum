//! The development environment (`/ide`): one screen with the templates and visuals on the
//! top left, the objects on the bottom left and the open editors as tabs in the middle.
//!
//! The screen itself uses the engineering API ([`crate::eng`]) and the display API
//! ([`crate::hmi`]). Only the folders that group templates and visuals are kept here.
//!
//! | Route                    | Role     | Purpose                                          |
//! |--------------------------|----------|--------------------------------------------------|
//! | `GET /ide`               | engineer | The screen                                       |
//! | `GET /ide/ide.js`        | engineer | Its script                                       |
//! | `GET /ide/frame.js`      | engineer | Fits the engineering and display editors in a tab |
//! | `GET /ide/visuals.js`    | engineer | The visuals of a template or object, with pictures |
//! | `GET /api/ide/folders`   | engineer | Folders of both trees and what is in them        |
//! | `POST /api/ide/folders`  | engineer | Make, move or remove a folder, or fill it; audited |
//!
//! A folder is a path (`Tanks/Milk`). It says nothing about the object itself: moving a
//! template to another folder does not give it a new version. The tables have their own
//! entry (`ide`) in `skipper_schema`.

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio_postgres::{Client, Transaction};

type St = Arc<ApiState>;

/// Longest path of a folder.
const MAX_PATH: usize = 400;
/// Most items moved in one request.
const MAX_ITEMS: usize = 5000;

const SCHEMA: &str = "
    CREATE TABLE ide_folder (
        tree text NOT NULL CHECK (tree IN ('templates', 'visuals')),
        path text NOT NULL,
        PRIMARY KEY (tree, path)
    );
    CREATE TABLE ide_item (
        tree text NOT NULL,
        item text NOT NULL,
        path text NOT NULL,
        PRIMARY KEY (tree, item),
        FOREIGN KEY (tree, path) REFERENCES ide_folder ON UPDATE CASCADE
    );
    COMMENT ON TABLE ide_folder IS 'Folders for templates and visuals in the development environment';
    COMMENT ON TABLE ide_item IS 'Folder of a template (name) or a visual (kind/name); no row = not in a folder';
";

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_615)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let done = tx
        .query_opt(
            "SELECT 1 FROM skipper_schema WHERE component = 'ide' AND version = 1",
            &[],
        )
        .await?;
    if done.is_none() {
        tx.batch_execute(SCHEMA).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('ide', 1)",
            &[],
        )
        .await?;
    }
    tx.commit().await
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/ide", get(page))
        .route("/ide/deploy.js", get(deploy_js))
        .route("/ide/ide.js", get(ide_js))
        .route("/ide/frame.js", get(frame_js))
        .route("/ide/visuals.js", get(visuals_js))
        .route("/api/ide/folders", get(folders).post(change))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Tree {
    Templates,
    Visuals,
}

impl Tree {
    fn as_str(self) -> &'static str {
        match self {
            Tree::Templates => "templates",
            Tree::Visuals => "visuals",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Change {
    /// Make a folder, and the folders above it.
    Create { path: String },
    /// Rename or move a folder with everything in it.
    Move { path: String, to: String },
    /// Remove a folder; what is in it goes to the folder above.
    Remove { path: String },
    /// Put items in a folder; without a path they are in no folder.
    Put {
        items: Vec<String>,
        #[serde(default)]
        path: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
struct ChangeReq {
    tree: Tree,
    #[serde(flatten)]
    change: Change,
}

/// Why a change is refused; the screen shows `ide.err.<code>`.
#[derive(Debug)]
enum Fail {
    Refused(&'static str),
    Db(tokio_postgres::Error),
}

impl From<tokio_postgres::Error> for Fail {
    fn from(e: tokio_postgres::Error) -> Self {
        Fail::Db(e)
    }
}

fn check_path(path: &str) -> Result<(), Fail> {
    let ok = path.len() <= MAX_PATH
        && path
            .split('/')
            .all(|p| !p.is_empty() && p.trim() == p && !p.chars().any(char::is_control));
    ok.then_some(()).ok_or(Fail::Refused("folder_name"))
}

fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(p, _)| p)
}

/// Make a folder with the folders above it.
async fn make(tx: &Transaction<'_>, tree: &str, path: &str) -> Result<(), Fail> {
    let mut next = Some(path);
    while let Some(p) = next {
        tx.execute(
            "INSERT INTO ide_folder (tree, path) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            &[&tree, &p],
        )
        .await?;
        next = parent(p);
    }
    Ok(())
}

async fn exists(tx: &Transaction<'_>, tree: &str, path: &str) -> Result<bool, Fail> {
    Ok(tx
        .query_opt(
            "SELECT 1 FROM ide_folder WHERE tree = $1 AND path = $2",
            &[&tree, &path],
        )
        .await?
        .is_some())
}

async fn apply(tx: &Transaction<'_>, tree: Tree, change: &Change) -> Result<(), Fail> {
    let tree = tree.as_str();
    // One change at a time, so that paths cannot move under a running change.
    tx.execute("SELECT pg_advisory_xact_lock(7_202_616)", &[])
        .await?;
    match change {
        Change::Create { path } => {
            check_path(path)?;
            if exists(tx, tree, path).await? {
                return Err(Fail::Refused("folder_exists"));
            }
            make(tx, tree, path).await
        }
        Change::Move { path, to } => {
            check_path(to)?;
            if path == to {
                return Ok(());
            }
            if to.starts_with(&format!("{path}/")) {
                return Err(Fail::Refused("folder_in_itself"));
            }
            if !exists(tx, tree, path).await? {
                return Err(Fail::Refused("folder_gone"));
            }
            if exists(tx, tree, to).await? {
                return Err(Fail::Refused("folder_exists"));
            }
            if let Some(p) = parent(to) {
                make(tx, tree, p).await?;
            }
            // The items follow through ON UPDATE CASCADE.
            tx.execute(
                "UPDATE ide_folder SET path = $3 || substr(path, length($2) + 1)
                  WHERE tree = $1 AND (path = $2 OR starts_with(path, $2 || '/'))",
                &[&tree, &path, &to],
            )
            .await?;
            Ok(())
        }
        Change::Remove { path } => {
            if !exists(tx, tree, path).await? {
                return Err(Fail::Refused("folder_gone"));
            }
            const INSIDE: &str = "tree = $1 AND (path = $2 OR starts_with(path, $2 || '/'))";
            match parent(path) {
                Some(p) => {
                    tx.execute(
                        &format!("UPDATE ide_item SET path = $3 WHERE {INSIDE}"),
                        &[&tree, &path, &p],
                    )
                    .await?
                }
                None => {
                    tx.execute(
                        &format!("DELETE FROM ide_item WHERE {INSIDE}"),
                        &[&tree, &path],
                    )
                    .await?
                }
            };
            tx.execute(
                &format!("DELETE FROM ide_folder WHERE {INSIDE}"),
                &[&tree, &path],
            )
            .await?;
            Ok(())
        }
        Change::Put { items, path } => {
            if items.len() > MAX_ITEMS || items.iter().any(|i| i.is_empty() || i.len() > 300) {
                return Err(Fail::Refused("items"));
            }
            match path {
                Some(p) => {
                    if !exists(tx, tree, p).await? {
                        return Err(Fail::Refused("folder_gone"));
                    }
                    tx.execute(
                        "INSERT INTO ide_item (tree, item, path)
                         SELECT DISTINCT $1, i, $3 FROM unnest($2::text[]) i
                         ON CONFLICT (tree, item) DO UPDATE SET path = EXCLUDED.path",
                        &[&tree, items, p],
                    )
                    .await?
                }
                None => {
                    tx.execute(
                        "DELETE FROM ide_item WHERE tree = $1 AND item = ANY($2)",
                        &[&tree, items],
                    )
                    .await?
                }
            };
            Ok(())
        }
    }
}

#[derive(Debug, Default, PartialEq, Serialize)]
struct Folders {
    folders: Vec<String>,
    /// Item to folder.
    items: BTreeMap<String, String>,
}

async fn read(c: &Client, tree: Tree) -> Result<Folders, tokio_postgres::Error> {
    let folders = c
        .query(
            "SELECT path FROM ide_folder WHERE tree = $1 ORDER BY path",
            &[&tree.as_str()],
        )
        .await?;
    let items = c
        .query(
            "SELECT item, path FROM ide_item WHERE tree = $1",
            &[&tree.as_str()],
        )
        .await?;
    Ok(Folders {
        folders: folders.iter().map(|r| r.get(0)).collect(),
        items: items.iter().map(|r| (r.get(0), r.get(1))).collect(),
    })
}

async fn client(st: &ApiState) -> Result<Client, Response> {
    let Some(conn) = &st.config_conn else {
        return Err(err(StatusCode::NOT_FOUND, "no_config_db"));
    };
    let mut c = skipper_historian::connect(conn).await.map_err(|e| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "errors": [e.to_string()] })),
        )
            .into_response()
    })?;
    migrate(&mut c).await.map_err(db_err)?;
    Ok(c)
}

fn err(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "code": code, "errors": [code] }))).into_response()
}

fn db_err(e: tokio_postgres::Error) -> Response {
    let text = e
        .as_db_error()
        .map_or_else(|| e.to_string(), |d| d.message().to_string());
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "errors": [text] })),
    )
        .into_response()
}

async fn all(c: &Client) -> Response {
    match (read(c, Tree::Templates).await, read(c, Tree::Visuals).await) {
        (Ok(t), Ok(v)) => Json(json!({ "templates": t, "visuals": v })).into_response(),
        (Err(e), _) | (_, Err(e)) => db_err(e),
    }
}

async fn folders(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    match client(&st).await {
        Ok(c) => all(&c).await,
        Err(r) => r,
    }
}

async fn change(State(st): State<St>, headers: HeaderMap, Json(req): Json<ChangeReq>) -> Response {
    let user = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let done = async {
        let tx = c.transaction().await?;
        apply(&tx, req.tree, &req.change).await?;
        tx.commit().await?;
        Ok::<_, Fail>(())
    }
    .await;
    match done {
        Err(Fail::Refused(code)) => return err(StatusCode::CONFLICT, code),
        Err(Fail::Db(e)) => return db_err(e),
        Ok(()) => {}
    }
    let details = serde_json::to_value(&req.change).unwrap_or(Value::Null);
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "ide_folder", &user)
                .object(format!("folders/{}", req.tree.as_str()))
                .details(details),
        )
        .await;
    all(&c).await
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/ide.html")).into_response()
}

fn script(st: &ApiState, headers: &HeaderMap, body: &'static str) -> Response {
    if let Err(r) = require(st, headers, Role::Engineer) {
        return r;
    }
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn ide_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/ide.js"))
}

async fn deploy_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/ide-deploy.js"))
}

async fn frame_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/ide-frame.js"))
}

async fn visuals_js(State(st): State<St>, headers: HeaderMap) -> Response {
    script(&st, &headers, include_str!("../web/ide-visuals.js"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert!(check_path("Tanks/Melk & room").is_ok());
        for bad in ["", "/a", "a/", "a//b", " a", "a/ b", "a\nb"] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn folders_keep_their_items() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("ide_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        migrate(&mut c).await.unwrap();
        migrate(&mut c).await.unwrap();

        async fn run(c: &mut Client, change: Change) -> Result<(), &'static str> {
            let tx = c.transaction().await.unwrap();
            match apply(&tx, Tree::Visuals, &change).await {
                Ok(()) => {
                    tx.commit().await.unwrap();
                    Ok(())
                }
                Err(Fail::Refused(code)) => Err(code),
                Err(Fail::Db(e)) => panic!("{e:?}"),
            }
        }
        let s = |t: &str| t.to_string();
        let put = |items: &[&str], path: Option<&str>| Change::Put {
            items: items.iter().map(|i| s(i)).collect(),
            path: path.map(s),
        };
        let mv = |path: &str, to: &str| Change::Move {
            path: s(path),
            to: s(to),
        };

        run(&mut c, Change::Create { path: s("A/B%") })
            .await
            .unwrap();
        run(&mut c, Change::Create { path: s("A/B%x") })
            .await
            .unwrap();
        run(&mut c, put(&["display/x", "symbol/y"], Some("A/B%")))
            .await
            .unwrap();
        assert_eq!(
            run(&mut c, put(&["display/x"], Some("nope"))).await,
            Err("folder_gone")
        );
        assert_eq!(
            run(&mut c, mv("A", "A/B%/C")).await,
            Err("folder_in_itself")
        );
        assert_eq!(run(&mut c, mv("A/B%", "A/B%x")).await, Err("folder_exists"));
        run(&mut c, mv("A/B%", "Menu/Hoofd")).await.unwrap();
        let f = read(&c, Tree::Visuals).await.unwrap();
        assert_eq!(f.folders, ["A", "A/B%x", "Menu", "Menu/Hoofd"]);
        assert_eq!(f.items["display/x"], "Menu/Hoofd");

        // Removing a folder keeps what is in it, one level up.
        run(
            &mut c,
            Change::Remove {
                path: s("Menu/Hoofd"),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            read(&c, Tree::Visuals).await.unwrap().items["symbol/y"],
            "Menu"
        );
        run(&mut c, put(&["symbol/y"], None)).await.unwrap();
        run(&mut c, Change::Remove { path: s("Menu") })
            .await
            .unwrap();
        let f = read(&c, Tree::Visuals).await.unwrap();
        assert!(f.items.is_empty());
        assert_eq!(read(&c, Tree::Templates).await.unwrap(), Folders::default());
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
