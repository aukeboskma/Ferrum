//! What a role may see and operate, per area of the plant.
//!
//! | Route                    | Role     | What                                          |
//! |--------------------------|----------|-----------------------------------------------|
//! | `GET /roles`             | engineer | Screen: roles against areas                   |
//! | `GET /api/roles`         | engineer | The roles and the areas to choose from        |
//! | `POST /api/roles/save`   | engineer | Make or change a role; audited                |
//! | `POST /api/roles/delete` | engineer | Delete a role that nobody has; audited        |
//!
//! [`crate::rights`] decides what somebody may do (open a valve, acknowledge an alarm), this
//! module where. A [`Rule`] gives an area [`Access::Operate`], [`Access::View`] or
//! [`Access::None`]; it counts for everything below the area, until something deeper has its
//! own setting. The rest of the plant gets [`Rule::elsewhere`]. So a command needs both: the
//! function, and `Operate` on the object.
//!
//! An engineer can make roles, such as an operator per department. Such a role is based on
//! one of the fixed roles and has its functions. The fixed roles can have a rule too; without
//! one they operate everywhere, as before. An engineer always sees and operates everything.
//!
//! The rules are in `access_role` in the configuration database and are read together with
//! the rights. A role that is not known here (deleted, or not read yet) sees nothing.
//!
//! Every route that shows or changes something of the plant asks [`Scope`]. Not limited:
//! what goes outside (MQTT, datawarehouse, mail) and the screenshots people made.

use crate::alarms::feed::Places;
use crate::api::{identify, require, ApiState, ObjectInfo};
use crate::auth::Role;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_postgres::Client;

type St = Arc<ApiState>;

/// Version 2 of the tables of [`crate::rights`].
pub const SCHEMA: &str = r#"
    CREATE TABLE access_role (
        name       text PRIMARY KEY,
        base       text NOT NULL,
        elsewhere  text NOT NULL CHECK (elsewhere IN ('none', 'view', 'operate')),
        areas      jsonb NOT NULL DEFAULT '{}',
        changed_at timestamptz NOT NULL DEFAULT now(),
        changed_by text NOT NULL
    );
    COMMENT ON TABLE access_role IS 'What a role may see and operate per area; base: the fixed role it has the functions of';
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Not visible.
    None,
    /// Visible, but no commands and no acknowledging.
    View,
    Operate,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Access::None => "none",
            Access::View => "view",
            Access::Operate => "operate",
        }
    }

    fn parse(s: &str) -> Option<Access> {
        [Access::None, Access::View, Access::Operate]
            .into_iter()
            .find(|a| a.as_str() == s)
    }
}

/// What one role may see and operate where.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    /// Name on the screens, or the id of a fixed role.
    pub name: String,
    pub base: Role,
    pub elsewhere: Access,
    /// Objects, each with everything below it.
    pub areas: BTreeMap<String, Access>,
}

impl Rule {
    /// Made on `/roles`, so not one of the fixed roles.
    pub fn is_custom(&self) -> bool {
        Role::parse(&self.name).is_none()
    }

    fn everything(&self) -> bool {
        // A viewer has no functions, so looking everywhere is all there is.
        let all = match self.base {
            Role::Viewer => Access::View,
            _ => Access::Operate,
        };
        self.elsewhere >= all && self.areas.values().all(|a| *a >= all)
    }

    fn at(&self, places: &Places, object: &str) -> Access {
        let own = self.areas.get(object);
        let above = || {
            let path = places.path(object).iter().rev();
            path.filter_map(|p| self.areas.get(p)).next()
        };
        own.or_else(above).copied().unwrap_or(self.elsewhere)
    }
}

/// What a user may see and operate. Cheap to make; [`Watch`] keeps one up to date.
#[derive(Clone)]
pub struct Scope {
    limit: Limit,
    places: Arc<Places>,
}

#[derive(Clone, PartialEq)]
enum Limit {
    Everything,
    Nothing,
    By(Arc<Rule>),
}

