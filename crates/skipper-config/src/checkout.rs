//! Checking out objects, so that only one engineer at a time changes an object.
//!
//! * `object_checkout`: who has an object, and which version it had then;
//! * a change to an object that somebody else has is refused, whichever way it comes in
//!   (see [`guard`]). With [`Need::CheckedOut`] the engineer must have it himself;
//! * a new version that an object gets because its template changed is no change to the
//!   object itself, so it needs no check-out;
//! * undoing puts the definition from the moment of checking out back, as a new version.

use crate::{json, Changes, ConfigError, ConfigStore, Kind, Saved};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use skipper_model::deploy::Model;
use std::collections::HashMap;
use tokio_postgres::{Client, GenericClient, Transaction};

/// Serialises checking out with saving; the same lock as a save takes.
const LOCK: &str = "SELECT pg_advisory_xact_lock(7_202_614)";

const SCHEMA: &str = "
    CREATE TABLE object_checkout (
        kind    text NOT NULL,
        name    text NOT NULL,
        version text NOT NULL,
        by_user text NOT NULL,
        since   timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (kind, name),
        FOREIGN KEY (kind, name, version) REFERENCES object_version
    );
    COMMENT ON TABLE object_checkout IS 'Objects that an engineer has checked out; version = the one at that moment';
";

pub(crate) async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let new = tx
        .execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('checkout', 1)
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    if new > 0 {
        tx.batch_execute(SCHEMA).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectRef {
    pub kind: Kind,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checkout {
    #[serde(flatten)]
    pub object: ObjectRef,
    pub user: String,
    pub since: DateTime<Utc>,
    /// The object was saved since; undoing puts the older version back.
    pub changed: bool,
}

/// What a save asks of the objects it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Nobody else has them: imports and other changes to many objects at once.
    Free,
    /// The user has checked them out.
    CheckedOut,
}

fn names(objects: &[ObjectRef]) -> (Vec<&'static str>, Vec<&str>) {
    objects
        .iter()
        .map(|o| (o.kind.as_str(), o.name.as_str()))
        .unzip()
}

/// The objects in `saved` that are really changed or deleted; not the new ones, and not
/// those that only follow their template.
fn touched(saved: &[Saved], old: &Model, new: &Model) -> Vec<ObjectRef> {
    fn content<T: Serialize>(o: &T) -> Json {
        let mut v = json(o);
        if let Some(m) = v.as_object_mut() {
            m.remove("version");
        }
        v
    }
    let templates: HashMap<&str, _> = (old.templates.iter())
        .map(|t| (t.name.as_str(), t))
        .collect();
    let instances: HashMap<&str, _> = (old.instances.iter())
        .map(|i| (i.name.as_str(), i))
        .collect();
    let new_templates: HashMap<&str, _> = (new.templates.iter())
        .map(|t| (t.name.as_str(), t))
        .collect();
    let new_instances: HashMap<&str, _> = (new.instances.iter())
        .map(|i| (i.name.as_str(), i))
        .collect();
    saved
        .iter()
        .filter(|s| {
            let n = s.name.as_str();
            match s.kind {
                Kind::Device => old.devices.iter().any(|d| d.name == s.name),
                Kind::Template => templates.get(n).is_some_and(|o| {
                    s.deleted || new_templates.get(n).map(|t| content(*t)) != Some(content(*o))
                }),
                Kind::Instance => instances.get(n).is_some_and(|o| {
                    s.deleted || new_instances.get(n).map(|i| content(*i)) != Some(content(*o))
                }),
            }
        })
        .map(|s| ObjectRef {
            kind: s.kind,
            name: s.name.clone(),
        })
        .collect()
}

async fn holders<C: GenericClient>(
    c: &C,
    objects: &[ObjectRef],
) -> Result<HashMap<ObjectRef, String>, ConfigError> {
    let (kinds, names) = names(objects);
    let rows = c
        .query(
            "SELECT kind, name, by_user FROM object_checkout
               JOIN unnest($1::text[], $2::text[]) AS o (kind, name) USING (kind, name)",
            &[&kinds, &names],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let object = ObjectRef {
                kind: Kind::parse(r.get(0)),
                name: r.get(1),
            };
            (object, r.get(2))
        })
        .collect())
}

/// Refuse when somebody else than `user` has one of `objects`.
fn free(
    objects: &[ObjectRef],
    held: &HashMap<ObjectRef, String>,
    user: &str,
) -> Result<(), ConfigError> {
    let others: Vec<(String, String)> = objects
        .iter()
        .filter_map(|o| held.get(o).map(|by| (o, by)))
        .filter(|(_, by)| *by != user)
        .map(|(o, by)| (o.name.clone(), by.clone()))
        .collect();
    match others.is_empty() {
        true => Ok(()),
        false => Err(ConfigError::CheckedOut(others)),
    }
}

/// Called by a save, after it took the lock and before it writes.
pub(crate) async fn guard(
    tx: &Transaction<'_>,
    saved: &[Saved],
    old: &Model,
    new: &Model,
    user: &str,
    need: Need,
) -> Result<(), ConfigError> {
    let objects = touched(saved, old, new);
    if objects.is_empty() {
        return Ok(());
    }
    let held = holders(tx, &objects).await?;
    free(&objects, &held, user)?;
    if need == Need::CheckedOut {
        let missing: Vec<String> = objects
            .iter()
            .filter(|o| !held.contains_key(o))
            .map(|o| o.name.clone())
            .collect();
        if !missing.is_empty() {
            return Err(ConfigError::NotCheckedOut(missing));
        }
    }
    let deleted: Vec<ObjectRef> = saved
        .iter()
        .filter(|s| s.deleted)
        .map(|s| ObjectRef {
            kind: s.kind,
            name: s.name.clone(),
        })
        .collect();
    release(tx, &deleted).await
}

