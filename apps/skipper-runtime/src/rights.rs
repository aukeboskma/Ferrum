//! Rights per function: who may operate what.
//!
//! | Route                   | Role     | What                                               |
//! |-------------------------|----------|----------------------------------------------------|
//! | `GET /rights`           | engineer | Screen: functions against roles and users          |
//! | `GET /api/rights`       | engineer | Functions, role settings, exceptions, confirmations |
//! | `POST /api/rights/save` | engineer | Change them; every change is audited               |
//! | `GET /api/rights/me`    | viewer   | What the logged-in user may do, for the screens    |
//!
//! A function is a name such as `valve.operate`. The template gives an attribute its
//! function ([`skipper_model::Operate`]); here it is decided who has it: a setting per role,
//! and exceptions per user that win from the role. A viewer never has a function; the other roles
//! start with the functions below. Next to
//! that, a function can have a minimum confirmation for every command that uses it.
//!
//! The tables live in the configuration database (`rights` in `skipper_schema`). Every node
//! reloads them every [`crate::users::REFRESH`]. Until they have been read once nobody may
//! operate: better no command than one from somebody who lost the right.

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::roles::Rule;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_model::operate::{valid_function, DEFAULT_FUNCTION, PARAMETER_FUNCTION};
use skipper_model::Confirm;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};
use tokio_postgres::Client;
use tracing::warn;

type St = Arc<ApiState>;

/// Functions that always exist; templates can add their own.
const BUILT_IN: &[&str] = &[
    "valve.operate",
    "motor.operate",
    "light.operate",
    "mode.manual",
    "mode.service",
    "fault.reset",
    "phase.command",
    skipper_model::procedure::FUNCTION,
    "xfer.command",
    DEFAULT_FUNCTION,
    PARAMETER_FUNCTION,
    "alarm.ack",
    "alarm.shelve",
    "notice.write",
    "package.edit",
    "package.approve",
    "package.test",
    "recipe.edit",
    "recipe.approve",
    "recipe.download",
];

/// Functions that an operator does not have until an engineer gives them.
const NOT_OPERATOR: &[&str] = &[
    "mode.service",
    PARAMETER_FUNCTION,
    "notice.write",
    "package.edit",
    "package.approve",
    "package.test",
    "recipe.edit",
    "recipe.approve",
    "recipe.download",
];

/// What a supervisor has on top of the functions of an operator.
const SUPERVISOR: &[&str] = &[
    PARAMETER_FUNCTION,
    "notice.write",
    "recipe.edit",
    "recipe.approve",
    "recipe.download",
];

/// All that maintenance has: devices, not the process. So a function that a template adds is not
/// among them.
const MAINTENANCE: &[&str] = &[
    "valve.operate",
    "motor.operate",
    "light.operate",
    "mode.manual",
    "mode.service",
    "fault.reset",
    "alarm.ack",
    "alarm.shelve",
];

/// Whether a role has a function as long as nobody changed it.
fn by_default(role: Role, function: &str) -> bool {
    let operator = !NOT_OPERATOR.contains(&function);
    match role {
        Role::Viewer => false,
        Role::Operator => operator,
        Role::Maintenance => MAINTENANCE.contains(&function),
        Role::Supervisor => operator || SUPERVISOR.contains(&function),
        Role::Engineer => true,
    }
}

