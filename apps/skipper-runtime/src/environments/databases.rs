//! Databases of an environment: make them, and fill the configuration database.

use super::{EnvKind, Meta};
use crate::config::expand_env;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use skipper_config::{Changes, ConfigStore};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tokio_postgres::Client;

/// Tables that belong to one environment and are never copied: logins, what is or was
/// running, and the administration of the schema itself.
const NOT_COPIED: &[&str] = &[
    // Copied together with the accounts, see `fill`.
    "access_role",
    "app_session",
    "app_user",
    // Large, and handed out by the original.
    "client_program",
    // Copied together with the accounts, see `fill`. Who is logged in stays here.
    "directory_setting",
    "directory_user",
    "deployment",
    "deployment_object",
    "deployment_placement",
    "device_node",
    "skipper_schema",
    // A copy must not mail anybody by itself.
    "mail_rule",
    "mail_server",
    // A copy must not publish over the values of the original.
    "mqtt_publish",
    // The certificate that the PLCs know as the original.
    "opcua_identity",
    // Copied together with the accounts, see `fill`.
    "operate_function",
    "operate_right",
    // Messages between the operators of the original.
    "operator_notice",
    "operator_notice_read",
    "runtime_device",
    "runtime_lease",
    "runtime_node",
    "runtime_object",
    "runtime_server",
    // Who is changing what is about the original.
    "object_checkout",
    "script_node",
    "script_server",
];

/// Where the database name stands in a connection string: `dbname=x` or `postgres://../x`.
fn name_range(conn: &str) -> Option<std::ops::Range<usize>> {
    if let Some(at) = conn.find("://") {
        let path = at + 3 + conn[at + 3..].find('/')? + 1;
        let end = conn[path..].find('?').map_or(conn.len(), |i| path + i);
        return (end > path).then_some(path..end);
    }
    let start = conn
        .match_indices("dbname=")
        .map(|(i, _)| i)
        .find(|i| *i == 0 || conn[..*i].ends_with(char::is_whitespace))?
        + "dbname=".len();
    let len = conn[start..]
        .find(char::is_whitespace)
        .unwrap_or(conn.len() - start);
    (len > 0).then_some(start..start + len)
}

/// Name of the database in a connection string.
pub fn name(conn: &str) -> Option<String> {
    name_range(conn).map(|r| conn[r].to_string())
}

/// The same connection, to the database of environment `id`.
pub fn for_env(conn: &str, id: &str) -> Result<String> {
    let r = name_range(conn).context("the connection string has no dbname")?;
    let db = &conn[r.clone()];
    if !db
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!("database name `{db}`: only letters, digits, - and _ can be used with environments");
    }
    let new = format!("{db}_{id}");
    if new.len() > 63 {
        bail!("database name `{new}` is too long");
    }
    Ok(format!("{}{new}{}", &conn[..r.start], &conn[r.end..]))
}

async fn connect(conn: &str) -> Result<Client> {
    let c = expand_env(conn)?;
    Ok(skipper_historian::connect(&c).await?)
}

/// A database server on which the role cannot make databases yet, or that gives no answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missing {
    /// Name of the server, or else its address; `None`: this server itself.
    pub server: Option<String>,
    pub databases: Vec<String>,
    /// The command to give there; `None` when it does not answer.
    pub sql: Option<String>,
}

/// Every server behind `conns` where environments cannot be made yet. They can be different
/// ones: the history often has its own.
pub async fn missing_rights(conns: &[&str], names: &BTreeMap<String, String>) -> Vec<Missing> {
    let mut out: Vec<Missing> = Vec::new();
    for conn in conns {
        let ask = tokio::time::timeout(Duration::from_secs(5), server_right(conn));
        let (address, port, sql) = match ask.await {
            Ok(Ok(r)) if r.allowed => continue,
            Ok(Ok(r)) => (r.address, r.port, Some(r.sql)),
            failed => {
                let error = match failed {
                    Ok(Err(e)) => format!("{e:#}"),
                    _ => "no answer".into(),
                };
                tracing::warn!(database = ?name(conn), %error, "environments: cannot check the rights");
                (host(conn), String::new(), None)
            }
        };
        let server = address.map(|a| match names.get(&a) {
            Some(n) if *n != a => format!("{n} ({a}{port})"),
            _ => a + &port,
        });
        let database = name(conn).unwrap_or_default();
        match (out.iter_mut()).find(|m| m.server == server && m.sql == sql) {
            Some(m) => m.databases.push(database),
            None => out.push(Missing {
                server,
                databases: vec![database],
                sql,
            }),
        }
    }
    out
}

struct ServerRight {
    /// `None`: this server.
    address: Option<String>,
    /// `:5433`; empty for the usual one.
    port: String,
    /// The role can make databases.
    allowed: bool,
    /// The command that lets it.
    sql: String,
}