async fn release(tx: &Transaction<'_>, objects: &[ObjectRef]) -> Result<(), ConfigError> {
    let (kinds, names) = names(objects);
    tx.execute(
        "DELETE FROM object_checkout c USING unnest($1::text[], $2::text[]) AS o (kind, name)
          WHERE c.kind = o.kind AND c.name = o.name",
        &[&kinds, &names],
    )
    .await?;
    Ok(())
}

/// Put `objects` in the name of `user`, at their current version.
async fn take(tx: &Transaction<'_>, objects: &[ObjectRef], user: &str) -> Result<(), ConfigError> {
    let (kinds, names) = names(objects);
    tx.execute(
        "INSERT INTO object_checkout (kind, name, version, by_user)
         SELECT DISTINCT kind, name, version, $3 FROM object_current
           JOIN unnest($1::text[], $2::text[]) AS o (kind, name) USING (kind, name)
         ON CONFLICT (kind, name) DO NOTHING",
        &[&kinds, &names, &user],
    )
    .await?;
    let known: i64 = tx
        .query_one(
            "SELECT count(DISTINCT (kind, name)) FROM object_checkout
               JOIN unnest($1::text[], $2::text[]) AS o (kind, name) USING (kind, name)",
            &[&kinds, &names],
        )
        .await?
        .get(0);
    let mut asked: Vec<&ObjectRef> = objects.iter().collect();
    asked.sort();
    asked.dedup();
    if known as usize == asked.len() {
        return Ok(());
    }
    let held = holders(tx, objects).await?;
    match asked.into_iter().find(|o| !held.contains_key(o)) {
        Some(o) => Err(ConfigError::NotFound {
            kind: o.kind.as_str(),
            name: o.name.clone(),
        }),
        None => Ok(()),
    }
}

async fn begin(c: &mut Client) -> Result<Transaction<'_>, ConfigError> {
    let tx = c.transaction().await?;
    tx.execute(LOCK, &[]).await?;
    Ok(tx)
}

impl ConfigStore {
    /// Everything that is checked out, by anybody.
    pub async fn checkouts(&self) -> Result<Vec<Checkout>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT o.kind, o.name, o.by_user, o.since,
                        n.definition - 'version' IS DISTINCT FROM b.definition - 'version'
                   FROM object_checkout o
                   JOIN object_version b USING (kind, name, version)
                   JOIN object_current u ON u.kind = o.kind AND u.name = o.name
                   JOIN object_version n ON n.kind = u.kind AND n.name = u.name AND n.version = u.version
                  ORDER BY o.kind, o.name",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Checkout {
                object: ObjectRef {
                    kind: Kind::parse(r.get(0)),
                    name: r.get(1),
                },
                user: r.get(2),
                since: r.get(3),
                changed: r.get(4),
            })
            .collect())
    }

    /// Check out for `user`: all of `objects`, or none when somebody else has one of them.
    pub async fn check_out(&self, objects: &[ObjectRef], user: &str) -> Result<(), ConfigError> {
        let mut c = self.client.lock().await;
        let tx = begin(&mut c).await?;
        free(objects, &holders(&tx, objects).await?, user)?;
        take(&tx, objects, user).await?;
        Ok(tx.commit().await?)
    }

    /// Give `objects` back; what was saved stays.
    pub async fn check_in(&self, objects: &[ObjectRef], user: &str) -> Result<(), ConfigError> {
        let mut c = self.client.lock().await;
        let tx = begin(&mut c).await?;
        free(objects, &holders(&tx, objects).await?, user)?;
        release(&tx, objects).await?;
        Ok(tx.commit().await?)
    }

    /// Take `objects` over from whoever has them. Returns who had them.
    pub async fn override_checkout(
        &self,
        objects: &[ObjectRef],
        user: &str,
    ) -> Result<Vec<(String, String)>, ConfigError> {
        let mut c = self.client.lock().await;
        let tx = begin(&mut c).await?;
        let mut from: Vec<(ObjectRef, String)> = holders(&tx, objects)
            .await?
            .into_iter()
            .filter(|(_, by)| by != user)
            .collect();
        from.sort();
        let theirs: Vec<ObjectRef> = from.iter().map(|(o, _)| o.clone()).collect();
        release(&tx, &theirs).await?;
        take(&tx, objects, user).await?;
        tx.commit().await?;
        Ok(from.into_iter().map(|(o, by)| (o.name, by)).collect())
    }

    /// Give `objects` back as they were when `user` checked them out. Returns the new
    /// versions this gave, for what was saved in the meantime.
    pub async fn undo_checkout(
        &self,
        objects: &[ObjectRef],
        user: &str,
        comment: Option<&str>,
    ) -> Result<Vec<Saved>, ConfigError> {
        let mut back = Changes::default();
        {
            let c = self.client.lock().await;
            free(objects, &holders(&*c, objects).await?, user)?;
            let (kinds, names) = names(objects);
            let rows = c
                .query(
                    "SELECT kind, definition FROM object_checkout
                       JOIN object_version USING (kind, name, version)
                       JOIN unnest($1::text[], $2::text[]) AS o (kind, name) USING (kind, name)",
                    &[&kinds, &names],
                )
                .await?;
            let m = crate::model_from_rows(
                rows.iter()
                    .map(|r| (r.get::<_, String>(0), r.get::<_, Json>(1))),
            )?;
            back.templates = m.templates;
            back.instances = m.instances;
            back.devices = m.devices;
        }
        let saved = self
            .save_with(&back, user, comment, Need::CheckedOut)
            .await?
            .0;
        self.check_in(objects, user).await?;
        Ok(saved)
    }
}
