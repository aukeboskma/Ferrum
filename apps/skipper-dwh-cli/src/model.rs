//! The deployed model from the configuration database, for kinds, units and equipment.
//!
//! With several runtime nodes (each with its own deployment) the models of all named nodes
//! are merged: a template or instance that is on more than one node counts once.

use anyhow::{Context, Result};
use chrono::Utc;
use skipper_config::ConfigStore;
use skipper_dwh::{Loader, ModelSnapshot};
use skipper_model::deploy::Model;
use std::collections::HashSet;
use tracing::info;

pub struct ModelSource {
    store: ConfigStore,
    /// Empty: every node in the configuration database that has a deployment.
    nodes: Vec<String>,
    /// Deployment id per node at the last apply.
    seen: Option<Vec<Option<i64>>>,
}

impl ModelSource {
    pub async fn connect(conn: &str, nodes: &str) -> Result<ModelSource> {
        let store = ConfigStore::connect(conn)
            .await
            .context("connect to configuration database")?;
        let nodes: Vec<String> = nodes
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(String::from)
            .collect();
        Ok(ModelSource {
            store,
            nodes,
            seen: None,
        })
    }

    /// Apply the model when a node has a new deployment since the last call.
    pub async fn refresh(&mut self, loader: &mut Loader) -> Result<()> {
        let mut ids = Vec::new();
        let nodes = if self.nodes.is_empty() {
            let all = self.store.nodes().await?;
            let all: Vec<String> = all
                .into_iter()
                .filter(|n| n.deployment.is_some())
                .map(|n| n.name)
                .collect();
            if all.is_empty() {
                return Ok(());
            }
            all
        } else {
            self.nodes.clone()
        };
        for n in &nodes {
            ids.push(self.store.latest_deployment(n).await?);
        }
        if self.seen.as_ref() == Some(&ids) {
            return Ok(());
        }
        let mut model = Model {
            templates: vec![],
            instances: vec![],
            devices: vec![],
        };
        let (mut t, mut i) = (HashSet::new(), HashSet::new());
        for n in &nodes {
            let m = self.store.deployed(n).await?;
            for x in m.templates {
                if t.insert(x.name.clone()) {
                    model.templates.push(x);
                }
            }
            for x in m.instances {
                if i.insert(x.name.clone()) {
                    model.instances.push(x);
                }
            }
        }
        let snap = ModelSnapshot::from_model(&model).context("resolve the deployed model")?;
        let deployment = ids.iter().flatten().copied().max().unwrap_or(0);
        let rep = loader.apply_model(&snap, deployment, Utc::now()).await?;
        info!(?rep, deployment, "model applied");
        self.seen = Some(ids);
        Ok(())
    }
}
