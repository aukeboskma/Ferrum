//! # skipper-config
//!
//! The configuration database. Every saved change to a template, instance or
//! device becomes a new, immutable **version** row, so the full history of
//! every object is kept. On top of that:
//!
//! * `object_current` points at the configured version of each object;
//! * a **deployment** records exactly which versions went live on which node;
//! * `runtime_object` is where a running node reports which versions it
//!   actually runs, so the engineering GUI can show "configured 1.3.0, running 1.2.1".
//!
//! Saving validates the whole model first and computes the next SemVer of each
//! object from what changed (see `skipper_model::versioning`). A template
//! change bumps every instance whose tags change because of it.

pub mod checkout;
pub mod io;
pub mod nodes;
pub mod partial;
mod reconnect;
mod recreate;

pub mod priorities;

use checkout::Need;
use chrono::{DateTime, Utc};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use skipper_core::version::{bump, ChangeKind};
use skipper_model::deploy::{plan, DeployPlan, Model};
use skipper_model::resolve::{resolve_instance, ModelError, Resolver};
use skipper_model::versioning::{instance_change, template_change};
use skipper_model::{Device, Instance, Template};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Mutex;
use tokio_postgres::Client;
use tracing::info;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("configuration database: {0}")]
    Db(#[from] tokio_postgres::Error),
    #[error("stored definition is invalid: {0}")]
    Corrupt(String),
    #[error("model is invalid ({} problem(s)):\n{}{}", .0.len(),
        .0.iter().take(50).map(|e| format!("  - {e}")).collect::<Vec<_>>().join("\n"),
        if .0.len() > 50 { format!("\n  ... and {} more", .0.len() - 50) } else { String::new() })]
    Invalid(Vec<ModelError>),
    #[error("{kind} `{name}` does not exist")]
    NotFound { kind: &'static str, name: String },
    /// Object and who has it.
    #[error("checked out by somebody else: {}", .0.iter().take(20)
        .map(|(name, by)| format!("{name} ({by})")).collect::<Vec<_>>().join(", "))]
    CheckedOut(Vec<(String, String)>),
    #[error("not checked out: {}", .0.iter().take(20).cloned().collect::<Vec<_>>().join(", "))]
    NotCheckedOut(Vec<String>),
}

/// Kinds of versioned objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Template,
    Instance,
    Device,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Template => "template",
            Kind::Instance => "instance",
            Kind::Device => "device",
        }
    }
    fn parse(s: &str) -> Kind {
        match s {
            "template" => Kind::Template,
            "device" => Kind::Device,
            _ => Kind::Instance,
        }
    }
}

/// A batch of changes to save in one transaction.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Changes {
    #[serde(default)]
    pub templates: Vec<Template>,
    #[serde(default)]
    pub instances: Vec<Instance>,
    #[serde(default)]
    pub devices: Vec<Device>,
    #[serde(default)]
    pub delete_instances: Vec<String>,
    #[serde(default)]
    pub delete_templates: Vec<String>,
    #[serde(default)]
    pub delete_devices: Vec<String>,
    /// Changes to the central I/O list.
    #[serde(default, skip_serializing_if = "io::IoChanges::is_empty")]
    pub io: io::IoChanges,
}

