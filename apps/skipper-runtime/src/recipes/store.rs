//! Recipes in the configuration database.

use super::definition::{Definition, Parameter};
use super::{Action, Fail, FileRecipe, NewRecipe, StatusReq};
use chrono::{DateTime, Utc};
use semver::Version;
use serde::Serialize;
use serde_json::Value as Json;
use tokio_postgres::{Client, GenericClient, Row, Transaction};

const LOCK: i64 = 7_202_650;
const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
CREATE TABLE recipe (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       text NOT NULL,
    unit       text NOT NULL,
    slot       integer,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX recipe_name ON recipe (lower(unit), lower(name));
COMMENT ON TABLE recipe IS 'Master recipes (ISA-88), each for one unit';
COMMENT ON COLUMN recipe.slot IS 'Number of the recipe in the PLC';
CREATE TABLE recipe_version (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recipe_id    bigint NOT NULL REFERENCES recipe ON DELETE CASCADE,
    version      text NOT NULL,
    status       text NOT NULL CHECK (status IN ('draft', 'in_review', 'approved', 'superseded', 'withdrawn')),
    definition   jsonb NOT NULL,
    rev          integer NOT NULL DEFAULT 1,
    authors      text[] NOT NULL,
    changed_by   text NOT NULL,
    changed_at   timestamptz NOT NULL DEFAULT now(),
    submitted_by text,
    submitted_at timestamptz,
    approved_by  text,
    approved_at  timestamptz,
    UNIQUE (recipe_id, version)
);
COMMENT ON COLUMN recipe_version.authors IS 'Everybody who worked on it; they may not be the one who approves';
CREATE UNIQUE INDEX recipe_one_open ON recipe_version (recipe_id) WHERE status IN ('draft', 'in_review');
CREATE UNIQUE INDEX recipe_one_approved ON recipe_version (recipe_id) WHERE status = 'approved';
CREATE FUNCTION recipe_version_fixed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF OLD.approved_at IS NOT NULL THEN
            RAISE EXCEPTION 'an approved recipe version cannot be deleted';
        END IF;
        RETURN OLD;
    END IF;
    IF OLD.approved_at IS NOT NULL AND
       (NEW.definition, NEW.version, NEW.recipe_id, NEW.authors, NEW.approved_by, NEW.approved_at) IS DISTINCT FROM
       (OLD.definition, OLD.version, OLD.recipe_id, OLD.authors, OLD.approved_by, OLD.approved_at) THEN
        RAISE EXCEPTION 'an approved recipe version cannot be changed';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER recipe_version_fixed BEFORE UPDATE OR DELETE ON recipe_version
    FOR EACH ROW EXECUTE FUNCTION recipe_version_fixed();
CREATE TABLE recipe_event (
    id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recipe_id bigint NOT NULL REFERENCES recipe ON DELETE CASCADE,
    at        timestamptz NOT NULL DEFAULT now(),
    user_name text NOT NULL,
    action    text NOT NULL,
    version   text NOT NULL,
    comment   text NOT NULL DEFAULT ''
);
CREATE INDEX recipe_event_recipe ON recipe_event (recipe_id, id);
COMMENT ON TABLE recipe_event IS 'What happened to a recipe, for the screen; the audit trail has it too';
CREATE TABLE recipe_setting (
    one        boolean PRIMARY KEY DEFAULT true CHECK (one),
    four_eyes  boolean NOT NULL,
    changed_by text NOT NULL,
    changed_at timestamptz NOT NULL DEFAULT now()
);
"#,
)];

pub async fn migrate(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(c, "recipe", LOCK, MIGRATIONS).await
}

pub async fn four_eyes(c: &Client) -> Result<bool, Fail> {
    let r = c
        .query_opt("SELECT four_eyes FROM recipe_setting", &[])
        .await?;
    Ok(r.is_none_or(|r| r.get(0)))
}

/// Returns the old setting.
pub async fn set_four_eyes(c: &Client, user: &str, on: bool) -> Result<bool, Fail> {
    let old = four_eyes(c).await?;
    c.execute(
        "INSERT INTO recipe_setting (four_eyes, changed_by) VALUES ($1, $2)
         ON CONFLICT (one) DO UPDATE SET four_eyes = $1, changed_by = $2, changed_at = now()",
        &[&on, &user],
    )
    .await?;
    Ok(old)
}

