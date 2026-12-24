//! Packages in the configuration database (tables: `schema.sql`).

use super::changes::{between, needs, Changes, Needs};
use super::{Action, Fail, ItemReq, SaveReq};
use crate::notices::{self, NewNotice, NoticeItem};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;
use tokio_postgres::{Client, GenericClient, Transaction};

const LOCK: i64 = 7_202_661;

/// Packages whose visuals can still change for operators; they can be tested.
const ACTIVE: &[&str] = &["open", "in_review", "approved"];

/// One change at a time: packages depend on each other through their visuals.
async fn begin(c: &mut Client) -> Result<Transaction<'_>, Fail> {
    let tx = c.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&LOCK])
        .await?;
    Ok(tx)
}

pub async fn four_eyes(c: &Client) -> Result<bool, Fail> {
    let r = c
        .query_opt("SELECT four_eyes FROM hmi_package_setting", &[])
        .await?;
    Ok(r.is_none_or(|r| r.get(0)))
}

/// Returns the old setting.
pub async fn set_four_eyes(c: &Client, user: &str, on: bool) -> Result<bool, Fail> {
    let old = four_eyes(c).await?;
    c.execute(
        "INSERT INTO hmi_package_setting (four_eyes, changed_by) VALUES ($1, $2)
         ON CONFLICT (one) DO UPDATE SET four_eyes = $1, changed_by = $2, changed_at = now()",
        &[&on, &user],
    )
    .await?;
    Ok(old)
}

/// Title of the package that a visual is in now.
pub async fn holding(
    c: &impl GenericClient,
    kind: &str,
    name: &str,
) -> Result<Option<String>, tokio_postgres::Error> {
    Ok(c.query_opt(
        "SELECT p.title FROM hmi_package_item i JOIN hmi_package p ON p.id = i.package_id
          WHERE i.active AND i.kind = $1 AND i.name = $2",
        &[&kind, &name],
    )
    .await?
    .map(|r| r.get(0)))
}

/// A visual got another name: packages follow it.
pub async fn renamed(
    tx: &Transaction<'_>,
    kind: &str,
    from: &str,
    to: &str,
) -> Result<(), tokio_postgres::Error> {
    // An old package can hold a removed visual that had the new name.
    tx.execute(
        "DELETE FROM hmi_package_item i WHERE i.kind = $1 AND i.name = $3 AND EXISTS
           (SELECT 1 FROM hmi_package_item o WHERE o.package_id = i.package_id AND o.kind = $1 AND o.name = $2)",
        &[&kind, &from, &to],
    )
    .await?;
    tx.execute(
        "UPDATE hmi_package_item SET name = $3 WHERE kind = $1 AND name = $2",
        &[&kind, &from, &to],
    )
    .await?;
    Ok(())
}

#[derive(Serialize)]
pub struct Head {
    pub id: i64,
    pub title: String,
    pub message: String,
    pub important: bool,
    pub status: String,
    pub rev: i32,
    pub authors: Vec<String>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub changed_at: DateTime<Utc>,
    pub submitted_by: Option<String>,
    pub approved_by: Option<String>,
    pub published_by: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    /// Number of visuals.
    pub count: i64,
}

const HEAD: &str =
    "SELECT p.id, p.title, p.message, p.important, p.status, p.rev, p.authors, p.created_by,
        p.created_at, p.changed_at, p.submitted_by, p.approved_by, p.published_by, p.published_at,
        (SELECT count(*) FROM hmi_package_item i WHERE i.package_id = p.id) FROM hmi_package p";

fn head_of(r: &tokio_postgres::Row) -> Head {
    Head {
        id: r.get(0),
        title: r.get(1),
        message: r.get(2),
        important: r.get(3),
        status: r.get(4),
        rev: r.get(5),
        authors: r.get(6),
        created_by: r.get(7),
        created_at: r.get(8),
        changed_at: r.get(9),
        submitted_by: r.get(10),
        approved_by: r.get(11),
        published_by: r.get(12),
        published_at: r.get(13),
        count: r.get(14),
    }
}

/// Those that are not finished first, then the newest.
pub async fn list(c: &Client) -> Result<Vec<Head>, Fail> {
    let sql = format!(
        "{HEAD} ORDER BY p.status IN ('published', 'rolled_back', 'discarded'), p.changed_at DESC LIMIT 500"
    );
    Ok(c.query(&sql, &[]).await?.iter().map(head_of).collect())
}

pub async fn head(c: &impl GenericClient, id: i64) -> Result<Head, Fail> {
    c.query_opt(&format!("{HEAD} WHERE p.id = $1"), &[&id])
        .await?
        .map(|r| head_of(&r))
        .ok_or_else(Fail::unknown)
}