const SCHEMA: &str = r#"
    CREATE TABLE operate_right (
        principal_kind text NOT NULL CHECK (principal_kind IN ('role', 'user')),
        principal      text NOT NULL,
        function       text NOT NULL,
        allowed        boolean NOT NULL,
        changed_at     timestamptz NOT NULL DEFAULT now(),
        changed_by     text NOT NULL,
        PRIMARY KEY (principal_kind, principal, function)
    );
    COMMENT ON TABLE operate_right IS 'Who may operate which function: per role, with exceptions per user';
    CREATE TABLE operate_function (
        function   text PRIMARY KEY,
        confirm    text NOT NULL CHECK (confirm IN ('none', 'confirm', 'password', 'second')),
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE operate_function IS 'Minimum confirmation for every command of a function';
"#;

const MIGRATIONS: &[(i32, &str)] = &[(1, SCHEMA), (2, crate::roles::SCHEMA)];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(client, "rights", 7_202_617, MIGRATIONS).await
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Table {
    roles: BTreeMap<(Role, String), bool>,
    /// The same for the roles of [`crate::roles`]: role, then function.
    custom: BTreeMap<String, BTreeMap<String, bool>>,
    /// What the roles may see and operate where, by the name of the role.
    rules: BTreeMap<String, Arc<Rule>>,
    /// User, then function.
    users: BTreeMap<String, BTreeMap<String, bool>>,
    confirm: BTreeMap<String, Confirm>,
}

impl Table {
    fn role(&self, role: Role, function: &str) -> bool {
        match role {
            Role::Viewer => false,
            _ => self
                .roles
                .get(&(role, function.to_string()))
                .copied()
                .unwrap_or_else(|| by_default(role, function)),
        }
    }

    /// `custom`: the role of the user on `/roles`, where `role` is only the base of.
    fn allowed(&self, user: &str, role: Role, custom: Option<&str>, function: &str) -> bool {
        let of_role = || {
            let own = custom.and_then(|c| self.custom.get(c)?.get(function));
            own.copied().unwrap_or_else(|| self.role(role, function))
        };
        role >= Role::Operator
            && self
                .users
                .get(user)
                .and_then(|f| f.get(function))
                .copied()
                .unwrap_or_else(of_role)
    }
}

/// The rights as this node knows them. `None` until they have been read.
pub struct Rights(RwLock<Option<Table>>);

impl Rights {
    /// `stored`: whether there is a configuration database to read them from. Without one
    /// the defaults count.
    pub fn new(stored: bool) -> Rights {
        Rights(RwLock::new((!stored).then(Table::default)))
    }

    pub fn allowed(&self, user: &str, role: Role, custom: Option<&str>, function: &str) -> bool {
        self.0.read().is_ok_and(|t| {
            t.as_ref()
                .is_some_and(|t| t.allowed(user, role, custom, function))
        })
    }

    /// What the role `name` may see and operate where; `None`: nothing was set.
    pub fn rule(&self, name: &str) -> Option<Arc<Rule>> {
        self.0.read().ok()?.as_ref()?.rules.get(name).cloned()
    }

    /// Minimum confirmation for commands of `function`.
    pub fn confirm(&self, function: &str) -> Confirm {
        self.0
            .read()
            .ok()
            .and_then(|t| t.as_ref()?.confirm.get(function).copied())
            .unwrap_or_default()
    }

    fn set(&self, t: Table) {
        if let Ok(mut cur) = self.0.write() {
            *cur = Some(t);
        }
    }

    fn table(&self) -> Table {
        self.0
            .read()
            .ok()
            .and_then(|t| t.clone())
            .unwrap_or_default()
    }
}

/// Whether `user` may use `function` (see the module). Where in the plant: [`crate::roles`].
pub fn allowed(st: &ApiState, user: &str, role: Role, function: &str) -> bool {
    let custom = st.auth.custom_role(user);
    st.rights.allowed(user, role, custom.as_deref(), function)
}

async fn read(c: &Client) -> Result<Table, tokio_postgres::Error> {
    let mut t = Table::default();
    for r in c
        .query(
            "SELECT principal_kind, principal, function, allowed FROM operate_right",
            &[],
        )
        .await?
    {
        let (kind, who, function, allowed): (&str, String, String, bool) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        if kind == "user" {
            t.users.entry(who).or_default().insert(function, allowed);
        } else if let Some(role) = Role::parse(&who) {
            t.roles.insert((role, function), allowed);
        } else {
            t.custom.entry(who).or_default().insert(function, allowed);
        }
    }
    for r in crate::roles::read(c).await? {
        t.rules.insert(r.name.clone(), Arc::new(r));
    }
    for r in c
        .query("SELECT function, confirm FROM operate_function", &[])
        .await?
    {
        // An unknown level comes from a newer version: take the strictest.
        let level = Confirm::parse(r.get(1)).unwrap_or(Confirm::Second);
        t.confirm.insert(r.get(0), level);
    }
    Ok(t)
}

async fn connect(st: &ApiState) -> Result<Client, String> {
    let Some(conn) = &st.config_conn else {
        return Err("no configuration database ([config_db]) configured".into());
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| e.to_string())?;
    migrate(&mut c).await.map_err(|e| e.to_string())?;
    Ok(c)
}

/// Read the rights now and every [`crate::users::REFRESH`].
pub fn spawn_refresh(st: St) {
    if st.config_conn.is_none() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(crate::users::REFRESH);
        let mut client: Option<Client> = None;
        let mut warned = false;
        loop {
            tick.tick().await;
            if client.as_ref().is_none_or(|c| c.is_closed()) {
                client = connect(&st).await.ok();
            }
            let result = match &client {
                Some(c) => read(c).await.map_err(|e| e.to_string()),
                None => Err("configuration database unavailable".into()),
            };
            match result {
                Ok(t) => {
                    st.rights.set(t);
                    warned = false;
                }
                Err(e) => {
                    client = None;
                    if !warned {
                        warn!(error = %e, "rights not read; the last known ones stay in force");
                        warned = true;
                    }
                }
            }
        }
    });
}