/// A line of the list.
#[derive(Serialize)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub unit: String,
    pub slot: Option<i32>,
    pub product: String,
    /// The approved version, when there is one.
    pub approved: Option<String>,
    /// Status and number of the newest version.
    pub status: String,
    pub version: String,
    pub changed_at: DateTime<Utc>,
    /// Approved version against the PLC.
    pub plc: Option<Json>,
    #[serde(skip)]
    pub approved_definition: Option<Definition>,
}

pub async fn list(c: &Client) -> Result<Vec<Item>, Fail> {
    let rows = c
        .query(
            "SELECT r.id, r.name, r.unit, r.slot, l.status, l.version, l.changed_at,
                    coalesce(a.definition, l.definition)->>'product', a.version, a.definition
             FROM recipe r
             JOIN LATERAL (SELECT * FROM recipe_version v WHERE v.recipe_id = r.id ORDER BY id DESC LIMIT 1) l ON true
             LEFT JOIN recipe_version a ON a.recipe_id = r.id AND a.status = 'approved'
             ORDER BY r.unit, r.slot NULLS LAST, r.name",
            &[],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(Item {
                id: r.get(0),
                name: r.get(1),
                unit: r.get(2),
                slot: r.get(3),
                status: r.get(4),
                version: r.get(5),
                changed_at: r.get(6),
                product: r.get::<_, Option<String>>(7).unwrap_or_default(),
                approved: r.get(8),
                plc: None,
                approved_definition: r
                    .get::<_, Option<Json>>(9)
                    .map(serde_json::from_value)
                    .transpose()?,
            })
        })
        .collect()
}

#[derive(Serialize)]
pub struct VersionRow {
    pub id: i64,
    pub version: String,
    pub status: String,
    pub definition: Definition,
    pub rev: i32,
    pub authors: Vec<String>,
    pub changed_by: String,
    pub changed_at: DateTime<Utc>,
    pub submitted_by: Option<String>,
    pub submitted_at: Option<DateTime<Utc>>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    pub problems: Vec<String>,
}

const COLS: &str = "id, version, status, definition, rev, authors, changed_by, changed_at,
                    submitted_by, submitted_at, approved_by, approved_at";

fn version_row(r: &Row) -> Result<VersionRow, Fail> {
    let definition: Definition = serde_json::from_value(r.get(3))?;
    Ok(VersionRow {
        id: r.get(0),
        version: r.get(1),
        status: r.get(2),
        problems: definition.problems(),
        definition,
        rev: r.get(4),
        authors: r.get(5),
        changed_by: r.get(6),
        changed_at: r.get(7),
        submitted_by: r.get(8),
        submitted_at: r.get(9),
        approved_by: r.get(10),
        approved_at: r.get(11),
    })
}

#[derive(Serialize)]
pub struct Event {
    at: DateTime<Utc>,
    user: String,
    action: String,
    version: String,
    comment: String,
}

#[derive(Serialize)]
pub struct Detail {
    pub id: i64,
    pub name: String,
    pub unit: String,
    pub slot: Option<i32>,
    /// Newest first.
    pub versions: Vec<VersionRow>,
    pub events: Vec<Event>,
}

/// Newest first.
async fn versions<C: GenericClient>(c: &C, id: i64) -> Result<Vec<VersionRow>, Fail> {
    c.query(
        &format!("SELECT {COLS} FROM recipe_version WHERE recipe_id = $1 ORDER BY id DESC"),
        &[&id],
    )
    .await?
    .iter()
    .map(version_row)
    .collect()
}

fn unknown() -> Fail {
    Fail(axum::http::StatusCode::NOT_FOUND, "unknown recipe".into())
}

pub async fn unit(c: &Client, id: i64) -> Result<String, Fail> {
    let r = c
        .query_opt("SELECT unit FROM recipe WHERE id = $1", &[&id])
        .await?;
    r.map(|r| r.get(0)).ok_or_else(unknown)
}

pub async fn detail(c: &Client, id: i64) -> Result<Detail, Fail> {
    let r = c
        .query_opt("SELECT name, unit, slot FROM recipe WHERE id = $1", &[&id])
        .await?
        .ok_or_else(unknown)?;
    let events = c
        .query(
            "SELECT at, user_name, action, version, comment FROM recipe_event WHERE recipe_id = $1 ORDER BY id DESC",
            &[&id],
        )
        .await?
        .iter()
        .map(|r| Event {
            at: r.get(0),
            user: r.get(1),
            action: r.get(2),
            version: r.get(3),
            comment: r.get(4),
        })
        .collect();
    Ok(Detail {
        id,
        name: r.get(0),
        unit: r.get(1),
        slot: r.get(2),
        versions: versions(c, id).await?,
        events,
    })
}

