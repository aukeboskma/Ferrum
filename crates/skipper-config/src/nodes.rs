//! Several nodes on one configuration: which PLC belongs to which node.
//!
//! * `runtime_node`: the nodes; the first one that starts is the default node;
//! * `device_node`: PLCs that belong to another node than the default one. A change here
//!   takes effect with the next deployment, which goes to all nodes together;
//! * `deployment_placement`: the assignment as it was deployed. Deployments without a row
//!   (from before this table, or to a node that is not in the list) give a node everything;
//! * `runtime_server`: the servers of the nodes, so that a screen server finds them;
//! * `script_node`, `script_server`: the same for script servers, which read no PLCs. `chosen`
//!   runs the scripts of all nodes, also from the next deployment on;
//! * `runtime_device`: which node reads a PLC right now. A node takes a PLC only when no
//!   other node has it, so a PLC that moves is never read twice.

use crate::{ConfigError, ConfigStore};
use chrono::{DateTime, Utc};
use serde::Serialize;
use skipper_model::placement::Placement;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio_postgres::Transaction;

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE runtime_node (
        name       text PRIMARY KEY,
        is_default boolean NOT NULL DEFAULT false
    );
    CREATE UNIQUE INDEX runtime_node_default ON runtime_node (is_default) WHERE is_default;
    CREATE TABLE device_node (
        device text PRIMARY KEY,
        node   text NOT NULL REFERENCES runtime_node
    );
    CREATE TABLE deployment_placement (
        deployment_id bigint PRIMARY KEY REFERENCES deployment,
        placement     jsonb NOT NULL
    );
    CREATE TABLE runtime_device (
        device text PRIMARY KEY,
        node   text NOT NULL,
        until  timestamptz NOT NULL
    );
    "#,
    ),
    (
        2,
        r#"
    CREATE TABLE runtime_server (
        node  text NOT NULL REFERENCES runtime_node ON DELETE CASCADE,
        name  text NOT NULL,
        url   text NOT NULL,
        cert  text,
        token text NOT NULL,
        seen  timestamptz NOT NULL,
        PRIMARY KEY (node, name)
    );
    "#,
    ),
    (
        3,
        r#"
    CREATE TABLE script_node (
        name   text PRIMARY KEY,
        chosen boolean NOT NULL DEFAULT false
    );
    CREATE UNIQUE INDEX script_node_chosen ON script_node (chosen) WHERE chosen;
    CREATE TABLE script_server (
        node  text NOT NULL REFERENCES script_node ON DELETE CASCADE,
        name  text NOT NULL,
        url   text NOT NULL,
        cert  text,
        token text NOT NULL,
        seen  timestamptz NOT NULL,
        PRIMARY KEY (node, name)
    );
    "#,
    ),
];

pub(crate) async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'nodes'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('nodes', $1)",
            &[version],
        )
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    pub name: String,
    pub is_default: bool,
    /// Server that is active now; `None` without redundancy or when none is.
    pub active: Option<String>,
    pub deployment: Option<i64>,
    pub deployed_at: Option<DateTime<Utc>>,
}

/// A script server, or a redundant pair of them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScriptNode {
    pub name: String,
    /// It runs the scripts after the next deployment.
    pub chosen: bool,
    pub active: Option<String>,
}

/// How a screen server reaches a server of a node.
#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    pub node: String,
    pub name: String,
    /// `https://192.0.2.10:8443`. Without a host the address that the database sees.
    pub url: String,
    /// The certificate (PEM) it must show with HTTPS.
    pub cert: Option<String>,
    /// Secret of this server. Whoever may read this database may connect.
    pub token: String,
}

/// Which node reads a PLC, for how much longer unless it renews.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Claim {
    pub device: String,
    pub node: String,
}

/// Why an assignment is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Refused {
    UnknownNode { node: String },
    DefaultNode { node: String },
    HasDevices { node: String },
    Active { node: String },
    RunsScripts { node: String },
}