/// Whether the package can be tested.
pub fn active(p: &Head) -> bool {
    ACTIVE.contains(&p.status.as_str())
}

#[derive(Serialize)]
pub struct Item {
    pub kind: String,
    pub name: String,
    pub title: String,
    pub note: String,
    /// What operators have, or had before the package.
    pub from: Option<String>,
    /// The version in the package.
    pub to: Option<String>,
    /// A newer version that is not in the package, because this one is fixed.
    pub newer: Option<String>,
    pub changes: Changes,
    #[serde(skip)]
    pub needs: Needs,
}

pub async fn items(c: &impl GenericClient, p: &Head) -> Result<Vec<Item>, Fail> {
    let done = matches!(p.status.as_str(), "published" | "rolled_back");
    let rows = c
        .query(
            "SELECT i.kind, i.name, i.note, v.version, CASE WHEN $2 THEN i.previous ELSE r.version END,
                    n.doc, o.doc, l.version
               FROM hmi_package_item i
               JOIN hmi_released($1) v ON v.kind = i.kind AND v.name = i.name
               LEFT JOIN hmi_release r ON r.kind = i.kind AND r.name = i.name
               LEFT JOIN hmi_doc n ON n.kind = i.kind AND n.name = i.name
                AND format('%s.%s.%s', n.major, n.minor, n.patch) = v.version
               LEFT JOIN hmi_doc o ON o.kind = i.kind AND o.name = i.name
                AND format('%s.%s.%s', o.major, o.minor, o.patch) = CASE WHEN $2 THEN i.previous ELSE r.version END
               LEFT JOIN LATERAL (SELECT format('%s.%s.%s', d.major, d.minor, d.patch) AS version FROM hmi_doc d
                     WHERE d.kind = i.kind AND d.name = i.name
                     ORDER BY d.major DESC, d.minor DESC, d.patch DESC LIMIT 1) l ON true
              WHERE i.package_id = $1 ORDER BY i.kind, i.name",
            &[&p.id, &done],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (name, to): (String, Option<String>) = (r.get(1), r.get(3));
            let new: Value = r.get::<_, Option<Value>>(5).unwrap_or_default();
            let old: Option<Value> = r.get(6);
            let latest: Option<String> = r.get(7);
            Item {
                kind: r.get(0),
                title: new
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|t| !t.contains('{') && !t.trim().is_empty())
                    .unwrap_or(&name)
                    .to_string(),
                note: r.get(2),
                from: r.get(4),
                newer: latest.filter(|l| !done && Some(l) != to.as_ref()),
                changes: between(old.as_ref(), &new),
                needs: needs(&new),
                name,
                to,
            }
        })
        .collect())
}

/// Visuals that operators do not have at all: a package that needs one is not complete.
pub async fn unreleased(c: &Client) -> Result<BTreeSet<(String, String)>, Fail> {
    Ok(c.query(
        "SELECT kind, name FROM hmi_doc EXCEPT SELECT kind, name FROM hmi_release",
        &[],
    )
    .await?
    .iter()
    .map(|r| (r.get(0), r.get(1)))
    .collect())
}

#[derive(Serialize)]
pub struct Event {
    at: DateTime<Utc>,
    user: String,
    action: String,
    comment: String,
}

pub async fn events(c: &Client, id: i64) -> Result<Vec<Event>, Fail> {
    Ok(c.query(
        "SELECT at, user_name, action, comment FROM hmi_package_event WHERE package_id = $1 ORDER BY id DESC",
        &[&id],
    )
    .await?
    .iter()
    .map(|r| Event {
        at: r.get(0),
        user: r.get(1),
        action: r.get(2),
        comment: r.get(3),
    })
    .collect())
}

async fn event(
    tx: &Transaction<'_>,
    id: i64,
    user: &str,
    action: &str,
    comment: &str,
) -> Result<(), Fail> {
    tx.execute(
        "INSERT INTO hmi_package_event (package_id, user_name, action, comment) VALUES ($1, $2, $3, $4)",
        &[&id, &user, &action, &comment],
    )
    .await?;
    Ok(())
}

pub async fn create(c: &mut Client, user: &str, title: &str) -> Result<i64, Fail> {
    let tx = begin(c).await?;
    let id = tx
        .query_one(
            "INSERT INTO hmi_package (title, authors, created_by) VALUES ($1, ARRAY[$2::text], $2) RETURNING id",
            &[&title, &user],
        )
        .await?
        .get(0);
    event(&tx, id, user, "created", "").await?;
    tx.commit().await?;
    Ok(id)
}