/// One version with the recipe it belongs to.
pub struct Placed {
    pub name: String,
    pub unit: String,
    pub slot: Option<i32>,
    pub version: String,
    pub status: String,
    pub definition: Definition,
}

pub async fn version(c: &Client, id: i64, version_id: i64) -> Result<Placed, Fail> {
    let r = c
        .query_opt(
            "SELECT r.name, r.unit, r.slot, v.version, v.status, v.definition
             FROM recipe r JOIN recipe_version v ON v.recipe_id = r.id WHERE r.id = $1 AND v.id = $2",
            &[&id, &version_id],
        )
        .await?
        .ok_or_else(unknown)?;
    Ok(Placed {
        name: r.get(0),
        unit: r.get(1),
        slot: r.get(2),
        version: r.get(3),
        status: r.get(4),
        definition: serde_json::from_value(r.get(5))?,
    })
}

async fn event(
    tx: &Transaction<'_>,
    id: i64,
    user: &str,
    action: &str,
    version: &str,
    comment: &str,
) -> Result<(), Fail> {
    tx.execute(
        "INSERT INTO recipe_event (recipe_id, user_name, action, version, comment) VALUES ($1, $2, $3, $4, $5)",
        &[&id, &user, &action, &version, &comment],
    )
    .await?;
    Ok(())
}

async fn name_free(tx: &Transaction<'_>, r: &NewRecipe, except: i64) -> Result<(), Fail> {
    let taken = tx
        .query_opt(
            "SELECT 1 FROM recipe WHERE lower(unit) = lower($1) AND lower(name) = lower($2) AND id <> $3",
            &[&r.unit, &r.name, &except],
        )
        .await?;
    match taken {
        Some(_) => Err(Fail::conflict(format!(
            "{} already has a recipe {}",
            r.unit, r.name
        ))),
        None => Ok(()),
    }
}

/// One change at a time: names, places and versions depend on each other.
async fn begin(c: &mut Client) -> Result<Transaction<'_>, Fail> {
    let tx = c.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&(LOCK + 1)])
        .await?;
    Ok(tx)
}

async fn insert(tx: &Transaction<'_>, user: &str, r: &NewRecipe, via: &str) -> Result<i64, Fail> {
    name_free(tx, r, 0).await?;
    let id: i64 = tx
        .query_one(
            "INSERT INTO recipe (name, unit, slot, created_by) VALUES ($1, $2, $3, $4) RETURNING id",
            &[&r.name, &r.unit, &r.slot, &user],
        )
        .await?
        .get(0);
    draft(tx, id, user, "1.0.0", &r.definition).await?;
    event(tx, id, user, "created", "1.0.0", via).await?;
    Ok(id)
}

async fn draft(
    tx: &Transaction<'_>,
    id: i64,
    user: &str,
    version: &str,
    d: &Definition,
) -> Result<(), Fail> {
    tx.execute(
        "INSERT INTO recipe_version (recipe_id, version, status, definition, authors, changed_by)
         VALUES ($1, $2, 'draft', $3, ARRAY[$4::text], $4)",
        &[&id, &version, &serde_json::to_value(d)?, &user],
    )
    .await?;
    Ok(())
}

pub async fn create(c: &mut Client, user: &str, r: &NewRecipe) -> Result<i64, Fail> {
    let tx = begin(c).await?;
    let id = insert(&tx, user, r, "").await?;
    tx.commit().await?;
    Ok(id)
}

/// Number for a version with this content: counted from the newest one that was approved.
fn number(d: &Definition, all: &[VersionRow]) -> Version {
    let last = all.iter().find(|v| v.approved_at.is_some());
    let last = last.and_then(|v| Some((v.version.parse::<Version>().ok()?, &v.definition)));
    d.next_version(last.as_ref().map(|(v, d)| (v, *d)))
}

fn open(all: &[VersionRow]) -> Option<&VersionRow> {
    all.iter()
        .find(|v| v.status == "draft" || v.status == "in_review")
}

