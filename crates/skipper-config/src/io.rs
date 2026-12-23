//! The central I/O list in the configuration database (see `skipper_model::io`).
//!
//! The list is saved together with objects ([`crate::Changes::io`]), in one transaction:
//! changing an address gives every object linked to it a new version.

use crate::{Changes, ConfigError, ConfigStore};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use skipper_model::deploy::Model;
use skipper_model::io::{link, wanted, IoPoint, Wanted};
use skipper_model::resolve::ModelError;
use skipper_model::{AttributeOverride, Instance};
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio_postgres::{Client, Row, Transaction};

/// Changes to the I/O list. Renames go first, then deletions, then `upsert`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IoChanges {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upsert: Vec<IoPoint>,
    /// Refused for tags that attributes are still linked to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delete: Vec<String>,
    /// Attributes linked to the old name follow to the new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rename: Vec<Rename>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    pub from: String,
    pub to: String,
}

impl IoChanges {
    pub fn is_empty(&self) -> bool {
        self.upsert.is_empty() && self.delete.is_empty() && self.rename.is_empty()
    }
}

/// What [`ConfigStore::save`] did to the I/O list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IoSaved {
    pub name: String,
    pub old: Option<IoPoint>,
    /// `None` when the tag was deleted.
    pub new: Option<IoPoint>,
}

const SCHEMA: &str = "
    CREATE TABLE io_point (
        name        text PRIMARY KEY,
        device      text NOT NULL,
        address     text NOT NULL,
        data_type   text NOT NULL,
        description text NOT NULL DEFAULT '',
        saved_by    text NOT NULL,
        saved_at    timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE io_point IS 'Central I/O list: every PLC address under a tag name';
";

/// Runs inside the migration of the configuration database.
pub(crate) async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let done = tx
        .query_opt(
            "SELECT 1 FROM skipper_schema WHERE component = 'io' AND version = 1",
            &[],
        )
        .await?;
    if done.is_none() {
        tx.batch_execute(SCHEMA).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('io', 1)",
            &[],
        )
        .await?;
    }
    Ok(())
}

const COLUMNS: &str = "name, device, address, data_type, description";

fn from_row(r: &Row) -> Result<IoPoint, ConfigError> {
    let name: String = r.get(0);
    let data_type = r
        .get::<_, &str>(3)
        .parse()
        .map_err(|e| ConfigError::Corrupt(format!("I/O tag `{name}`: {e}")))?;
    Ok(IoPoint {
        device: r.get(1),
        address: r.get(2),
        data_type,
        description: r.get(4),
        name,
    })
}

async fn fetch(c: &Client, names: &[String]) -> Result<HashMap<String, IoPoint>, ConfigError> {
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = c
        .query(
            &format!("SELECT {COLUMNS} FROM io_point WHERE name = ANY($1)"),
            &[&names],
        )
        .await?;
    rows.iter()
        .map(|r| from_row(r).map(|p| (p.name.clone(), p)))
        .collect()
}

fn invalid(msgs: Vec<String>) -> ConfigError {
    ConfigError::Invalid(msgs.into_iter().map(ModelError::IoList).collect())
}

/// Result of [`prepare`]: what to write, and the links without a tag in the list.
#[derive(Default)]
pub(crate) struct Prepared {
    pub saved: Vec<IoSaved>,
    /// Object name -> `attribute: tag` of links to a tag that does not exist.
    pub missing: HashMap<String, Vec<(String, String)>>,
}