impl Scope {
    pub fn of(st: &ApiState, user: &str) -> Scope {
        let limit = match (st.auth.role_of(user), st.auth.custom_role(user)) {
            (None, _) => Limit::Nothing,
            (Some(Role::Engineer), _) => Limit::Everything,
            (Some(role), custom) => {
                let name = custom.as_deref().unwrap_or(role.as_str());
                match st.rights.rule(name) {
                    Some(r) if r.everything() => Limit::Everything,
                    Some(r) => Limit::By(r),
                    // Unknown: better nothing than too much.
                    None if custom.is_some() => Limit::Nothing,
                    None => Limit::Everything,
                }
            }
        };
        Scope {
            limit,
            places: st.live.alarm_feed.places(),
        }
    }

    /// The scope of who asks.
    pub fn asking(st: &ApiState, headers: &HeaderMap) -> Scope {
        let user = identify(st, headers).map(|(u, _)| u).unwrap_or_default();
        Scope::of(st, &user)
    }

    /// No limits: nothing has to be filtered.
    pub fn everything(&self) -> bool {
        self.limit == Limit::Everything
    }

    pub fn object(&self, object: &str) -> Access {
        match &self.limit {
            Limit::Everything => Access::Operate,
            Limit::Nothing => Access::None,
            Limit::By(r) => r.at(&self.places, object),
        }
    }

    /// The access on the object that a tag belongs to.
    pub fn tag(&self, tag: &str) -> Access {
        self.object(self.places.object(tag))
    }

    pub fn sees(&self, object: &str) -> bool {
        self.object(object) >= Access::View
    }

    pub fn sees_tag(&self, tag: &str) -> bool {
        self.tag(tag) >= Access::View
    }

    pub fn operates(&self, object: &str) -> bool {
        self.object(object) == Access::Operate
    }

    pub fn operates_tag(&self, tag: &str) -> bool {
        self.tag(tag) == Access::Operate
    }

    /// Keep the rows whose object, named by the field `key`, is visible.
    pub fn keep(&self, rows: &mut Vec<Value>, key: &str) {
        if !self.everything() {
            rows.retain(|r| r[key].as_str().is_none_or(|o| self.sees(o)));
        }
    }

    /// The same for rows with the name of a tag.
    pub fn keep_tags(&self, rows: &mut Vec<Value>, key: &str) {
        if !self.everything() {
            rows.retain(|r| r[key].as_str().is_none_or(|t| self.sees_tag(t)));
        }
    }

    /// Whether a display is of any use: not when it shows objects and all of those are hidden.
    pub fn sees_document(&self, doc: &Value) -> bool {
        fn walk(v: &Value, look: &mut impl FnMut(&str)) {
            match v {
                Value::String(s) => look(s),
                Value::Array(a) => a.iter().for_each(|v| walk(v, look)),
                Value::Object(m) => m.values().for_each(|v| walk(v, look)),
                _ => {}
            }
        }
        if self.everything() {
            return true;
        }
        let (mut hidden, mut visible) = (false, false);
        walk(doc, &mut |s| {
            let object = if self.places.has(s) {
                s
            } else {
                self.places.object(s)
            };
            if self.places.has(object) {
                match self.sees(object) {
                    true => visible = true,
                    false => hidden = true,
                }
            }
        });
        visible || !hidden
    }

    /// The objects that are visible, with the objects above them: without those the tree has
    /// no branches. `view_only` tells which ones cannot be operated.
    pub fn objects(&self, all: Vec<ObjectInfo>) -> Vec<Shown<ObjectInfo>> {
        let mut above: HashSet<&str> = HashSet::new();
        if !self.everything() {
            for o in all.iter().filter(|o| self.sees(&o.name)) {
                above.extend(self.places.path(&o.name).iter().map(String::as_str));
            }
        }
        let shown = |o: &ObjectInfo| self.sees(&o.name) || above.contains(o.name.as_str());
        let keep: Vec<bool> = all.iter().map(shown).collect();
        all.into_iter()
            .zip(keep)
            .filter(|(_, keep)| *keep)
            .map(|(row, _)| Shown {
                view_only: !self.operates(&row.name),
                row,
            })
            .collect()
    }

    /// Why a command on `object` is refused.
    pub fn refusal(object: &str) -> String {
        match object {
            "" => "your role may not operate this".into(),
            o => format!("your role may not operate {o}"),
        }
    }
}