async fn server_right(conn: &str) -> Result<ServerRight> {
    let row = connect(conn)
        .await?
        .query_one(
            "SELECT host(inet_server_addr()), rolcreatedb OR rolsuper,
                    format('ALTER ROLE %I CREATEDB', rolname), inet_server_port()
               FROM pg_roles WHERE rolname = current_user",
            &[],
        )
        .await?;
    let address: Option<String> = row.get(0);
    let port: Option<i32> = row.get(3);
    Ok(ServerRight {
        address: address.filter(|a| !local(a)),
        port: port
            .filter(|p| *p != 5432)
            .map_or_else(String::new, |p| format!(":{p}")),
        allowed: row.get(1),
        sql: row.get(2),
    })
}

fn local(address: &str) -> bool {
    address == "localhost"
        || address.starts_with('/')
        || address
            .parse::<std::net::IpAddr>()
            .is_ok_and(|a| a.is_loopback())
}

/// The host as it stands in the connection string.
fn host(conn: &str) -> Option<String> {
    let h = match conn.split_once("://") {
        Some((_, rest)) => {
            let server = rest.split(['/', '?']).next()?;
            server.rsplit('@').next()?.split(':').next()?
        }
        None => conn
            .split_whitespace()
            .find_map(|w| w.strip_prefix("host="))?,
    };
    (!h.is_empty() && !local(h)).then(|| h.to_string())
}