/// Save the draft, or start one. Returns its number and the content before.
pub async fn save(
    c: &mut Client,
    id: i64,
    user: &str,
    rev: Option<i32>,
    r: &NewRecipe,
) -> Result<(String, Json), Fail> {
    let tx = begin(c).await?;
    let now = tx
        .query_opt("SELECT name, unit, slot FROM recipe WHERE id = $1", &[&id])
        .await?
        .ok_or_else(unknown)?;
    let all = versions(&tx, id).await?;
    let now: (String, String, Option<i32>) = (now.get(0), now.get(1), now.get(2));
    if now != (r.name.clone(), r.unit.clone(), r.slot) {
        if all.iter().any(|v| v.approved_at.is_some()) {
            return Err(Fail::conflict(
                "name, unit and place are fixed after the first approval; make a copy",
            ));
        }
        name_free(&tx, r, id).await?;
        tx.execute(
            "UPDATE recipe SET name = $2, unit = $3, slot = $4 WHERE id = $1",
            &[&id, &r.name, &r.unit, &r.slot],
        )
        .await?;
    }
    let version = number(&r.definition, &all).to_string();
    let old = match (open(&all), rev) {
        (Some(v), Some(rev)) if v.status == "draft" && v.rev == rev => {
            tx.execute(
                "UPDATE recipe_version SET version = $2, definition = $3, rev = rev + 1, changed_by = $4, changed_at = now(),
                        authors = CASE WHEN $4 = ANY(authors) THEN authors ELSE authors || $4::text END
                 WHERE id = $1",
                &[&v.id, &version, &serde_json::to_value(&r.definition)?, &user],
            )
            .await?;
            serde_json::to_value(&v.definition)?
        }
        (None, None) => {
            draft(&tx, id, user, &version, &r.definition).await?;
            event(&tx, id, user, "draft", &version, "").await?;
            serde_json::to_value(all.first().map(|v| &v.definition))?
        }
        _ => return Err(changed()),
    };
    tx.commit().await?;
    Ok((version, old))
}

fn changed() -> Fail {
    Fail::conflict("somebody else changed this recipe; open it again")
}

pub struct Done {
    pub object: String,
    pub version: String,
    /// The recipe itself is gone with its only draft.
    pub gone: bool,
}

pub async fn act(
    c: &mut Client,
    id: i64,
    user: &str,
    req: &StatusReq,
    comment: &str,
    other_person: bool,
) -> Result<Done, Fail> {
    let tx = begin(c).await?;
    let r = tx
        .query_opt("SELECT name, unit, slot FROM recipe WHERE id = $1", &[&id])
        .await?
        .ok_or_else(unknown)?;
    let (name, unit, slot): (String, String, Option<i32>) = (r.get(0), r.get(1), r.get(2));
    let all = versions(&tx, id).await?;
    let v = all
        .iter()
        .find(|v| v.id == req.version_id)
        .ok_or_else(changed)?;
    let from = match req.action {
        Action::Submit | Action::Discard => "draft",
        Action::Recall | Action::Approve | Action::Reject => "in_review",
        Action::Withdraw => "approved",
    };
    if v.status != from || v.rev != req.rev {
        return Err(changed());
    }
    let mut gone = false;
    match req.action {
        Action::Submit => {
            if !v.problems.is_empty() {
                return Err(Fail::bad(v.problems.join("; ")));
            }
            if all
                .iter()
                .any(|a| a.status == "approved" && a.definition == v.definition)
            {
                return Err(Fail::bad("nothing differs from the approved version"));
            }
            tx.execute(
                "UPDATE recipe_version SET status = 'in_review', submitted_by = $2, submitted_at = now() WHERE id = $1",
                &[&v.id, &user],
            )
            .await?;
        }
        Action::Recall | Action::Reject => {
            // A new number: what the approver has on screen is no longer the one in review.
            tx.execute(
                "UPDATE recipe_version SET status = 'draft', rev = rev + 1, submitted_by = NULL, submitted_at = NULL WHERE id = $1",
                &[&v.id],
            )
            .await?;
        }
        Action::Discard => {
            tx.execute("DELETE FROM recipe_version WHERE id = $1", &[&v.id])
                .await?;
            gone = all.len() == 1;
        }
        Action::Approve => {
            if other_person && v.authors.iter().any(|a| a.eq_ignore_ascii_case(user)) {
                return Err(Fail(
                    axum::http::StatusCode::FORBIDDEN,
                    "you worked on this version; somebody else has to approve it".into(),
                ));
            }
            let taken = tx
                .query_opt(
                    "SELECT r.name FROM recipe r JOIN recipe_version v ON v.recipe_id = r.id AND v.status = 'approved'
                     WHERE r.id <> $1 AND lower(r.unit) = lower($2) AND r.slot = $3 LIMIT 1",
                    &[&id, &unit, &slot],
                )
                .await?;
            if let Some(t) = taken {
                return Err(Fail::conflict(format!(
                    "{unit} place {} is taken by the approved recipe {}; withdraw that one first",
                    slot.unwrap_or_default(),
                    t.get::<_, String>(0)
                )));
            }
            tx.execute(
                "UPDATE recipe_version SET status = 'superseded' WHERE recipe_id = $1 AND status = 'approved'",
                &[&id],
            )
            .await?;
            tx.execute(
                "UPDATE recipe_version SET status = 'approved', approved_by = $2, approved_at = now() WHERE id = $1",
                &[&v.id, &user],
            )
            .await?;
        }
        Action::Withdraw => {
            tx.execute(
                "UPDATE recipe_version SET status = 'withdrawn' WHERE id = $1",
                &[&v.id],
            )
            .await?;
        }
    }
    if gone {
        tx.execute("DELETE FROM recipe WHERE id = $1", &[&id])
            .await?;
    } else {
        event(&tx, id, user, req.action.name(), &v.version, comment).await?;
    }
    tx.commit().await?;
    Ok(Done {
        object: format!("{unit}/{name}"),
        version: v.version.clone(),
        gone,
    })
}

