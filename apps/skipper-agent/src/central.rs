//! The limits set on the page *System*, read from the `skipper_monitor` database once a
//! minute. Without the database the last ones read stay; before that, those of agent.toml.

use skipper_monitor::settings::{self, Limits};
use std::time::{Duration, Instant};
use tokio_postgres::Client;

const EVERY: Duration = Duration::from_secs(60);

pub struct Central {
    conn: String,
    node: String,
    client: Option<Client>,
    read_at: Option<Instant>,
    /// `None` while nobody saved settings and none were read.
    limits: Option<Limits>,
    warned: bool,
}

impl Central {
    pub fn new(conn: &str, node: &str) -> Central {
        Central {
            conn: conn.to_string(),
            node: node.to_string(),
            client: None,
            read_at: None,
            limits: None,
            warned: false,
        }
    }

    pub async fn limits(&mut self) -> Option<Limits> {
        if self.read_at.is_none_or(|t| t.elapsed() >= EVERY) {
            self.read_at = Some(Instant::now());
            match self.read().await {
                Ok(l) => {
                    self.limits = l;
                    self.warned = false;
                }
                Err(e) => {
                    self.client = None;
                    if !std::mem::replace(&mut self.warned, true) {
                        tracing::warn!(error = %e, "limits not read; the last ones stay");
                    }
                }
            }
        }
        self.limits.clone()
    }

    async fn read(&mut self) -> Result<Option<Limits>, tokio_postgres::Error> {
        let c = match self.client.take().filter(|c| !c.is_closed()) {
            Some(c) => c,
            None => {
                let (c, conn) = skipper_pg::connect(&self.conn).await?;
                tokio::spawn(conn);
                c
            }
        };
        let c = self.client.insert(c);
        // The sink makes the tables; until then there is nothing to read.
        let saved = c
            .query_opt(
                "SELECT 1 FROM pg_tables WHERE tablename = 'mon_setting'",
                &[],
            )
            .await?
            .is_some()
            && settings::changed(c).await?.is_some();
        if !saved {
            return Ok(None);
        }
        Ok(Some(settings::load(c).await?.limits_for(&self.node)))
    }
}