/// Read the rights again after a change on this node.
pub async fn reload(st: &ApiState, c: &Client) -> Result<(), tokio_postgres::Error> {
    st.rights.set(read(c).await?);
    Ok(())
}

/// Drop the exceptions of a deleted user, so that a new account with the same name does
/// not inherit them.
pub async fn forget_user(st: &ApiState, name: &str) -> Result<(), String> {
    let c = connect(st).await?;
    c.execute(
        "DELETE FROM operate_right WHERE principal_kind = 'user' AND principal = $1",
        &[&name],
    )
    .await
    .map_err(|e| e.to_string())?;
    st.rights.set(read(&c).await.map_err(|e| e.to_string())?);
    Ok(())
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/rights", get(page))
        .route("/api/rights", get(overview))
        .route("/api/rights/save", post(save))
        .route("/api/rights/me", get(me))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/rights.html")).into_response()
}

/// Every known function with the number of tags that use it.
fn functions(st: &ApiState, t: &Table) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BUILT_IN.iter().map(|f| (f.to_string(), 0)).collect();
    if let Ok(tags) = st.live.tags.read() {
        for f in tags.values().filter_map(|i| i.function()) {
            *out.entry(f.to_string()).or_default() += 1;
        }
    }
    for p in st.live.procedures.all() {
        *out.entry(p.run.function.clone()).or_default() += 1;
    }
    let named = t
        .roles
        .keys()
        .map(|(_, f)| f)
        .chain(t.users.values().flat_map(BTreeMap::keys))
        .chain(t.custom.values().flat_map(BTreeMap::keys))
        .chain(t.confirm.keys());
    for f in named {
        out.entry(f.clone()).or_default();
    }
    out
}

