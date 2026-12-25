//! `skipper-runtime --add-demo-users`: an account for every role, to try the demo plant with.
//!
//! The password of each is its name, so these accounts are for simulated PLCs only.
//! `skipper-node` decides that: it knows which PLCs belong to the demo. A name that exists stays
//! as it is, with its own password and role.

use crate::auth::{hash_password, Role};
use crate::config::{expand_env, Config};
use anyhow::{Context, Result};
use serde_json::json;
use skipper_audit::{AuditEvent, AuditLog, Category};
use tokio_postgres::Client;

const BY: &str = "skipper-fleet";
const FULL_NAME: &str = "Demo";
const USERS: &[(&str, Role)] = &[
    ("kijker", Role::Viewer),
    ("operator", Role::Operator),
    ("onderhoud", Role::Maintenance),
    ("teamleider", Role::Supervisor),
    ("engineer", Role::Engineer),
];

/// Somebody of one department: operates the intake and looks at the rest of the plant.
const DEPARTMENT: &str = "ontvangst";
const DEPARTMENT_ROLE: &str = "Operator ontvangst";
const DEPARTMENT_AREA: &str = "Intake";

pub async fn run(cfg: &Config) -> Result<()> {
    let conn = &cfg
        .config_db
        .as_ref()
        .context("there is no [config_db] in the configuration")?
        .conn;
    let mut c = skipper_historian::connect(&expand_env(conn)?).await?;
    crate::users::migrate(&mut c).await?;
    crate::rights::migrate(&mut c).await?;
    let file: Vec<&str> = cfg
        .api
        .iter()
        .flat_map(|a| &a.users)
        .map(|u| u.name.as_str())
        .collect();
    let new = add(&c, &file).await?;
    if let (Some(a), false) = (&cfg.audit, new.is_empty()) {
        let log = AuditLog::connect(&expand_env(&a.conn)?).await?;
        for (name, role) in &new {
            let e = AuditEvent::new(Category::Security, "user_created", BY)
                .object(*name)
                .change(None, Some(json!({ "full_name": FULL_NAME, "role": role })))
                .comment("--add-demo-users");
            log.record(&e).await?;
        }
    }
    println!("{} of {} demo users added", new.len(), USERS.len() + 1);
    Ok(())
}

/// Adds the accounts whose name is not in use, in the database or in the configuration file.
async fn add(c: &Client, file: &[&str]) -> Result<Vec<(&'static str, Role)>> {
    let mut new = Vec::new();
    for (name, role) in USERS.iter().filter(|(n, _)| !file.contains(n)) {
        let hash = hash_password(name).map_err(anyhow::Error::msg)?;
        let added = c
            .execute(
                "INSERT INTO app_user (name, full_name, password_hash, role, created_by, changed_by)
                 VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT (name) DO NOTHING",
                &[name, &FULL_NAME, &hash, &role.as_str(), &BY],
            )
            .await?;
        if added == 1 {
            new.push((*name, *role));
        }
    }
    if !file.contains(&DEPARTMENT) && add_department(c).await? {
        new.push((DEPARTMENT, Role::Operator));
    }
    Ok(new)
}

async fn add_department(c: &Client) -> Result<bool> {
    let base = Role::Operator.as_str();
    let areas = json!({ DEPARTMENT_AREA: "operate" });
    let hash = hash_password(DEPARTMENT).map_err(anyhow::Error::msg)?;
    // Only together: a role that was deleted does not come back while the account is there.
    let added = c
        .execute(
            "WITH u AS (
                INSERT INTO app_user (name, full_name, password_hash, role, custom_role, created_by, changed_by)
                VALUES ($1, $2, $3, $4, $5, $6, $6) ON CONFLICT (name) DO NOTHING RETURNING name
             ), r AS (
                INSERT INTO access_role (name, base, elsewhere, areas, changed_by)
                SELECT $5, $4, 'view', $7, $6 FROM u ON CONFLICT (name) DO NOTHING
             ) SELECT name FROM u",
            &[&DEPARTMENT, &FULL_NAME, &hash, &base, &DEPARTMENT_ROLE, &BY, &areas],
        )
        .await?;
    Ok(added == 1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::auth::Authenticator;

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn existing_accounts_stay() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("demo_users_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        crate::users::migrate(&mut c).await.unwrap();
        crate::rights::migrate(&mut c).await.unwrap();
        c.batch_execute(
            "INSERT INTO app_user (name, password_hash, role, created_by, changed_by)
             VALUES ('operator', 'own', 'viewer', 'x', 'x')",
        )
        .await
        .unwrap();
        let new = add(&c, &["engineer"]).await.unwrap();
        assert_eq!(
            new,
            [
                ("kijker", Role::Viewer),
                ("onderhoud", Role::Maintenance),
                ("teamleider", Role::Supervisor),
                ("ontvangst", Role::Operator)
            ]
        );
        assert!(add(&c, &["engineer"]).await.unwrap().is_empty());
        let users = crate::users::load_enabled(&c).await.unwrap();
        let own = users.iter().find(|u| u.name == "operator").unwrap();
        assert_eq!(
            (own.role, own.password_hash.as_str()),
            (Role::Viewer, "own")
        );
        let own = users.iter().find(|u| u.name == DEPARTMENT).unwrap();
        assert_eq!(own.custom_role.as_deref(), Some(DEPARTMENT_ROLE));
        let base = crate::roles::base_of(&c, DEPARTMENT_ROLE).await.unwrap();
        assert_eq!(base, Some(Role::Operator));
        let auth = Authenticator::new(Vec::new());
        auth.set_db_users(users);
        assert_eq!(
            auth.verify("teamleider", "teamleider"),
            Some(Role::Supervisor)
        );
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