/// Apply the I/O changes in memory, check them, and fill in the links of `model`.
pub(crate) async fn prepare(
    c: &Client,
    changes: &Changes,
    model: &mut Model,
) -> Result<Prepared, ConfigError> {
    let io = &changes.io;
    let mut problems = Vec::new();
    let mut upsert = Vec::with_capacity(io.upsert.len());
    let mut seen = HashSet::new();
    for p in &io.upsert {
        match p.normalized() {
            Ok(p) if !seen.insert(p.name.clone()) => {
                problems.push(format!("I/O tag `{}` occurs twice", p.name));
            }
            Ok(p) => upsert.push(p),
            Err(e) => problems.push(e),
        }
    }
    for r in &io.rename {
        if let Err(e) = skipper_model::io::check_name(&r.to) {
            problems.push(e);
        }
    }
    if !problems.is_empty() {
        return Err(invalid(problems));
    }

    // A renamed tag: point the attributes that use it at the new name.
    let find = |m: &Model| -> Result<Vec<Wanted>, ConfigError> {
        wanted(&m.templates, &m.instances).map_err(|e| ConfigError::Invalid(vec![e]))
    };
    let mut links = find(model)?;
    if !io.rename.is_empty() {
        let to: HashMap<&str, &str> = io
            .rename
            .iter()
            .map(|r| (r.from.as_str(), r.to.as_str()))
            .collect();
        for w in &links {
            if let Some(new) = to.get(w.tag.as_str()) {
                follow(&mut model.instances[w.instance], &w.attribute, new);
            }
        }
        links = find(model)?;
    }

    let mut names: HashSet<String> = links.iter().map(|w| w.tag.clone()).collect();
    names.extend(upsert.iter().map(|p| p.name.clone()));
    names.extend(io.delete.iter().cloned());
    for r in &io.rename {
        names.extend([r.from.clone(), r.to.clone()]);
    }
    let names: Vec<String> = names.into_iter().collect();
    let before = fetch(c, &names).await?;
    let mut points = before.clone();

    // All old names go first, so tags can swap names.
    let mut moved = Vec::new();
    for r in &io.rename {
        match points.remove(&r.from) {
            Some(p) => moved.push((r, p)),
            None => problems.push(format!("I/O tag `{}` does not exist", r.from)),
        }
    }
    for n in &io.delete {
        points.remove(n);
    }
    for (r, mut p) in moved {
        p.name = r.to.clone();
        if points.insert(r.to.clone(), p).is_some() {
            problems.push(format!("I/O tag `{}` already exists", r.to));
        }
    }
    for p in upsert {
        points.insert(p.name.clone(), p);
    }

    let deleted: HashSet<&str> = io.delete.iter().map(String::as_str).collect();
    let devices: HashSet<&str> = model.devices.iter().map(|d| d.name.as_str()).collect();
    let mut in_use: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut no_plc: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for w in &links {
        match points.get(&w.tag) {
            None if deleted.contains(w.tag.as_str()) => in_use.entry(&w.tag).or_default().push(
                format!("{}.{}", model.instances[w.instance].name, w.attribute),
            ),
            Some(p) if !devices.contains(p.device.as_str()) => {
                no_plc.entry(&p.device).or_default().push(&w.tag);
            }
            _ => {}
        }
    }
    for (tag, by) in in_use {
        problems.push(format!(
            "I/O tag `{tag}` cannot be deleted: it is used by {}",
            some_of(&by)
        ));
    }
    for (device, tags) in no_plc {
        problems.push(format!(
            "PLC `{device}` does not exist, but linked I/O tags are in it: {}",
            some_of(&tags)
        ));
    }
    if !problems.is_empty() {
        return Err(invalid(problems));
    }

    let mut out = Prepared::default();
    for w in link(&mut model.instances, links, &points) {
        out.missing
            .entry(model.instances[w.instance].name.clone())
            .or_default()
            .push((w.attribute, w.tag));
    }
    if !io.is_empty() {
        let mut names: Vec<&String> = before.keys().chain(points.keys()).collect();
        names.sort();
        names.dedup();
        for n in names {
            let (old, new) = (before.get(n), points.get(n));
            if old != new {
                out.saved.push(IoSaved {
                    name: n.clone(),
                    old: old.cloned(),
                    new: new.cloned(),
                });
            }
        }
    }
    Ok(out)
}