/// A row for the screens, with whether the user can only look at it.
#[derive(Serialize)]
pub struct Shown<T> {
    #[serde(flatten)]
    pub row: T,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub view_only: bool,
}

/// The scope of a user during a long connection: a role can change in the meantime.
pub struct Watch {
    st: St,
    user: String,
    scope: Scope,
    read: Instant,
    /// Looked up before, for connections that ask the same tags all the time.
    seen: HashMap<Arc<str>, bool>,
}

impl Watch {
    const AGAIN: Duration = Duration::from_secs(2);

    pub fn new(st: St, user: String) -> Watch {
        Watch {
            scope: Scope::of(&st, &user),
            read: Instant::now(),
            seen: HashMap::new(),
            user,
            st,
        }
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Look now and then whether the role or the plant changed. True: send everything again.
    pub fn changed(&mut self) -> bool {
        if self.read.elapsed() < Watch::AGAIN {
            return false;
        }
        self.read = Instant::now();
        let new = Scope::of(&self.st, &self.user);
        let other_plant = !new.everything() && !Arc::ptr_eq(&new.places, &self.scope.places);
        let changed = new.limit != self.scope.limit || other_plant;
        self.scope = new;
        if changed {
            self.seen.clear();
        }
        changed
    }

    pub fn sees_tag(&mut self, tag: &Arc<str>) -> bool {
        if self.scope.everything() {
            return true;
        }
        if let Some(s) = self.seen.get(tag) {
            return *s;
        }
        let s = self.scope.sees_tag(tag);
        self.seen.insert(tag.clone(), s);
        s
    }
}

// ---------- storage ----------

pub async fn read(c: &Client) -> Result<Vec<Rule>, tokio_postgres::Error> {
    let rows = c
        .query("SELECT name, base, elsewhere, areas FROM access_role", &[])
        .await?;
    // What a newer version wrote and this one does not know, gives no access.
    let rule = |r: &tokio_postgres::Row| {
        let areas: BTreeMap<String, String> = serde_json::from_value(r.get(3)).ok()?;
        let access = |s: &str| Access::parse(s).unwrap_or(Access::None);
        Some(Rule {
            name: r.get(0),
            base: Role::parse(r.get(1))?,
            elsewhere: access(r.get(2)),
            areas: areas.into_iter().map(|(o, a)| (o, access(&a))).collect(),
        })
    };
    Ok(rows.iter().filter_map(rule).collect())
}

/// The fixed role that a role made on `/roles` is based on.
pub async fn base_of(c: &Client, name: &str) -> Result<Option<Role>, tokio_postgres::Error> {
    let r = c
        .query_opt("SELECT base FROM access_role WHERE name = $1", &[&name])
        .await?;
    let custom = Role::parse(name).is_none();
    Ok(r.filter(|_| custom).and_then(|r| Role::parse(r.get(0))))
}

async fn connect(st: &ApiState) -> Result<Client, Response> {
    let unavailable = |e: String| (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
    let Some(conn) = &st.config_conn else {
        let e = "no configuration database ([config_db]) configured";
        return Err(unavailable(e.into()));
    };
    let c = skipper_historian::connect(conn).await;
    let mut c = c.map_err(|e| unavailable(e.to_string()))?;
    let ready = async {
        crate::users::migrate(&mut c).await?;
        crate::directory::migrate(&mut c).await?;
        crate::rights::migrate(&mut c).await
    };
    ready.await.map_err(internal)?;
    Ok(c)
}

fn internal(e: impl std::fmt::Display) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

fn bad(e: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, e.into()).into_response()
}

// ---------- screen ----------

pub fn routes() -> Router<St> {
    Router::new()
        .route("/roles", get(page))
        .route("/api/roles", get(overview))
        .route("/api/roles/save", post(save))
        .route("/api/roles/delete", post(delete))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/roles.html")).into_response()
}

/// Fixed roles that can have a rule: an engineer always sees and operates everything.
const FIXED: [Role; 4] = [
    Role::Viewer,
    Role::Operator,
    Role::Maintenance,
    Role::Supervisor,
];

fn without_rule(role: Role) -> Rule {
    Rule {
        name: role.as_str().into(),
        base: role,
        elsewhere: Access::Operate,
        areas: BTreeMap::new(),
    }
}

/// The objects to choose from: areas and what is above them, and else the objects at the top
/// that have something below them.
fn choices(objects: &[ObjectInfo], places: &Places) -> Vec<Value> {
    let parents: HashSet<&str> = objects.iter().filter_map(|o| o.parent.as_deref()).collect();
    let mut out: Vec<(Vec<String>, &ObjectInfo)> = objects
        .iter()
        .filter(|o| {
            matches!(o.level.as_str(), "enterprise" | "site" | "area")
                || (places.path(&o.name).is_empty() && parents.contains(o.name.as_str()))
        })
        .map(|o| {
            let mut path = places.path(&o.name).to_vec();
            path.push(o.name.clone());
            (path, o)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.iter()
        .map(|(path, o)| {
            json!({
                "name": o.name, "level": o.level, "description": o.description,
                "description_i18n": o.description_i18n, "path": path[..path.len() - 1],
            })
        })
        .collect()
}

async fn overview(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    let mut rules: BTreeMap<String, Rule> = FIXED
        .map(|r| (r.as_str().to_string(), without_rule(r)))
        .into();
    if st.config_conn.is_some() {
        let c = match connect(&st).await {
            Ok(c) => c,
            Err(r) => return r,
        };
        match read(&c).await {
            Ok(list) => rules.extend(list.into_iter().map(|r| (r.name.clone(), r))),
            Err(e) => return internal(e),
        }
    }
    let mut users: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, role) in st.auth.all_users() {
        let own = st.auth.custom_role(&name);
        let of = own.unwrap_or_else(|| role.as_str().into());
        users.entry(of).or_default().push(name);
    }
    let mut rules: Vec<Rule> = rules.into_values().collect();
    rules.sort_by_key(|r| (r.is_custom(), (!r.is_custom()).then_some(r.base)));
    let roles: Vec<Value> = rules
        .iter()
        .map(|r| {
            let mut v = json!(r);
            v["custom"] = json!(r.is_custom());
            v["users"] = json!(users.get(&r.name).cloned().unwrap_or_default());
            v
        })
        .collect();
    let objects = st.live.objects.read();
    let objects = objects.map(|o| o.clone()).unwrap_or_default();
    let places = Places::new(&objects);
    Json(json!({
        "roles": roles,
        "places": choices(&objects, &places),
        // To choose something deeper than an area: every object with its parent.
        "objects": objects.iter().map(|o| (&o.name, &o.parent)).collect::<BTreeMap<_, _>>(),
        "editable": st.config_conn.is_some(),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveReq {
    name: String,
    base: Role,
    elsewhere: Access,
    #[serde(default)]
    areas: BTreeMap<String, Access>,
    /// The role must not exist yet.
    #[serde(default)]
    new: bool,
    #[serde(default)]
    comment: Option<String>,
}

fn valid_name(name: &str) -> bool {
    name.trim() == name
        && (1..=40).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '&'))
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(req): Json<SaveReq>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let new = Rule {
        name: req.name.trim().to_string(),
        base: req.base,
        elsewhere: req.elsewhere,
        areas: req.areas,
    };
    if !valid_name(&new.name) {
        return bad("name: 1 to 40 letters, digits, spaces, '-', '_', '.' or '&'");
    }
    if new.base == Role::Engineer || new.name.eq_ignore_ascii_case("engineer") {
        return bad("an engineer always sees and operates everything");
    }
    let fixed = FIXED
        .into_iter()
        .find(|r| new.name.eq_ignore_ascii_case(r.as_str()));
    if let Some(f) = fixed {
        if req.new || f.as_str() != new.name || f != new.base {
            return bad("this is the name of a fixed role");
        }
    }
    if new.areas.len() > 2000 || new.areas.keys().any(|o| o.is_empty() || o.len() > 200) {
        return bad("too many areas, or an empty name");
    }
    let mut c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let old = match read(&c).await {
        Ok(l) => l,
        Err(e) => return internal(e),
    };
    let same = |r: &&Rule| r.name.to_lowercase() == new.name.to_lowercase();
    let old = old.iter().find(same);
    if old.is_some_and(|o| req.new || o.name != new.name) {
        return (StatusCode::CONFLICT, "there is a role with this name").into_response();
    }
    if old.is_none() && fixed.is_none() && !req.new {
        return (StatusCode::NOT_FOUND, "no such role").into_response();
    }
    let areas: BTreeMap<&str, &str> = new
        .areas
        .iter()
        .map(|(o, a)| (o.as_str(), a.as_str()))
        .collect();
    let stored = async {
        let tx = c.transaction().await?;
        tx.execute(
            "INSERT INTO access_role (name, base, elsewhere, areas, changed_by)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (name) DO UPDATE SET base = $2, elsewhere = $3, areas = $4,
                    changed_by = $5, changed_at = now()",
            &[
                &new.name,
                &new.base.as_str(),
                &new.elsewhere.as_str(),
                &json!(areas),
                &me,
            ],
        )
        .await?;
        for table in ["app_user", "directory_user"] {
            let sql = format!("UPDATE {table} SET role = $2 WHERE custom_role = $1 AND role <> $2");
            tx.execute(&sql, &[&new.name, &new.base.as_str()]).await?;
        }
        tx.commit().await
    };
    if let Err(e) = stored.await {
        return internal(e);
    }
    let action = if req.new {
        "role_created"
    } else {
        "role_changed"
    };
    let mut e = AuditEvent::new(Category::Security, action, &me)
        .object(format!("role:{}", new.name))
        .change(old.map(|o| json!(o)), Some(json!(new)));
    if let Some(t) = req.comment.filter(|t| !t.trim().is_empty()) {
        e = e.comment(t);
    }
    st.audit.record(e).await;
    apply(&st, &c).await
}

/// Let a change count on this node at once; the others follow within seconds.
async fn apply(st: &ApiState, c: &Client) -> Response {
    crate::users::reload(st, c).await;
    let read = async {
        crate::rights::reload(st, c).await?;
        crate::directory::load(st, c).await
    };
    match read.await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct DeleteReq {
    name: String,
    #[serde(default)]
    comment: Option<String>,
}

async fn delete(State(st): State<St>, headers: HeaderMap, Json(req): Json<DeleteReq>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if Role::parse(&req.name).is_some() {
        return bad("a fixed role cannot be deleted");
    }
    let mut c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let groups = match crate::directory::read_settings(&c).await {
        Ok(s) => s.groups,
        Err(e) => return internal(e),
    };
    if let Some(g) = groups
        .iter()
        .find(|g| g.custom_role.as_deref() == Some(&req.name))
    {
        let e = format!("the Windows group {} has this role", g.name);
        return (StatusCode::CONFLICT, e).into_response();
    }
    let deleted = async {
        let tx = c.transaction().await?;
        let users = tx
            .query(
                "SELECT name FROM app_user WHERE custom_role = $1 ORDER BY name",
                &[&req.name],
            )
            .await?;
        if !users.is_empty() {
            let users: Vec<String> = users.iter().map(|r| r.get(0)).collect();
            return Ok(Err(users.join(", ")));
        }
        tx.execute(
            "DELETE FROM operate_right WHERE principal_kind = 'role' AND principal = $1",
            &[&req.name],
        )
        .await?;
        let n = tx
            .execute("DELETE FROM access_role WHERE name = $1", &[&req.name])
            .await?;
        tx.commit().await?;
        Ok::<_, tokio_postgres::Error>(Ok(n))
    };
    match deleted.await {
        Err(e) => return internal(e),
        Ok(Err(users)) => {
            let e = format!("these users still have this role: {users}");
            return (StatusCode::CONFLICT, e).into_response();
        }
        Ok(Ok(0)) => return (StatusCode::NOT_FOUND, "no such role").into_response(),
        Ok(Ok(_)) => {}
    }
    let old = st.rights.rule(&req.name);
    let mut e = AuditEvent::new(Category::Security, "role_deleted", &me)
        .object(format!("role:{}", req.name))
        .change(old.map(|o| json!(*o)), None);
    if let Some(t) = req.comment.filter(|t| !t.trim().is_empty()) {
        e = e.comment(t);
    }
    st.audit.record(e).await;
    apply(&st, &c).await
}

#[cfg(test)]
mod tests;