/// Lock the row, and refuse when somebody else changed it since `rev`.
async fn locked(tx: &Transaction<'_>, id: i64, rev: Option<i32>) -> Result<Head, Fail> {
    let p = head(tx, id).await?;
    if rev.is_some_and(|r| r != p.rev) {
        return Err(Fail::conflict(
            "changed",
            "",
            "somebody else changed this package; look at it again",
        ));
    }
    Ok(p)
}

fn must_be_open(p: &Head) -> Result<(), Fail> {
    if p.status == "open" {
        return Ok(());
    }
    Err(Fail::conflict(
        "not_open",
        "",
        "only an open package can be changed",
    ))
}

/// Put a visual in the package; the note of one that is in it already stays.
async fn put(tx: &Transaction<'_>, id: i64, i: &ItemReq) -> Result<(), Fail> {
    let kind = i.kind.as_str();
    if tx
        .query_opt(
            "SELECT 1 FROM hmi_doc WHERE kind = $1 AND name = $2 LIMIT 1",
            &[&kind, &i.name],
        )
        .await?
        .is_none()
    {
        return Err(Fail::bad(
            "gone",
            &i.name,
            format!("'{}' does not exist", i.name),
        ));
    }
    let other = tx
        .query_opt(
            "SELECT p.title FROM hmi_package_item i JOIN hmi_package p ON p.id = i.package_id
              WHERE i.active AND i.kind = $1 AND i.name = $2 AND p.id <> $3",
            &[&kind, &i.name, &id],
        )
        .await?;
    if let Some(r) = other {
        return Err(taken(&i.name, r.get(0)));
    }
    tx.execute(
        "INSERT INTO hmi_package_item (package_id, kind, name, note) VALUES ($1, $2, $3, coalesce($4, ''))
         ON CONFLICT (package_id, kind, name) DO UPDATE SET note = coalesce($4, hmi_package_item.note)",
        &[&id, &kind, &i.name, &i.note],
    )
    .await?;
    Ok(())
}

fn taken(name: &str, package: &str) -> Fail {
    let what = format!("{name} ({package})");
    let msg = format!("'{name}' is in package '{package}'");
    Fail::conflict("taken", &what, msg)
}

async fn touched(tx: &Transaction<'_>, id: i64, user: &str) -> Result<(), Fail> {
    tx.execute(
        "UPDATE hmi_package SET rev = rev + 1, changed_at = now(),
                authors = CASE WHEN $2 = ANY(authors) THEN authors ELSE authors || $2::text END
          WHERE id = $1",
        &[&id, &user],
    )
    .await?;
    Ok(())
}