pub(super) async fn export(c: &Client, ids: &[i64]) -> Result<Vec<FileRecipe>, Fail> {
    let rows = c
        .query(
            "SELECT DISTINCT ON (r.unit, r.slot, r.name) r.name, r.unit, r.slot, v.version, v.definition
             FROM recipe r JOIN recipe_version v ON v.recipe_id = r.id
             WHERE cardinality($1::bigint[]) = 0 OR r.id = ANY($1)
             ORDER BY r.unit, r.slot, r.name, (v.status = 'approved') DESC, v.id DESC",
            &[&ids],
        )
        .await?;
    rows.iter()
        .map(|r| {
            Ok(FileRecipe {
                name: r.get(0),
                unit: r.get(1),
                slot: r.get(2),
                version: Some(r.get(3)),
                definition: serde_json::from_value(r.get(4))?,
            })
        })
        .collect()
}

/// What happened to a recipe that came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    New,
    /// The recipe existed; there is a new draft of it.
    Changed,
    Same,
    /// Somebody is working on another version: left alone.
    Busy,
}

/// The PLC only knows values: keep everything else of the recipe.
fn with_values(old: &Definition, new: &[Parameter]) -> Definition {
    let mut d = old.clone();
    d.parameters
        .retain(|p| new.iter().any(|n| n.name == p.name));
    for n in new {
        match d.parameters.iter_mut().find(|p| p.name == n.name) {
            Some(p) if super::plc::text_of(&p.value) == super::plc::text_of(&n.value) => {}
            Some(p) => p.value.clone_from(&n.value),
            None => d.parameters.push(n.clone()),
        }
    }
    d
}

/// `via`: `plc` finds the recipe by its place, `file` by its name.
pub async fn take_in(
    c: &mut Client,
    user: &str,
    recipes: &[NewRecipe],
    via: &str,
) -> Result<Vec<Taken>, Fail> {
    let tx = begin(c).await?;
    let mut out = Vec::new();
    for r in recipes {
        let found = if via == "plc" {
            // The approved one first: only one of them can be in use in a place.
            tx.query_opt(
                "SELECT r.id FROM recipe r WHERE lower(unit) = lower($1) AND slot = $2
                 ORDER BY EXISTS (SELECT 1 FROM recipe_version v WHERE v.recipe_id = r.id AND v.status = 'approved') DESC, id DESC
                 LIMIT 1",
                &[&r.unit, &r.slot],
            )
            .await?
        } else {
            tx.query_opt(
                "SELECT id FROM recipe WHERE lower(unit) = lower($1) AND lower(name) = lower($2)",
                &[&r.unit, &r.name],
            )
            .await?
        };
        let Some(id) = found.map(|r| r.get::<_, i64>(0)) else {
            insert(&tx, user, r, via).await?;
            out.push(Taken::New);
            continue;
        };
        let all = versions(&tx, id).await?;
        let newest = &all[0].definition;
        let definition = if via == "plc" {
            with_values(newest, &r.definition.parameters)
        } else {
            r.definition.clone()
        };
        if definition == *newest && all[0].status != "withdrawn" {
            out.push(Taken::Same);
            continue;
        }
        if open(&all).is_some() {
            out.push(Taken::Busy);
            continue;
        }
        let version = number(&definition, &all).to_string();
        draft(&tx, id, user, &version, &definition).await?;
        event(&tx, id, user, "draft", &version, via).await?;
        out.push(Taken::Changed);
    }
    tx.commit().await?;
    Ok(out)
}