async fn overview(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let mut users: BTreeMap<String, Role> = st.auth.all_users().into_iter().collect();
    let t = match &st.config_conn {
        None => st.rights.table(),
        Some(_) => {
            let c = match connect(&st).await {
                Ok(c) => c,
                Err(e) => return (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
            };
            match read(&c).await {
                Ok(t) => t,
                Err(e) => {
                    return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
                }
            }
        }
    };
    users.retain(|_, r| *r >= Role::Operator);
    let list: Vec<_> = functions(&st, &t)
        .into_iter()
        .map(|(name, tags)| {
            json!({
                "name": name,
                "tags": tags,
                "confirm": t.confirm.get(&name).copied().unwrap_or_default(),
                "operator": t.role(Role::Operator, &name),
                "maintenance": t.role(Role::Maintenance, &name),
                "supervisor": t.role(Role::Supervisor, &name),
                "engineer": t.role(Role::Engineer, &name),
            })
        })
        .collect();
    Json(json!({
        "functions": list,
        "users": users.iter().map(|(n, r)| json!({ "name": n, "role": r, "custom_role": st.auth.custom_role(n) })).collect::<Vec<_>>(),
        "exceptions": t.users,
        "custom_roles": t.rules.values().filter(|r| r.is_custom() && r.base >= Role::Operator)
            .map(|r| json!({ "name": r.name, "base": r.base })).collect::<Vec<_>>(),
        "role_exceptions": t.custom,
        "simulation": st.live.simulation,
        "editable": st.config_conn.is_some(),
    }))
    .into_response()
}

async fn me(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let Some((user, role)) = identify(&st, &headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let list: BTreeMap<String, serde_json::Value> = functions(&st, &st.rights.table())
        .into_keys()
        .map(|f| {
            let v = json!({
                "allowed": allowed(&st, &user, role, &f),
                "confirm": st.rights.confirm(&f),
            });
            (f, v)
        })
        .collect();
    Json(json!({ "user": user, "simulation": st.live.simulation, "functions": list }))
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveReq {
    #[serde(default)]
    rights: Vec<RightChange>,
    #[serde(default)]
    confirm: Vec<ConfirmChange>,
    #[serde(default)]
    comment: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RightChange {
    /// Any role but `viewer`, also one from [`crate::roles`]; or `user`.
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    user: Option<String>,
    function: String,
    /// `null`: back to the default of the role.
    allowed: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmChange {
    function: String,
    confirm: Confirm,
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let names: BTreeSet<&str> = req
        .rights
        .iter()
        .map(|r| r.function.as_str())
        .chain(req.confirm.iter().map(|c| c.function.as_str()))
        .collect();
    if let Some(bad) = names.iter().find(|f| !valid_function(f)) {
        return (StatusCode::BAD_REQUEST, format!("invalid function `{bad}`")).into_response();
    }
    let known: BTreeMap<String, Role> = st.auth.all_users().into_iter().collect();
    for r in &req.rights {
        let ok = match (&r.role, &r.user) {
            (None, None) | (Some(_), Some(_)) => false,
            (Some(r), None) => Role::parse(r)
                .or_else(|| st.rights.rule(r).map(|r| r.base))
                .is_some_and(|r| r > Role::Viewer),
            // Taking an exception away is fine for an account that is gone or disabled.
            (None, Some(u)) => known.contains_key(u) || r.allowed.is_none(),
        };
        if !ok {
            return (
                StatusCode::BAD_REQUEST,
                "choose a role that can operate, or a user",
            )
                .into_response();
        }
    }
    match store(&st, &me, &req).await {
        Ok(events) => {
            for e in events {
                let e = match &req.comment {
                    Some(c) if !c.trim().is_empty() => e.comment(c.clone()),
                    _ => e,
                };
                st.audit.record(e).await;
            }
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

/// Save the changes in one transaction. Returns an audit event per real change.
async fn store(st: &ApiState, me: &str, req: &SaveReq) -> Result<Vec<AuditEvent>, String> {
    let mut c = connect(st).await?;
    let err = |e: tokio_postgres::Error| e.to_string();
    let old = read(&c).await.map_err(err)?;
    let tx = c.transaction().await.map_err(err)?;
    let mut events = Vec::new();
    for r in &req.rights {
        let (kind, who, before) = match (&r.role, &r.user) {
            (Some(role), _) => (
                "role",
                role.as_str(),
                match Role::parse(role) {
                    Some(x) => old.roles.get(&(x, r.function.clone())).copied(),
                    None => old
                        .custom
                        .get(role)
                        .and_then(|f| f.get(&r.function))
                        .copied(),
                },
            ),
            (None, Some(u)) => (
                "user",
                u.as_str(),
                old.users.get(u).and_then(|f| f.get(&r.function)).copied(),
            ),
            (None, None) => continue,
        };
        if before == r.allowed {
            continue;
        }
        match r.allowed {
            Some(a) => {
                tx.execute(
                    "INSERT INTO operate_right (principal_kind, principal, function, allowed, changed_by)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (principal_kind, principal, function)
                     DO UPDATE SET allowed = $4, changed_by = $5, changed_at = now()",
                    &[&kind, &who, &r.function, &a, &me],
                )
                .await
            }
            None => {
                tx.execute(
                    "DELETE FROM operate_right WHERE principal_kind = $1 AND principal = $2 AND function = $3",
                    &[&kind, &who, &r.function],
                )
                .await
            }
        }
        .map_err(err)?;
        events.push(
            AuditEvent::new(Category::Security, "right_changed", me)
                .object(format!("{kind}:{who}"))
                .attribute(r.function.clone())
                .change(before.map(|b| json!(b)), r.allowed.map(|b| json!(b))),
        );
    }
    for f in &req.confirm {
        let before = old.confirm.get(&f.function).copied().unwrap_or_default();
        if before == f.confirm {
            continue;
        }
        tx.execute(
            "INSERT INTO operate_function (function, confirm, changed_by) VALUES ($1, $2, $3)
             ON CONFLICT (function) DO UPDATE SET confirm = $2, changed_by = $3, changed_at = now()",
            &[&f.function, &f.confirm.as_str(), &me],
        )
        .await
        .map_err(err)?;
        events.push(
            AuditEvent::new(Category::Security, "confirmation_changed", me)
                .object(f.function.clone())
                .change(Some(json!(before)), Some(json!(f.confirm))),
        );
    }
    tx.commit().await.map_err(err)?;
    st.rights.set(read(&c).await.map_err(err)?);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_win_from_the_role() {
        let r = Rights::new(false);
        assert!(r.allowed("jan", Role::Operator, None, "valve.operate"));
        assert!(!r.allowed("jan", Role::Viewer, None, "valve.operate"));
        assert!(!r.allowed("jan", Role::Operator, None, "mode.service"));
        assert!(r.allowed("piet", Role::Engineer, None, "mode.service"));

        let mut t = Table::default();
        t.roles
            .insert((Role::Operator, "valve.operate".into()), false);
        t.users
            .entry("jan".into())
            .or_default()
            .insert("valve.operate".into(), true);
        t.users
            .entry("kijker".into())
            .or_default()
            .insert("valve.operate".into(), true);
        t.confirm.insert("valve.operate".into(), Confirm::Password);
        r.set(t);
        assert!(r.allowed("jan", Role::Operator, None, "valve.operate"));
        assert!(!r.allowed("piet", Role::Operator, None, "valve.operate"));
        // A viewer stays a viewer, also with an exception from when it was an operator.
        assert!(!r.allowed("kijker", Role::Viewer, None, "valve.operate"));
        // A role of its own has what its base has, until something else is set.
        let own = |f| r.allowed("els", Role::Operator, Some("Intake"), f);
        assert!(own("motor.operate") && !own("valve.operate") && !own("recipe.edit"));
        assert_eq!(r.confirm("valve.operate"), Confirm::Password);
        assert_eq!(r.confirm("motor.operate"), Confirm::None);
    }

    #[test]
    fn every_role_has_its_own_work() {
        let r = Rights::new(false);
        let has = |role, f| r.allowed("x", role, None, f);
        for (function, roles) in [
            // operator, maintenance, supervisor, engineer
            ("valve.operate", [true, true, true, true]),
            ("fault.reset", [true, true, true, true]),
            ("phase.command", [true, false, true, true]),
            ("value.write", [true, false, true, true]),
            ("own.function", [true, false, true, true]),
            ("mode.service", [false, true, false, true]),
            ("parameter.write", [false, false, true, true]),
            ("recipe.edit", [false, false, true, true]),
            ("package.edit", [false, false, false, true]),
        ] {
            let all = [
                Role::Operator,
                Role::Maintenance,
                Role::Supervisor,
                Role::Engineer,
            ];
            assert_eq!(all.map(|x| has(x, function)), roles, "{function}");
            assert!(!has(Role::Viewer, function));
        }
        let known = |f: &&str| BUILT_IN.contains(f);
        assert!([NOT_OPERATOR, SUPERVISOR, MAINTENANCE]
            .iter()
            .all(|l| l.iter().all(known)));
    }

    #[test]
    fn nobody_operates_before_the_rights_are_read() {
        let r = Rights::new(true);
        assert!(!r.allowed("piet", Role::Engineer, None, "valve.operate"));
        r.set(Table::default());
        assert!(r.allowed("piet", Role::Engineer, None, "valve.operate"));
    }
}