/// The first few of a list, for in a message.
fn some_of<T: AsRef<str>>(l: &[T]) -> String {
    let mut s = l
        .iter()
        .take(5)
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .join(", ");
    if l.len() > 5 {
        s.push_str(&format!(" and {} more", l.len() - 5));
    }
    s
}

fn follow(i: &mut Instance, attribute: &str, tag: &str) {
    let o: &mut AttributeOverride = i.overrides.entry(attribute.to_string()).or_default();
    o.io = Some(format!("{}{tag}", skipper_model::io::LINK_PREFIX));
}

/// Write the prepared changes, as part of the transaction that saves the objects.
pub(crate) async fn write(
    tx: &Transaction<'_>,
    saved: &[IoSaved],
    user: &str,
) -> Result<(), tokio_postgres::Error> {
    let gone: Vec<&str> = saved
        .iter()
        .filter(|s| s.new.is_none())
        .map(|s| s.name.as_str())
        .collect();
    if !gone.is_empty() {
        tx.execute("DELETE FROM io_point WHERE name = ANY($1)", &[&gone])
            .await?;
    }
    let new: Vec<&IoPoint> = saved.iter().filter_map(|s| s.new.as_ref()).collect();
    // One statement per block of lines: an import can bring a whole PLC.
    for block in new.chunks(5000) {
        let col = |f: fn(&IoPoint) -> String| block.iter().map(|p| f(p)).collect::<Vec<_>>();
        tx.execute(
            "INSERT INTO io_point (name, device, address, data_type, description, saved_by)
             SELECT u.*, $6 FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::text[]) u
             ON CONFLICT (name) DO UPDATE
               SET device = EXCLUDED.device, address = EXCLUDED.address,
                   data_type = EXCLUDED.data_type, description = EXCLUDED.description,
                   saved_by = EXCLUDED.saved_by, saved_at = now()",
            &[
                &col(|p| p.name.clone()),
                &col(|p| p.device.clone()),
                &col(|p| p.address.clone()),
                &col(|p| p.data_type.to_string()),
                &col(|p| p.description.clone()),
                &user,
            ],
        )
        .await?;
    }
    Ok(())
}

impl ConfigStore {
    /// The whole I/O list, sorted by name.
    pub async fn io_points(&self) -> Result<Vec<IoPoint>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                &format!("SELECT {COLUMNS} FROM io_point ORDER BY name"),
                &[],
            )
            .await?;
        rows.iter().map(from_row).collect()
    }

    /// Tags whose name, description or address contains every word of `text`, for a pick list.
    pub async fn io_search(&self, text: &str, limit: i64) -> Result<Vec<IoPoint>, ConfigError> {
        let words: Vec<String> = text
            .split_whitespace()
            .map(|w| {
                let w = w
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{w}%")
            })
            .collect();
        let c = self.client.lock().await;
        let rows = c
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM io_point
                      WHERE (name || ' ' || description || ' ' || address) ILIKE ALL($1)
                      ORDER BY name LIMIT $2"
                ),
                &[&words, &limit],
            )
            .await?;
        rows.iter().map(from_row).collect()
    }

    /// The given tags, as far as they exist.
    pub async fn io_lookup(&self, names: &[String]) -> Result<Vec<IoPoint>, ConfigError> {
        let c = self.client.lock().await;
        Ok(fetch(&c, names).await?.into_values().collect())
    }

    /// When the list was last changed, and by whom.
    pub async fn io_last_saved(&self) -> Result<Option<(DateTime<Utc>, String)>, ConfigError> {
        let c = self.client.lock().await;
        Ok(c.query_opt(
            "SELECT saved_at, saved_by FROM io_point ORDER BY saved_at DESC LIMIT 1",
            &[],
        )
        .await?
        .map(|r| (r.get(0), r.get(1))))
    }
}