impl ConfigStore {
    /// A node that starts adds itself to the list. Only the first one gets PLCs by itself.
    pub async fn register_node(&self, name: &str) -> Result<(), ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        tx.batch_execute("LOCK TABLE runtime_node IN SHARE ROW EXCLUSIVE MODE")
            .await?;
        tx.execute(
            "INSERT INTO runtime_node (name, is_default)
             VALUES ($1, NOT EXISTS (SELECT 1 FROM runtime_node)) ON CONFLICT DO NOTHING",
            &[&name],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The default node first. The lease group of a redundant pair has the name of its node.
    pub async fn nodes(&self) -> Result<Vec<Node>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT n.name, n.is_default, l.holder, d.id, d.deployed_at
                   FROM runtime_node n
                   LEFT JOIN runtime_lease l ON l.grp = n.name AND l.expires_at >= now()
                   LEFT JOIN LATERAL (SELECT id, deployed_at FROM deployment WHERE node = n.name
                                       ORDER BY id DESC LIMIT 1) d ON true
                  ORDER BY n.is_default DESC, n.name",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Node {
                name: r.get(0),
                is_default: r.get(1),
                active: r.get(2),
                deployment: r.get(3),
                deployed_at: r.get(4),
            })
            .collect())
    }

    /// The assignment for the next deployment; `None` while no node is in the list.
    pub async fn placement(&self) -> Result<Option<Placement>, ConfigError> {
        let c = self.client.lock().await;
        let Some(default) = c
            .query_opt("SELECT name FROM runtime_node WHERE is_default", &[])
            .await?
        else {
            return Ok(None);
        };
        let rows = c
            .query(
                "SELECT d.device, d.node FROM device_node d JOIN runtime_node n ON n.name = d.node
                  WHERE NOT n.is_default",
                &[],
            )
            .await?;
        Ok(Some(Placement {
            default_node: default.get(0),
            devices: rows.iter().map(|r| (r.get(0), r.get(1))).collect(),
            scripts: c
                .query_opt("SELECT name FROM script_node WHERE chosen", &[])
                .await?
                .map(|r| r.get(0)),
        }))
    }

    /// The assignment in the latest deployment to `node`; `None` = this node has everything.
    pub async fn deployed_placement(&self, node: &str) -> Result<Option<Placement>, ConfigError> {
        let c = self.client.lock().await;
        let row = c
            .query_opt(
                "SELECT placement FROM deployment_placement
                  WHERE deployment_id = (SELECT max(id) FROM deployment WHERE node = $1)",
                &[&node],
            )
            .await?;
        row.map(|r| {
            serde_json::from_value(r.get(0)).map_err(|e| ConfigError::Corrupt(e.to_string()))
        })
        .transpose()
    }

    /// Assign PLCs to nodes (all or nothing). A PLC that is not named keeps its node.
    pub async fn assign(
        &self,
        devices: &BTreeMap<String, String>,
    ) -> Result<Result<(), Refused>, ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        for (device, node) in devices {
            let Some(r) = tx
                .query_opt(
                    "SELECT is_default FROM runtime_node WHERE name = $1",
                    &[node],
                )
                .await?
            else {
                return Ok(Err(Refused::UnknownNode { node: node.clone() }));
            };
            tx.execute("DELETE FROM device_node WHERE device = $1", &[device])
                .await?;
            if !r.get::<_, bool>(0) {
                tx.execute(
                    "INSERT INTO device_node (device, node) VALUES ($1, $2)",
                    &[device, node],
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(Ok(()))
    }

    /// Take a node that is no longer used off the list.
    pub async fn remove_node(&self, name: &str) -> Result<Result<(), Refused>, ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        let node = name.to_string();
        if let Some(r) = tx
            .query_opt(
                "SELECT chosen, EXISTS (SELECT 1 FROM runtime_lease WHERE grp = $1 AND expires_at >= now())
                   FROM script_node WHERE name = $1",
                &[&name],
            )
            .await?
        {
            if r.get(0) {
                return Ok(Err(Refused::RunsScripts { node }));
            }
            if r.get(1) {
                return Ok(Err(Refused::Active { node }));
            }
            tx.execute("DELETE FROM script_node WHERE name = $1", &[&name])
                .await?;
            tx.commit().await?;
            return Ok(Ok(()));
        }
        let Some(r) = tx
            .query_opt(
                "SELECT is_default,
                        EXISTS (SELECT 1 FROM device_node WHERE node = $1)
                          OR EXISTS (SELECT 1 FROM runtime_device WHERE node = $1 AND until >= now()),
                        EXISTS (SELECT 1 FROM runtime_lease WHERE grp = $1 AND expires_at >= now())
                   FROM runtime_node WHERE name = $1",
                &[&name],
            )
            .await?
        else {
            return Ok(Err(Refused::UnknownNode { node }));
        };
        if r.get(0) {
            return Ok(Err(Refused::DefaultNode { node }));
        }
        if r.get(1) {
            return Ok(Err(Refused::HasDevices { node }));
        }
        if r.get(2) {
            return Ok(Err(Refused::Active { node }));
        }
        tx.execute("DELETE FROM runtime_node WHERE name = $1", &[&name])
            .await?;
        tx.commit().await?;
        Ok(Ok(()))
    }

    /// `node` reads exactly these PLCs from now on, for at least `ttl`. Returns the ones it
    /// must not read (yet), because another node still has them.
    pub async fn claim_devices(
        &self,
        node: &str,
        devices: &[String],
        ttl: Duration,
    ) -> Result<Vec<Claim>, ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        tx.execute(
            "DELETE FROM runtime_device WHERE node = $1 AND NOT device = ANY($2)",
            &[&node, &devices],
        )
        .await?;
        tx.execute(
            "INSERT INTO runtime_device (device, node, until)
             SELECT d, $1, now() + make_interval(secs => $3) FROM unnest($2::text[]) d ORDER BY d
             ON CONFLICT (device) DO UPDATE SET node = EXCLUDED.node, until = EXCLUDED.until
              WHERE runtime_device.node = EXCLUDED.node OR runtime_device.until < now()",
            &[&node, &devices, &ttl.as_secs_f64()],
        )
        .await?;
        let rows = tx
            .query(
                "SELECT device, node FROM runtime_device WHERE device = ANY($2) AND node <> $1 ORDER BY device",
                &[&node, &devices],
            )
            .await?;
        tx.commit().await?;
        Ok(rows.iter().map(claim).collect())
    }

    /// The address of this server as the database sees it; `None` over a local socket.
    pub async fn own_address(&self) -> Result<Option<std::net::IpAddr>, ConfigError> {
        let c = self.client.lock().await;
        Ok(c.query_one("SELECT inet_client_addr()", &[]).await?.get(0))
    }

    /// A server says that it is there and how to reach it.
    pub async fn register_server(&self, s: &Server) -> Result<(), ConfigError> {
        let c = self.client.lock().await;
        for (servers, nodes) in [
            ("runtime_server", "runtime_node"),
            ("script_server", "script_node"),
        ] {
            c.execute(
                &format!(
                    "INSERT INTO {servers} (node, name, url, cert, token, seen)
                     SELECT $1, $2, $3, $4, $5, now() WHERE EXISTS (SELECT 1 FROM {nodes} WHERE name = $1)
                     ON CONFLICT (node, name) DO UPDATE
                        SET url = EXCLUDED.url, cert = EXCLUDED.cert, token = EXCLUDED.token, seen = now()"
                ),
                &[&s.node, &s.name, &s.url, &s.cert, &s.token],
            )
            .await?;
        }
        Ok(())
    }

    /// A script server that starts adds itself to the list. It runs nothing until it is chosen.
    /// `false`: the name belongs to a node that reads PLCs.
    pub async fn register_script_node(&self, name: &str) -> Result<bool, ConfigError> {
        let c = self.client.lock().await;
        if c.query_opt("SELECT 1 FROM runtime_node WHERE name = $1", &[&name])
            .await?
            .is_some()
        {
            return Ok(false);
        }
        c.execute(
            "INSERT INTO script_node (name) VALUES ($1) ON CONFLICT DO NOTHING",
            &[&name],
        )
        .await?;
        Ok(true)
    }

    pub async fn script_nodes(&self) -> Result<Vec<ScriptNode>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT n.name, n.chosen, l.holder FROM script_node n
                   LEFT JOIN runtime_lease l ON l.grp = n.name AND l.expires_at >= now()
                  ORDER BY n.name",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ScriptNode {
                name: r.get(0),
                chosen: r.get(1),
                active: r.get(2),
            })
            .collect())
    }

    /// Who runs the scripts from the next deployment on; `None`: every node its own.
    pub async fn choose_script_node(
        &self,
        name: Option<&str>,
    ) -> Result<Result<(), Refused>, ConfigError> {
        let mut c = self.client.lock().await;
        let tx = c.transaction().await?;
        tx.execute("UPDATE script_node SET chosen = false WHERE chosen", &[])
            .await?;
        if let Some(n) = name {
            let found = tx
                .execute(
                    "UPDATE script_node SET chosen = true WHERE name = $1",
                    &[&n],
                )
                .await?;
            if found == 0 {
                return Ok(Err(Refused::UnknownNode {
                    node: n.to_string(),
                }));
            }
        }
        tx.commit().await?;
        Ok(Ok(()))
    }

    /// The servers of all nodes that were there in the last day.
    pub async fn servers(&self) -> Result<Vec<Server>, ConfigError> {
        self.servers_of("runtime_server").await
    }

    /// The same for the script servers.
    pub async fn script_servers(&self) -> Result<Vec<Server>, ConfigError> {
        self.servers_of("script_server").await
    }

    async fn servers_of(&self, table: &str) -> Result<Vec<Server>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                &format!(
                    "SELECT node, name, url, cert, token FROM {table}
                      WHERE seen > now() - interval '1 day' ORDER BY node, name"
                ),
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Server {
                node: r.get(0),
                name: r.get(1),
                url: r.get(2),
                cert: r.get(3),
                token: r.get(4),
            })
            .collect())
    }

    /// Which node reads which PLC now.
    pub async fn claims(&self) -> Result<Vec<Claim>, ConfigError> {
        let c = self.client.lock().await;
        let rows = c
            .query(
                "SELECT device, node FROM runtime_device WHERE until >= now() ORDER BY device",
                &[],
            )
            .await?;
        Ok(rows.iter().map(claim).collect())
    }
}

fn claim(r: &tokio_postgres::Row) -> Claim {
    Claim {
        device: r.get(0),
        node: r.get(1),
    }
}