pub async fn add(c: &mut Client, id: i64, user: &str, item: &ItemReq) -> Result<(), Fail> {
    let tx = begin(c).await?;
    must_be_open(&locked(&tx, id, None).await?)?;
    put(&tx, id, item).await?;
    touched(&tx, id, user).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn save(c: &mut Client, id: i64, user: &str, req: &SaveReq) -> Result<(), Fail> {
    let tx = begin(c).await?;
    must_be_open(&locked(&tx, id, Some(req.rev)).await?)?;
    tx.execute(
        "UPDATE hmi_package SET title = $2, message = $3, important = $4 WHERE id = $1",
        &[&id, &req.title, &req.message, &req.important],
    )
    .await?;
    let keep: Vec<String> = req
        .items
        .iter()
        .map(|i| format!("{}/{}", i.kind.as_str(), i.name))
        .collect();
    tx.execute(
        "DELETE FROM hmi_package_item WHERE package_id = $1 AND NOT (kind || '/' || name = ANY($2))",
        &[&id, &keep],
    )
    .await?;
    for i in &req.items {
        put(&tx, id, i).await?;
    }
    touched(&tx, id, user).await?;
    tx.commit().await?;
    Ok(())
}

/// What an action did, for the audit trail.
pub struct Done {
    pub title: String,
    /// Visuals of which operators see another version: kind/name, old, new.
    pub released: Vec<(String, Option<String>, Option<String>)>,
}

/// Do `action`. `other`: whoever worked on the package may not approve it.
pub async fn act(
    c: &mut Client,
    id: i64,
    user: &str,
    action: Action,
    rev: i32,
    comment: &str,
    other: bool,
) -> Result<Done, Fail> {
    let tx = begin(c).await?;
    // A remark or test result does not depend on what else happened.
    let p = locked(&tx, id, (!action.remark()).then_some(rev)).await?;
    if !action.from().contains(&p.status.as_str()) {
        return Err(Fail::conflict(
            "status",
            "",
            format!("not possible: the package is {}", p.status),
        ));
    }
    let mut released = Vec::new();
    match action {
        Action::Comment | Action::TestedOk | Action::TestedBad => {}
        Action::Submit => submit(&tx, &p, user).await?,
        Action::Recall | Action::Reject | Action::Reopen => reopen(&tx, &p).await?,
        Action::Approve => {
            if other && p.authors.iter().any(|a| a.eq_ignore_ascii_case(user)) {
                return Err(Fail::new(
                    axum::http::StatusCode::FORBIDDEN,
                    "own_work",
                    "",
                    "somebody who did not work on this package has to approve it",
                ));
            }
            tx.execute(
                "UPDATE hmi_package SET approved_by = $2 WHERE id = $1",
                &[&id, &user],
            )
            .await?;
        }
        Action::Publish => released = publish(&tx, &p, user).await?,
        Action::Rollback => released = rollback(&tx, &p, user, comment).await?,
        Action::Discard => {
            tx.execute(
                "UPDATE hmi_package_item SET active = false WHERE package_id = $1",
                &[&id],
            )
            .await?;
        }
    }
    if let Some(status) = action.to() {
        tx.execute(
            "UPDATE hmi_package SET status = $2, rev = rev + 1, changed_at = now() WHERE id = $1",
            &[&id, &status],
        )
        .await?;
    }
    event(&tx, id, user, action.name(), comment).await?;
    tx.commit().await?;
    Ok(Done {
        title: p.title,
        released,
    })
}

/// Fix the versions, and note everybody who made them.
async fn submit(tx: &Transaction<'_>, p: &Head, user: &str) -> Result<(), Fail> {
    let items = items(tx, p).await?;
    if items.is_empty() {
        return Err(Fail::bad(
            "empty",
            "",
            "there are no visuals in the package",
        ));
    }
    if p.message.trim().is_empty() {
        return Err(Fail::bad(
            "no_message",
            "",
            "write what changes for the operators first",
        ));
    }
    if let Some(i) = items.iter().find(|i| i.from == i.to || i.to.is_none()) {
        return Err(Fail::bad(
            "unchanged",
            &i.name,
            format!("operators already have this version of '{}'", i.name),
        ));
    }
    for i in &items {
        tx.execute(
            "UPDATE hmi_package_item SET version = $4 WHERE package_id = $1 AND kind = $2 AND name = $3",
            &[&p.id, &i.kind, &i.name, &i.to],
        )
        .await?;
    }
    tx.execute(
        "UPDATE hmi_package SET submitted_by = $2, approved_by = NULL,
                authors = ARRAY(SELECT unnest(authors) UNION SELECT $2 UNION
                    SELECT d.saved_by FROM hmi_package_item i
                      JOIN hmi_doc d ON d.kind = i.kind AND d.name = i.name
                      LEFT JOIN hmi_release r ON r.kind = i.kind AND r.name = i.name
                     WHERE i.package_id = $1
                       AND ARRAY[d.major, d.minor, d.patch] <= string_to_array(i.version, '.')::int[]
                       AND (r.version IS NULL OR
                            ARRAY[d.major, d.minor, d.patch] > string_to_array(r.version, '.')::int[])
                     ORDER BY 1)
          WHERE id = $1",
        &[&p.id, &user],
    )
    .await?;
    Ok(())
}

/// Back to open: the newest versions count again.
async fn reopen(tx: &Transaction<'_>, p: &Head) -> Result<(), Fail> {
    let other = tx
        .query_opt(
            "SELECT i.name, q.title FROM hmi_package_item i
               JOIN hmi_package_item o ON o.kind = i.kind AND o.name = i.name AND o.active AND o.package_id <> $1
               JOIN hmi_package q ON q.id = o.package_id
              WHERE i.package_id = $1 LIMIT 1",
            &[&p.id],
        )
        .await?;
    if let Some(r) = other {
        return Err(taken(r.get(0), r.get(1)));
    }
    // A visual can be removed after its package was finished.
    tx.execute(
        "DELETE FROM hmi_package_item i WHERE package_id = $1 AND NOT EXISTS
           (SELECT 1 FROM hmi_doc d WHERE d.kind = i.kind AND d.name = i.name)",
        &[&p.id],
    )
    .await?;
    tx.execute(
        "UPDATE hmi_package_item SET active = true, version = NULL, previous = NULL WHERE package_id = $1",
        &[&p.id],
    )
    .await?;
    tx.execute(
        "UPDATE hmi_package SET submitted_by = NULL, approved_by = NULL, published_by = NULL, published_at = NULL
          WHERE id = $1",
        &[&p.id],
    )
    .await?;
    Ok(())
}

type Released = Vec<(String, Option<String>, Option<String>)>;

fn notice_items(items: &[Item], back: bool) -> Vec<NoticeItem> {
    items
        .iter()
        .map(|i| {
            let c = &i.changes;
            let objects: BTreeSet<&String> = [&c.added, &c.changed, &c.removed]
                .into_iter()
                .flatten()
                .filter(|n| i.needs.objects.contains(*n))
                .collect();
            let (from, to) = if back {
                (&i.to, &i.from)
            } else {
                (&i.from, &i.to)
            };
            NoticeItem {
                kind: i.kind.clone(),
                name: i.name.clone(),
                title: i.title.clone(),
                from: from.clone(),
                to: to.clone(),
                note: if back { String::new() } else { i.note.clone() },
                objects: objects.into_iter().cloned().collect(),
            }
        })
        .collect()
}

/// Everything for the operators in one transaction: all visuals, and the message.
async fn publish(tx: &Transaction<'_>, p: &Head, user: &str) -> Result<Released, Fail> {
    let items = items(tx, p).await?;
    for i in &items {
        if i.to.is_none() {
            return Err(Fail::conflict(
                "gone",
                &i.name,
                format!("'{}' does not exist any more", i.name),
            ));
        }
        tx.execute(
            "UPDATE hmi_package_item SET previous = $4, active = false
              WHERE package_id = $1 AND kind = $2 AND name = $3",
            &[&p.id, &i.kind, &i.name, &i.from],
        )
        .await?;
    }
    tx.execute(
        "INSERT INTO hmi_release (kind, name, version, released_by)
         SELECT kind, name, version, $2 FROM hmi_package_item WHERE package_id = $1
         ON CONFLICT (kind, name) DO UPDATE
         SET version = EXCLUDED.version, released_by = EXCLUDED.released_by, released_at = now()",
        &[&p.id, &user],
    )
    .await?;
    tx.execute(
        "UPDATE hmi_package SET published_by = $2, published_at = now() WHERE id = $1",
        &[&p.id, &user],
    )
    .await?;
    let notice = NewNotice {
        kind: "update",
        title: p.title.clone(),
        body: p.message.clone(),
        important: p.important,
        items: notice_items(&items, false),
        package: Some(p.id),
    };
    notices::insert(tx, user, &notice).await?;
    Ok(items
        .into_iter()
        .map(|i| (format!("{}/{}", i.kind, i.name), i.from, i.to))
        .collect())
}

/// Give operators back what they had. Only while nobody released something newer.
async fn rollback(
    tx: &Transaction<'_>,
    p: &Head,
    user: &str,
    reason: &str,
) -> Result<Released, Fail> {
    let changed = tx
        .query_opt(
            "SELECT i.name FROM hmi_package_item i
               LEFT JOIN hmi_release r ON r.kind = i.kind AND r.name = i.name
              WHERE i.package_id = $1 AND (r.version IS DISTINCT FROM i.version
                 OR (i.previous IS NOT NULL AND NOT EXISTS (SELECT 1 FROM hmi_doc d
                      WHERE d.kind = i.kind AND d.name = i.name
                        AND format('%s.%s.%s', d.major, d.minor, d.patch) = i.previous)))
              LIMIT 1",
            &[&p.id],
        )
        .await?;
    if let Some(r) = changed {
        let name: String = r.get(0);
        return Err(Fail::conflict(
            "moved_on",
            &name,
            format!("'{name}' was released again or removed after this package"),
        ));
    }
    let items = items(tx, p).await?;
    tx.execute(
        "UPDATE hmi_release r SET version = i.previous, released_by = $2, released_at = now()
           FROM hmi_package_item i
          WHERE i.package_id = $1 AND i.previous IS NOT NULL AND r.kind = i.kind AND r.name = i.name",
        &[&p.id, &user],
    )
    .await?;
    // New in this package: operators did not have it.
    tx.execute(
        "DELETE FROM hmi_release r USING hmi_package_item i
          WHERE i.package_id = $1 AND i.previous IS NULL AND r.kind = i.kind AND r.name = i.name",
        &[&p.id],
    )
    .await?;
    let notice = NewNotice {
        kind: "rollback",
        title: p.title.clone(),
        body: reason.to_string(),
        important: p.important,
        items: notice_items(&items, true),
        package: Some(p.id),
    };
    notices::insert(tx, user, &notice).await?;
    Ok(items
        .into_iter()
        .map(|i| (format!("{}/{}", i.kind, i.name), i.to, i.from))
        .collect())
}
