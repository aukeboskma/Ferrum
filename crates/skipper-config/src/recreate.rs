//! Versions of objects that are made again after they were deleted.

use crate::{parse_version, ConfigError, Kind, Saved};
use semver::Version;
use skipper_core::version::{bump, ChangeKind};
use skipper_model::deploy::Model;
use std::collections::HashMap;
use tokio_postgres::Client;

/// Let the history of a deleted name go on: `1.2.0`, `2.0.0` (deleted), then `3.0.0`
/// instead of a second `1.0.0`.
pub(crate) async fn continue_versions(
    c: &Client,
    saved: &mut [Saved],
    new: &mut Model,
) -> Result<(), ConfigError> {
    if !saved.iter().any(|s| s.from.is_none()) {
        return Ok(());
    }
    let mut last: HashMap<(String, String), Version> = HashMap::new();
    for r in c
        .query(
            "SELECT kind, name, version FROM object_version WHERE deleted",
            &[],
        )
        .await?
    {
        let v = parse_version(r.get::<_, &str>(2))?;
        let e = last
            .entry((r.get(0), r.get(1)))
            .or_insert_with(|| v.clone());
        if *e < v {
            *e = v;
        }
    }
    let mut versions: HashMap<(Kind, String), Version> = HashMap::new();
    for s in saved.iter_mut().filter(|s| s.from.is_none()) {
        if let Some(v) = last.get(&(s.kind.as_str().to_string(), s.name.clone())) {
            s.to = bump(v, ChangeKind::Major);
            versions.insert((s.kind, s.name.clone()), s.to.clone());
        }
    }
    if versions.is_empty() {
        return Ok(());
    }
    for t in &mut new.templates {
        if let Some(v) = versions.get(&(Kind::Template, t.name.clone())) {
            t.version = v.clone();
        }
    }
    for i in &mut new.instances {
        if let Some(v) = versions.get(&(Kind::Instance, i.name.clone())) {
            i.version = v.clone();
        }
    }
    Ok(())
}