/// One object written by [`ConfigStore::save`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Saved {
    pub kind: Kind,
    pub name: String,
    pub from: Option<Version>,
    pub to: Version,
    pub deleted: bool,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VersionInfo {
    pub version: Version,
    pub deleted: bool,
    pub created_at: DateTime<Utc>,
    pub created_by: String,
    pub comment: Option<String>,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Deployment {
    pub id: i64,
    pub node: String,
    pub deployed_at: DateTime<Utc>,
    pub deployed_by: String,
    pub plan: DeployPlan,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunningObject {
    pub kind: Kind,
    pub name: String,
    pub version: Version,
    pub since: DateTime<Utc>,
}

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE object_version (
        kind        text NOT NULL CHECK (kind IN ('template', 'instance', 'device')),
        name        text NOT NULL,
        version     text NOT NULL,
        definition  jsonb NOT NULL,
        deleted     boolean NOT NULL DEFAULT false,
        created_at  timestamptz NOT NULL DEFAULT now(),
        created_by  text NOT NULL,
        comment     text,
        details     jsonb NOT NULL DEFAULT '[]',
        PRIMARY KEY (kind, name, version)
    );
    CREATE TABLE object_current (
        kind    text NOT NULL,
        name    text NOT NULL,
        version text NOT NULL,
        PRIMARY KEY (kind, name),
        FOREIGN KEY (kind, name, version) REFERENCES object_version
    );
    CREATE TABLE deployment (
        id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        node        text NOT NULL,
        deployed_at timestamptz NOT NULL DEFAULT now(),
        deployed_by text NOT NULL,
        comment     text,
        plan        jsonb NOT NULL
    );
    CREATE INDEX deployment_node ON deployment (node, id DESC);
    CREATE TABLE deployment_object (
        deployment_id bigint NOT NULL REFERENCES deployment,
        kind          text NOT NULL,
        name          text NOT NULL,
        version       text NOT NULL,
        PRIMARY KEY (deployment_id, kind, name),
        FOREIGN KEY (kind, name, version) REFERENCES object_version
    );
    CREATE TABLE runtime_object (
        node    text NOT NULL,
        kind    text NOT NULL,
        name    text NOT NULL,
        version text NOT NULL,
        since   timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (node, kind, name)
    );
    "#,
    ),
    (
        2,
        r#"
    CREATE TABLE runtime_lease (
        grp        text PRIMARY KEY,
        holder     text NOT NULL,
        acquired_at timestamptz NOT NULL DEFAULT now(),
        expires_at timestamptz NOT NULL
    );
    "#,
    ),
];

/// Result of one lease call, see [`ConfigStore::lease_detail`].
#[derive(Debug, Clone, PartialEq)]
pub struct LeaseOutcome {
    pub held: bool,
    /// Who holds the lease after the call.
    pub holder: Option<String>,
    /// Who held it before the call; `None`: nobody (first start, or it was handed over).
    pub previous: Option<String>,
    /// How long the previous lease had been expired, in ms; negative = still valid.
    pub expired_ms: Option<f64>,
}

pub struct ConfigStore {
    client: Arc<Mutex<Client>>,
}

fn json<T: Serialize>(v: &T) -> Json {
    serde_json::to_value(v).unwrap_or(Json::Null)
}

fn parse_version(s: &str) -> Result<Version, ConfigError> {
    Version::parse(s).map_err(|e| ConfigError::Corrupt(format!("version `{s}`: {e}")))
}

impl ConfigStore {
    pub async fn connect(conn: &str) -> Result<ConfigStore, ConfigError> {
        let (client, connection) = skipper_pg::connect(conn).await?;
        let client = reconnect::keep_connected(conn, client, connection);
        migrate(&mut *client.lock().await).await?;
        Ok(ConfigStore { client })
    }