/// Whether any database of environment `id` exists.
pub async fn exist(conns: &[&str], id: &str) -> Result<bool> {
    for conn in conns {
        let db = name(&for_env(conn, id)?);
        let c = connect(conn).await?;
        if c.query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&db])
            .await?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Make the databases of environment `id`; `made` gets what was made (where, and
/// the name), also on an error.
pub async fn create(conns: &[&str], id: &str, made: &mut Vec<(String, String)>) -> Result<()> {
    for conn in conns {
        let db = name(&for_env(conn, id)?).context("no database name")?;
        // Plain letters, digits, - and _ (checked in `for_env`), so quoting is enough.
        connect(conn)
            .await?
            .batch_execute(&format!("CREATE DATABASE \"{db}\" TEMPLATE template0"))
            .await
            .with_context(|| format!("make database {db}"))?;
        made.push((conn.to_string(), db));
    }
    Ok(())
}

/// Drop databases that [`create`] just made for an environment that failed.
pub async fn drop_new(made: &[(String, String)]) {
    for (conn, db) in made {
        let Ok(c) = connect(conn).await else { continue };
        if let Err(e) = c
            .batch_execute(&format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)"))
            .await
        {
            tracing::warn!(database = %db, error = %e, "cannot drop the database of a failed environment");
        }
    }
}

/// Fill a new configuration database from that of another environment: always the
/// accounts, and with `copy` everything an engineer made. Returns codes of remarks for
/// the screen (`envs.note.<code>`).
pub async fn fill(
    from: &str,
    to: &str,
    copy: bool,
    meta: &Meta,
    user: &str,
) -> Result<Vec<String>> {
    let store = ConfigStore::connect(&expand_env(to)?).await?;
    let mut src = connect(from).await?;
    let mut dst = connect(to).await?;
    for c in [&mut src, &mut dst] {
        crate::alarms::classes::migrate(c).await?;
        crate::alarms::shelving::migrate(c).await?;
        crate::directory::migrate(c).await?;
        crate::users::migrate(c).await?;
        crate::hmi::migrate(c).await?;
        crate::hmi_object::migrate(c).await?;
        crate::ide::migrate(c).await?;
        crate::recipes::migrate(c).await?;
        crate::rights::migrate(c).await?;
        crate::stations::migrate(c).await?;
        crate::steptext::migrate(c).await?;
        crate::theme::migrate(c).await?;
        crate::trendlib::migrate_sets(c).await?;
    }
    let src = src
        .build_transaction()
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await?;
    let dst = dst.transaction().await?;
    copy_table(&src, &dst, "app_user").await?;
    copy_table(&src, &dst, "directory_setting").await?;
    // Without these somebody could do more in the new environment than in this one.
    copy_table(&src, &dst, "access_role").await?;
    copy_table(&src, &dst, "operate_right").await?;
    copy_table(&src, &dst, "operate_function").await?;
    let mut notes = Vec::new();
    if copy {
        for t in tables(&src, &dst).await? {
            copy_table(&src, &dst, &t).await?;
        }
    }
    dst.commit().await?;
    if !copy {
        return Ok(notes);
    }
    let model = store.configured().await?;
    if meta.kind == EnvKind::Simulation {
        // Safe: this environment only knows simulated PLCs. So it can run right away.
        if !model.instances.is_empty() {
            let comment = format!("Environment {}", meta.name);
            if let Err(e) = store.deploy(&meta.id, user, Some(&comment), false).await {
                tracing::warn!(environment = %meta.id, error = %e, "copy cannot be deployed");
                notes.push("not_deployed".into());
            }
        }
    } else {
        // Two environments on one PLC: only when an engineer says so.
        let devices: Vec<_> = model
            .devices
            .into_iter()
            .filter(|d| d.enabled)
            .map(|mut d| {
                d.enabled = false;
                d
            })
            .collect();
        if !devices.is_empty() {
            let changes = Changes {
                devices,
                ..Default::default()
            };
            store
                .save(&changes, user, Some("Environment copied: PLCs off"))
                .await?;
            notes.push("devices_off".into());
        }
    }
    Ok(notes)
}

type Tx<'a> = tokio_postgres::Transaction<'a>;

/// Tables to copy, those that others refer to first.
async fn tables(src: &Tx<'_>, dst: &Tx<'_>) -> Result<Vec<String>> {
    const TABLES: &str = "SELECT c.relname::text FROM pg_class c
          WHERE c.relnamespace = 'public'::regnamespace AND c.relkind IN ('r', 'p')
            AND NOT c.relispartition";
    let set = |rows: Vec<tokio_postgres::Row>| -> BTreeSet<String> {
        rows.iter().map(|r| r.get(0)).collect()
    };
    let have = set(dst.query(TABLES, &[]).await?);
    let mut todo = set(src.query(TABLES, &[]).await?);
    todo.retain(|t| !NOT_COPIED.contains(&t.as_str()));
    if let Some(t) = todo.iter().find(|t| !have.contains(*t)) {
        // Better no copy than one that silently misses something.
        bail!("table `{t}` of the configuration database cannot be copied");
    }
    let mut needs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in dst
        .query(
            "SELECT conrelid::regclass::text, confrelid::regclass::text FROM pg_constraint
              WHERE contype = 'f' AND conrelid <> confrelid",
            &[],
        )
        .await?
    {
        needs.entry(r.get(0)).or_default().insert(r.get(1));
    }
    let mut out = Vec::new();
    while !todo.is_empty() {
        let Some(next) = todo
            .iter()
            .find(|t| {
                needs
                    .get(*t)
                    .is_none_or(|n| n.iter().all(|x| !todo.contains(x)))
            })
            .cloned()
        else {
            bail!("tables of the configuration database refer to each other in a circle");
        };
        todo.remove(&next);
        out.push(next);
    }
    Ok(out)
}

/// Copy all rows of a table (both databases have the same migrations).
async fn copy_table(src: &Tx<'_>, dst: &Tx<'_>, table: &str) -> Result<()> {
    let ident: String = dst
        .query_one("SELECT quote_ident($1)", &[&table])
        .await?
        .get(0);
    let columns: Vec<String> = dst
        .query(
            "SELECT quote_ident(attname) FROM pg_attribute
              WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped
                AND attgenerated = '' ORDER BY attnum",
            &[&ident],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let list = columns.join(", ");
    let insert = format!(
        "INSERT INTO {ident} ({list}) OVERRIDING SYSTEM VALUE
         SELECT {list} FROM jsonb_populate_recordset(NULL::{ident}, $1)"
    );
    let read = src
        .prepare(&format!("SELECT to_jsonb(t) FROM {ident} t"))
        .await?;
    let portal = src.bind(&read, &[]).await?;
    loop {
        let rows = src.query_portal(&portal, 500).await?;
        if rows.is_empty() {
            break;
        }
        let rows: Vec<Value> = rows.iter().map(|r| r.get(0)).collect();
        dst.execute(&insert, &[&Value::Array(rows)])
            .await
            .with_context(|| format!("copy table {table}"))?;
    }
    // New rows must not get a number that a copied row already has.
    for r in dst
        .query(
            "SELECT format('SELECT setval(%L, max(%I)) FROM %s HAVING max(%I) IS NOT NULL',
                           pg_get_serial_sequence($1, attname), attname, $1, attname)
               FROM pg_attribute
              WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped
                AND pg_get_serial_sequence($1, attname) IS NOT NULL",
            &[&ident],
        )
        .await?
    {
        dst.batch_execute(r.get(0)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_config::io::IoChanges;
    use skipper_core::DataType;
    use skipper_model::io::IoPoint;
    use skipper_model::{Attribute, Device, DeviceKind, EquipmentLevel, Instance, Template};

    #[test]
    fn hosts() {
        let h = |c: &str| host(c);
        assert_eq!(h("host=192.0.2.4 dbname=x").as_deref(), Some("192.0.2.4"));
        let url = "postgres://u:${PW}@db.example:5432/x?sslmode=require";
        assert_eq!(h(url).as_deref(), Some("db.example"));
        for here in [
            "host=127.0.0.1 dbname=x",
            "host=/run/postgresql",
            "dbname=x",
        ] {
            assert_eq!(h(here), None, "{here}");
        }
    }

    #[test]
    fn database_names() {
        let c = "host=h password=dbname=x dbname=skipper_config user=u";
        assert_eq!(name(c).as_deref(), Some("skipper_config"));
        assert_eq!(
            for_env(c, "sim").ok().as_deref(),
            Some("host=h password=dbname=x dbname=skipper_config_sim user=u")
        );
        assert_eq!(
            for_env("postgres://u:${P}@h:5432/cfg?sslmode=disable", "sim")
                .ok()
                .as_deref(),
            Some("postgres://u:${P}@h:5432/cfg_sim?sslmode=disable")
        );
        assert!(for_env("host=h", "sim").is_err());
        assert!(for_env("dbname='a b'", "sim").is_err());
    }

    /// Needs SKIPPER_TEST_PG with a role that may make databases; skipped otherwise.
    #[tokio::test]
    async fn copy_is_complete_and_separate() -> Result<()> {
        let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
            return Ok(());
        };
        let run = format!("envtest{}", std::process::id());
        let mut made = Vec::new();
        let result = async {
            create(&[&base], &run, &mut made).await?;
            let from = for_env(&base, &run)?;
            let store = ConfigStore::connect(&from).await?;
            let changes = Changes {
                templates: vec![Template::new("Tank", EquipmentLevel::Unit)
                    .attr(Attribute::new("PV", DataType::Real).io("@{name}.PV"))],
                devices: vec![Device {
                    name: "PLC1".into(),
                    kind: DeviceKind::S7 {
                        address: "10.0.0.1".into(),
                        rack: 0,
                        slot: 2,
                        pdu_size: None,
                    },
                    scan_groups: [("default".to_string(), 1000)].into(),
                    enabled: true,
                }],
                instances: vec![Instance::new("TA1", "Tank").on_device("PLC1")],
                io: IoChanges {
                    upsert: vec![IoPoint {
                        name: "TA1.PV".into(),
                        device: "PLC1".into(),
                        address: "DB1.DBD0".into(),
                        data_type: DataType::Real,
                        description: String::new(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            };
            store.save(&changes, "eng", None).await?;
            store.deploy("demo", "eng", None, false).await?;
            // Tables that a page makes when it is first opened.
            let mut c = connect(&from).await?;
            crate::stations::migrate(&mut c).await?;
            crate::recipes::migrate(&mut c).await?;
            crate::theme::migrate(&mut c).await?;
            c.batch_execute(
                "INSERT INTO workstation (name) VALUES ('PC1');
                 INSERT INTO client_program VALUES (true, '1', 'x', 1, 'x', 'eng', now())",
            )
            .await?;

            for (kind, suffix) in [(EnvKind::Simulation, "s"), (EnvKind::Test, "t")] {
                let id = format!("{run}_{suffix}");
                create(&[&base], &id, &mut made).await?;
                let to = for_env(&base, &id)?;
                let meta = Meta {
                    id: id.clone(),
                    name: "Copy".into(),
                    kind,
                    port: 1,
                    enabled: true,
                    created_by: "eng".into(),
                    created_at: chrono::Utc::now(),
                };
                let notes = fill(&from, &to, true, &meta, "eng").await?;
                let copy = ConfigStore::connect(&to).await?;
                let m = copy.configured().await?;
                assert_eq!(m.instances.len(), 1);
                assert_eq!(copy.io_points().await?, store.io_points().await?);
                assert_eq!(copy.io_points().await?.len(), 1);
                let count = "SELECT (SELECT count(*) FROM workstation),
                                    (SELECT count(*) FROM client_program)";
                let r = connect(&to).await?.query_one(count, &[]).await?;
                assert_eq!((r.get(0), r.get(1)), (1i64, 0i64));
                assert!(copy.latest_deployment("demo").await?.is_none());
                if kind == EnvKind::Simulation {
                    // Runs at once; the PLC keeps its settings, the runtime redirects it.
                    assert!(notes.is_empty(), "{notes:?}");
                    assert!(copy.latest_deployment(&id).await?.is_some());
                } else {
                    assert_eq!(notes, ["devices_off"]);
                    assert!(m.devices.iter().all(|d| !d.enabled));
                    assert!(copy.latest_deployment(&id).await?.is_none());
                }
                // A change in the copy stays there.
                let del = Changes {
                    delete_instances: vec!["TA1".into()],
                    ..Default::default()
                };
                copy.save(&del, "eng", None).await?;
                assert_eq!(store.configured().await?.instances.len(), 1);
            }
            Ok(())
        }
        .await;
        drop_new(&made).await;
        result
    }
}