    /// The configured model (current version of every object).
    pub async fn configured(&self) -> Result<Model, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT v.kind, v.definition FROM object_current c
                   JOIN object_version v USING (kind, name, version)
                  ORDER BY v.kind, v.name",
                &[],
            )
            .await?;
        model_from_rows(
            rows.iter()
                .map(|r| (r.get::<_, String>(0), r.get::<_, Json>(1))),
        )
    }

    /// The model as last deployed to `node` (empty if never deployed).
    pub async fn deployed(&self, node: &str) -> Result<Model, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT v.kind, v.definition FROM deployment_object d
                   JOIN object_version v USING (kind, name, version)
                  WHERE d.deployment_id = (SELECT max(id) FROM deployment WHERE node = $1)
                  ORDER BY v.kind, v.name",
                &[&node],
            )
            .await?;
        model_from_rows(
            rows.iter()
                .map(|r| (r.get::<_, String>(0), r.get::<_, Json>(1))),
        )
    }

    /// Validate and save a batch of changes. Versions are computed here; versions
    /// in the input are ignored. Returns every object that got a new version.
    /// Refused when somebody else has checked out one of the objects, see [`checkout`].
    pub async fn save(
        &self,
        changes: &Changes,
        user: &str,
        comment: Option<&str>,
    ) -> Result<Vec<Saved>, ConfigError> {
        Ok(self
            .save_inner(changes, user, comment, false, Need::Free)
            .await?
            .0)
    }

    /// Like [`ConfigStore::save`] (or [`ConfigStore::preview`] with `dry_run`), and also
    /// returns what changed in the I/O list.
    pub async fn save_with_io(
        &self,
        changes: &Changes,
        user: &str,
        comment: Option<&str>,
        dry_run: bool,
    ) -> Result<(Vec<Saved>, Vec<io::IoSaved>), ConfigError> {
        self.save_inner(changes, user, comment, dry_run, Need::Free)
            .await
    }

    /// Like [`ConfigStore::save_with_io`], and says what `user` must have checked out.
    pub async fn save_with(
        &self,
        changes: &Changes,
        user: &str,
        comment: Option<&str>,
        need: Need,
    ) -> Result<(Vec<Saved>, Vec<io::IoSaved>), ConfigError> {
        self.save_inner(changes, user, comment, false, need).await
    }

    /// Validate `changes` and return what [`ConfigStore::save`] would save, without writing.
    pub async fn preview(&self, changes: &Changes) -> Result<Vec<Saved>, ConfigError> {
        Ok(self
            .save_inner(changes, "", None, true, Need::Free)
            .await?
            .0)
    }

    async fn save_inner(
        &self,
        changes: &Changes,
        user: &str,
        comment: Option<&str>,
        dry_run: bool,
        need: Need,
    ) -> Result<(Vec<Saved>, Vec<io::IoSaved>), ConfigError> {
        let old = self.configured().await?;
        let mut new = old.clone();
        upsert(&mut new.templates, &changes.templates, |t| &t.name);
        upsert(&mut new.instances, &changes.instances, |i| &i.name);
        upsert(&mut new.devices, &changes.devices, |d| &d.name);
        new.instances
            .retain(|i| !changes.delete_instances.contains(&i.name));
        new.templates
            .retain(|t| !changes.delete_templates.contains(&t.name));
        new.devices
            .retain(|d| !changes.delete_devices.contains(&d.name));

        let linked = io::prepare(&*self.client.lock().await, changes, &mut new).await?;

        let old_templates: HashMap<&str, &Template> =
            old.templates.iter().map(|t| (t.name.as_str(), t)).collect();
        let old_instances: HashMap<&str, &Instance> =
            old.instances.iter().map(|i| (i.name.as_str(), i)).collect();

        // Templates first: their versions are part of nothing else, but instances depend on their content.
        let mut saved = Vec::new();
        for t in new.templates.iter_mut() {
            match old_templates.get(t.name.as_str()).copied() {
                None => {
                    t.version = Version::new(1, 0, 0);
                    saved.push(Saved {
                        kind: Kind::Template,
                        name: t.name.clone(),
                        from: None,
                        to: t.version.clone(),
                        deleted: false,
                        details: vec!["created".into()],
                    });
                }
                Some(o) => {
                    let mut probe = t.clone();
                    probe.version = o.version.clone();
                    match template_change(o, &probe) {
                        Some(ch) => {
                            t.version = ch.next_version(&o.version);
                            saved.push(Saved {
                                kind: Kind::Template,
                                name: t.name.clone(),
                                from: Some(o.version.clone()),
                                to: t.version.clone(),
                                deleted: false,
                                details: ch.details,
                            });
                        }
                        None => t.version = o.version.clone(),
                    }
                }
            }
        }

        let r_new = Resolver::new(&new.templates, &new.instances)
            .map_err(|e| ConfigError::Invalid(vec![e]))?;
        r_new.validate().map_err(ConfigError::Invalid)?;
        for d in &new.devices {
            if !skipper_model::resolve::valid_name(&d.name) {
                return Err(ConfigError::Invalid(vec![ModelError::Name(d.name.clone())]));
            }
        }
        let tags = r_new
            .all_tags()
            .map_err(|e| ConfigError::Invalid(vec![e]))?;
        let errors = skipper_model::runtime::check_devices(&new.devices, &tags);
        if !errors.is_empty() {
            return Err(ConfigError::Invalid(errors));
        }
        let r_old = Resolver::new(&old.templates, &old.instances)
            .map_err(|e| ConfigError::Invalid(vec![e]))?;

        let mut new_instances = new.instances.clone();
        for i in new_instances.iter_mut() {
            match old_instances.get(i.name.as_str()).copied() {
                None => {
                    i.version = Version::new(1, 0, 0);
                    saved.push(Saved {
                        kind: Kind::Instance,
                        name: i.name.clone(),
                        from: None,
                        to: i.version.clone(),
                        deleted: false,
                        details: vec!["created".into()],
                    });
                }
                Some(o) => {
                    let old_tags =
                        resolve_instance(&r_old, o).map_err(|e| ConfigError::Invalid(vec![e]))?;
                    let new_tags =
                        resolve_instance(&r_new, i).map_err(|e| ConfigError::Invalid(vec![e]))?;
                    match instance_change(o, &old_tags, i, &new_tags) {
                        Some(ch) => {
                            i.version = ch.next_version(&o.version);
                            saved.push(Saved {
                                kind: Kind::Instance,
                                name: i.name.clone(),
                                from: Some(o.version.clone()),
                                to: i.version.clone(),
                                deleted: false,
                                details: ch.details,
                            });
                        }
                        None => i.version = o.version.clone(),
                    }
                }
            }
        }
        new.instances = new_instances;
        // Allowed (the list may follow later), but never silently.
        for s in saved.iter_mut().filter(|s| s.kind == Kind::Instance) {
            for (attribute, tag) in linked.missing.get(&s.name).into_iter().flatten() {
                s.details
                    .push(format!("`{attribute}`: `{tag}` is not in the I/O list"));
            }
        }

        // Devices carry no version in their definition; any change is a patch.
        let mut device_versions: BTreeMap<String, Version> = BTreeMap::new();
        {
            let c = self.client.lock().await;
            for r in c
                .query(
                    "SELECT name, version FROM object_current WHERE kind = 'device'",
                    &[],
                )
                .await?
            {
                device_versions.insert(r.get(0), parse_version(r.get::<_, &str>(1))?);
            }
        }
        for d in &new.devices {
            match old.devices.iter().find(|o| o.name == d.name) {
                None => saved.push(Saved {
                    kind: Kind::Device,
                    name: d.name.clone(),
                    from: None,
                    to: Version::new(1, 0, 0),
                    deleted: false,
                    details: vec!["created".into()],
                }),
                Some(o) if o != d => {
                    let from = device_versions
                        .get(&d.name)
                        .cloned()
                        .unwrap_or(Version::new(1, 0, 0));
                    let to = bump(&from, ChangeKind::Patch);
                    saved.push(Saved {
                        kind: Kind::Device,
                        name: d.name.clone(),
                        from: Some(from),
                        to,
                        deleted: false,
                        details: vec!["settings changed".into()],
                    });
                }
                _ => {}
            }
        }

        // Deletions get a new major version marked deleted, so the history shows who deleted what.
        let deleted = |kind: Kind,
                       names: &[String],
                       exists: &dyn Fn(&str) -> Option<Version>|
         -> Vec<Saved> {
            names
                .iter()
                .filter_map(|n| {
                    exists(n).map(|v| Saved {
                        kind,
                        name: n.clone(),
                        from: Some(v.clone()),
                        to: bump(&v, ChangeKind::Major),
                        deleted: true,
                        details: vec!["deleted".into()],
                    })
                })
                .collect()
        };
        saved.extend(deleted(Kind::Instance, &changes.delete_instances, &|n| {
            old.instances
                .iter()
                .find(|i| i.name == n)
                .map(|i| i.version.clone())
        }));
        saved.extend(deleted(Kind::Template, &changes.delete_templates, &|n| {
            old.templates
                .iter()
                .find(|i| i.name == n)
                .map(|i| i.version.clone())
        }));
        saved.extend(deleted(Kind::Device, &changes.delete_devices, &|n| {
            device_versions.get(n).cloned()
        }));

        recreate::continue_versions(&*self.client.lock().await, &mut saved, &mut new).await?;
        if dry_run {
            return Ok((saved, linked.saved));
        }
        // Write.
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        tx.execute("SELECT pg_advisory_xact_lock(7_202_614)", &[])
            .await?;
        checkout::guard(&tx, &saved, &old, &new, user, need).await?;
        // Prepared once: a bulk import writes thousands of rows.
        let st_version = tx
            .prepare(
                "INSERT INTO object_version (kind, name, version, definition, deleted, created_by, comment, details)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .await?;
        let st_delete = tx
            .prepare("DELETE FROM object_current WHERE kind = $1 AND name = $2")
            .await?;
        let st_current = tx
            .prepare(
                "INSERT INTO object_current (kind, name, version) VALUES ($1, $2, $3)
                 ON CONFLICT (kind, name) DO UPDATE SET version = EXCLUDED.version",
            )
            .await?;
        let new_templates: HashMap<&str, &Template> =
            new.templates.iter().map(|t| (t.name.as_str(), t)).collect();
        let new_instances: HashMap<&str, &Instance> =
            new.instances.iter().map(|i| (i.name.as_str(), i)).collect();
        for s in &saved {
            let def: Json = match (s.kind, s.deleted) {
                (_, true) => Json::Null,
                (Kind::Template, _) => new_templates
                    .get(s.name.as_str())
                    .map(|t| json(*t))
                    .unwrap_or(Json::Null),
                (Kind::Instance, _) => new_instances
                    .get(s.name.as_str())
                    .map(|t| json(*t))
                    .unwrap_or(Json::Null),
                (Kind::Device, _) => new
                    .devices
                    .iter()
                    .find(|t| t.name == s.name)
                    .map(json)
                    .unwrap_or(Json::Null),
            };
            let ver = s.to.to_string();
            tx.execute(
                &st_version,
                &[
                    &s.kind.as_str(),
                    &s.name,
                    &ver,
                    &def,
                    &s.deleted,
                    &user,
                    &comment,
                    &json(&s.details),
                ],
            )
            .await?;
            if s.deleted {
                tx.execute(&st_delete, &[&s.kind.as_str(), &s.name]).await?;
            } else {
                tx.execute(&st_current, &[&s.kind.as_str(), &s.name, &ver])
                    .await?;
            }
        }
        io::write(&tx, &linked.saved, user).await?;
        tx.commit().await?;
        info!(
            user,
            objects = saved.len(),
            io = linked.saved.len(),
            "configuration saved"
        );
        Ok((saved, linked.saved))
    }

    /// Deploy the configured model to `node`. With `dry_run` only the plan is returned.
    /// A node in the list of [`nodes`] shares the PLCs with the others there: then all of
    /// them get the same deployment at once, and each runs its own part of it.
    pub async fn deploy(
        &self,
        node: &str,
        user: &str,
        comment: Option<&str>,
        dry_run: bool,
    ) -> Result<DeployPlan, ConfigError> {
        let deployed = self.deployed(node).await?;
        let configured = self.configured().await?;
        let p = plan(&deployed, &configured).map_err(ConfigError::Invalid)?;
        if dry_run {
            return Ok(p);
        }
        let nodes = self.nodes().await?;
        let placement = match nodes.iter().any(|n| n.name == node) {
            true => self.placement().await?,
            false => None,
        };
        let mut targets = vec![(node.to_string(), p.clone())];
        let mut changed = !same(&deployed, &configured, &p)
            || (placement.is_some() && placement != self.deployed_placement(node).await?);
        if placement.is_some() {
            for n in nodes.iter().filter(|n| n.name != node) {
                let deployed = self.deployed(&n.name).await?;
                let p = plan(&deployed, &configured).map_err(ConfigError::Invalid)?;
                changed |= !same(&deployed, &configured, &p)
                    || placement != self.deployed_placement(&n.name).await?;
                targets.push((n.name.clone(), p));
            }
        }
        if !changed {
            return Ok(p);
        }
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        for (node, p) in &targets {
            let id: i64 = tx
                .query_one(
                    "INSERT INTO deployment (node, deployed_by, comment, plan) VALUES ($1, $2, $3, $4) RETURNING id",
                    &[node, &user, &comment, &json(p)],
                )
                .await?
                .get(0);
            tx.execute(
                "INSERT INTO deployment_object (deployment_id, kind, name, version)
                 SELECT $1, kind, name, version FROM object_current",
                &[&id],
            )
            .await?;
            if let Some(pl) = &placement {
                tx.execute(
                    "INSERT INTO deployment_placement (deployment_id, placement) VALUES ($1, $2)",
                    &[&id, &json(pl)],
                )
                .await?;
            }
            info!(node, id, steps = p.steps.len(), "deployed");
        }
        tx.commit().await?;
        Ok(p)
    }

    /// Take or renew the lease for a redundancy group. Returns `true` when `holder`
    /// holds the lease afterwards. Uses the database clock, so the nodes' clocks
    /// do not matter. A lease that is not renewed within `ttl` can be taken over.
    pub async fn lease(
        &self,
        group: &str,
        holder: &str,
        ttl: std::time::Duration,
    ) -> Result<bool, ConfigError> {
        Ok(self.lease_detail(group, holder, ttl).await?.held)
    }

    /// [`lease`](Self::lease), and who had the lease before this call and since when it
    /// had expired: that says *why* a node could take over (the other one stopped renewing,
    /// or handed over), or who holds it instead.
    pub async fn lease_detail(
        &self,
        group: &str,
        holder: &str,
        ttl: std::time::Duration,
    ) -> Result<LeaseOutcome, ConfigError> {
        let c = self.client.lock().await;
        let secs = ttl.as_secs_f64();
        let row = c
            .query_one(
                "WITH old AS (SELECT holder, expires_at FROM runtime_lease WHERE grp = $1),
                 up AS (
                   INSERT INTO runtime_lease (grp, holder, expires_at)
                   VALUES ($1, $2, now() + make_interval(secs => $3))
                   ON CONFLICT (grp) DO UPDATE
                     SET holder = EXCLUDED.holder,
                         expires_at = EXCLUDED.expires_at,
                         acquired_at = CASE WHEN runtime_lease.holder = EXCLUDED.holder
                                            THEN runtime_lease.acquired_at ELSE now() END
                   WHERE runtime_lease.holder = EXCLUDED.holder OR runtime_lease.expires_at < now()
                   RETURNING holder)
                 SELECT (SELECT holder FROM up), (SELECT holder FROM old),
                        (SELECT (extract(epoch FROM now() - expires_at) * 1000)::float8 FROM old)",
                &[&group, &holder, &secs],
            )
            .await?;
        let held = row.get::<_, Option<String>>(0).is_some();
        let previous: Option<String> = row.get(1);
        let expired_ms: Option<f64> = row.get(2);
        Ok(LeaseOutcome {
            held,
            holder: if held {
                Some(holder.to_string())
            } else {
                previous.clone()
            },
            previous,
            expired_ms,
        })
    }

    /// Give up the lease (clean shutdown), so the standby takes over at once.
    pub async fn release(&self, group: &str, holder: &str) -> Result<(), ConfigError> {
        let c = self.client.lock().await;
        c.execute(
            "DELETE FROM runtime_lease WHERE grp = $1 AND holder = $2",
            &[&group, &holder],
        )
        .await?;
        Ok(())
    }

    /// Current lease holder of a group, if the lease is valid.
    pub async fn lease_holder(&self, group: &str) -> Result<Option<String>, ConfigError> {
        let c = self.client.lock().await;
        Ok(c.query_opt(
            "SELECT holder FROM runtime_lease WHERE grp = $1 AND expires_at >= now()",
            &[&group],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// Id of the latest deployment to `node`, if any. Runtimes poll this to pick up new deployments.
    pub async fn latest_deployment(&self, node: &str) -> Result<Option<i64>, ConfigError> {
        let c = self.client.lock().await;
        Ok(
            c.query_one("SELECT max(id) FROM deployment WHERE node = $1", &[&node])
                .await?
                .get(0),
        )
    }

    pub async fn deployments(
        &self,
        node: &str,
        limit: i64,
    ) -> Result<Vec<Deployment>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query("SELECT id, node, deployed_at, deployed_by, plan FROM deployment WHERE node = $1 ORDER BY id DESC LIMIT $2", &[&node, &limit])
            .await?;
        rows.iter()
            .map(|r| {
                Ok(Deployment {
                    id: r.get(0),
                    node: r.get(1),
                    deployed_at: r.get(2),
                    deployed_by: r.get(3),
                    plan: plan_from_json(r.get(4))?,
                })
            })
            .collect()
    }

    /// All versions of one object, newest first.
    pub async fn history(&self, kind: Kind, name: &str) -> Result<Vec<VersionInfo>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT version, deleted, created_at, created_by, comment, details FROM object_version
                  WHERE kind = $1 AND name = $2 ORDER BY created_at DESC, version DESC",
                &[&kind.as_str(), &name],
            )
            .await?;
        rows.iter()
            .map(|r| {
                Ok(VersionInfo {
                    version: parse_version(r.get::<_, &str>(0))?,
                    deleted: r.get(1),
                    created_at: r.get(2),
                    created_by: r.get(3),
                    comment: r.get(4),
                    details: serde_json::from_value(r.get(5)).unwrap_or_default(),
                })
            })
            .collect()
    }

    /// A node reports the full set of objects it runs; replaces the previous report.
    pub async fn report_running(
        &self,
        node: &str,
        objects: &[(Kind, String, Version)],
    ) -> Result<(), ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        let names: Vec<String> = objects
            .iter()
            .map(|o| format!("{}:{}", o.0.as_str(), o.1))
            .collect();
        tx.execute(
            "DELETE FROM runtime_object WHERE node = $1 AND NOT (kind || ':' || name = ANY($2))",
            &[&node, &names],
        )
        .await?;
        for (k, n, v) in objects {
            let ver = v.to_string();
            tx.execute(
                "INSERT INTO runtime_object (node, kind, name, version) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (node, kind, name) DO UPDATE
                   SET version = EXCLUDED.version,
                       since = CASE WHEN runtime_object.version = EXCLUDED.version THEN runtime_object.since ELSE now() END",
                &[&node, &k.as_str(), n, &ver],
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn running(&self, node: &str) -> Result<Vec<RunningObject>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c.query("SELECT kind, name, version, since FROM runtime_object WHERE node = $1 ORDER BY kind, name", &[&node]).await?;
        rows.iter()
            .map(|r| {
                Ok(RunningObject {
                    kind: Kind::parse(r.get(0)),
                    name: r.get(1),
                    version: parse_version(r.get::<_, &str>(2))?,
                    since: r.get(3),
                })
            })
            .collect()
    }
}

/// Nothing to deploy: also no change that the plan does not list.
fn same(deployed: &Model, configured: &Model, p: &DeployPlan) -> bool {
    p.is_empty()
        && deployed.devices == configured.devices
        && deployed.templates == configured.templates
}

fn plan_from_json(j: Json) -> Result<DeployPlan, ConfigError> {
    serde_json::from_value(j).map_err(|e| ConfigError::Corrupt(e.to_string()))
}

fn upsert<T: Clone>(list: &mut Vec<T>, items: &[T], key: impl Fn(&T) -> &String) {
    // Indexed by name: bulk imports upsert thousands of objects at once.
    let mut pos: std::collections::HashMap<String, usize> = list
        .iter()
        .enumerate()
        .map(|(i, x)| (key(x).clone(), i))
        .collect();
    for it in items {
        match pos.get(key(it)) {
            Some(&i) => list[i] = it.clone(),
            None => {
                pos.insert(key(it).clone(), list.len());
                list.push(it.clone());
            }
        }
    }
}

fn model_from_rows(rows: impl Iterator<Item = (String, Json)>) -> Result<Model, ConfigError> {
    let mut m = Model::default();
    for (kind, def) in rows {
        let bad = |e: serde_json::Error| ConfigError::Corrupt(e.to_string());
        match kind.as_str() {
            "template" => m.templates.push(serde_json::from_value(def).map_err(bad)?),
            "instance" => m.instances.push(serde_json::from_value(def).map_err(bad)?),
            "device" => m.devices.push(serde_json::from_value(def).map_err(bad)?),
            _ => {}
        }
    }
    Ok(m)
}

async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_612)", &[])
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
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'config'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('config', $1)",
            &[version],
        )
        .await?;
    }
    priorities::migrate(&tx).await?;
    io::migrate(&tx).await?;
    nodes::migrate(&tx).await?;
    checkout::migrate(&tx).await?;
    tx.commit().await
}
