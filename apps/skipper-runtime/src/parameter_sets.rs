//! Explicit parameter change sets. Never restore a backup or retry a PLC write.
//! Each intent is committed before sending; readback and outcomes are persisted per row.
//! A set never allows more than a single write ([`crate::operate`]): see [`permitted`].
use crate::api::{plain, require, ApiState, TagInfo};
use crate::auth::Role;
use crate::drivers::Handle;
use crate::roles::{Scope, Shown};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_core::Value;
use skipper_model::TagAddress;
use skipper_model::{operate::DEFAULT_FUNCTION, Confirm};
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio_postgres::Client;

type St = Arc<ApiState>;
const LOCK: i64 = 7_202_641;
const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
CREATE TABLE parameter_set_rule (tag text PRIMARY KEY, rule jsonb NOT NULL);
CREATE TABLE parameter_set (
 id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
 node text NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
 created_by text NOT NULL, reason text NOT NULL,
 deployment bigint, status text NOT NULL DEFAULT 'draft',
 started_at timestamptz, executed_by text, finished_at timestamptz,
 entries jsonb NOT NULL
);
CREATE INDEX parameter_set_recent ON parameter_set (created_at DESC);
"#,
)];
async fn connect(st: &ApiState) -> anyhow::Result<Client> {
    let mut c = skipper_historian::connect(&st.historian_conn).await?;
    crate::trendlib::migrate(&mut c, "parameter_sets", LOCK, MIGRATIONS).await?;
    Ok(c)
}
pub fn routes() -> Router<St> {
    Router::new()
        .route("/parameter-sets", get(page))
        .route("/api/parameter-sets", get(list).post(create))
        .route("/api/parameter-sets/rules", put(save_rule))
        .route("/api/parameter-sets/detail", get(detail))
        .route("/api/parameter-sets/execute", post(execute))
}
async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/parameter-sets.html")).into_response()
}
fn response(r: anyhow::Result<serde_json::Value>) -> Response {
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Rule {
    min: Option<f64>,
    max: Option<f64>,
    role: Role,
}
impl Default for Rule {
    fn default() -> Self {
        Self {
            min: None,
            max: None,
            role: Role::Supervisor,
        }
    }
}
impl Rule {
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.role >= Role::Operator, "a viewer never writes");
        anyhow::ensure!(
            self.min.into_iter().chain(self.max).all(f64::is_finite),
            "limits must be finite"
        );
        anyhow::ensure!(
            !matches!((self.min,self.max),(Some(a),Some(b)) if a>b),
            "minimum exceeds maximum"
        );
        Ok(())
    }
    fn check(&self, value: &Value, role: Role) -> anyhow::Result<()> {
        self.validate()?;
        anyhow::ensure!(role >= self.role, "not permitted for this parameter");
        if let Some(n) = value.as_f64() {
            anyhow::ensure!(n.is_finite(), "value must be finite");
        }
        if self.min.is_some() || self.max.is_some() {
            let n = value
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("limits require a numeric value"))?;
            anyhow::ensure!(
                self.min.is_none_or(|m| n >= m) && self.max.is_none_or(|m| n <= m),
                "value is outside the configured limits"
            );
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    tag: String,
    device: String,
    address: String,
    data_type: skipper_core::DataType,
    old: Value,
    new: Value,
    rule: Rule,
    status: String,
    message: String,
    readback: Option<Value>,
}
#[derive(Deserialize)]
struct Change {
    tag: String,
    value: String,
}
#[derive(Deserialize)]
struct Proposal {
    reason: String,
    changes: Vec<Change>,
}
#[derive(Deserialize)]
struct Id {
    id: i64,
}
#[derive(Deserialize)]
struct RuleRequest {
    tag: String,
    rule: Rule,
    reason: String,
}
fn tag_info(st: &ApiState, tag: &str) -> anyhow::Result<TagInfo> {
    let t = st
        .live
        .tags
        .read()
        .map_err(|_| anyhow::anyhow!("metadata unavailable"))?
        .get(tag)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("unknown tag {tag}"))?;
    anyhow::ensure!(
        t.parameter && t.writable,
        "{tag} is not a writable parameter"
    );
    Ok(t)
}
/// The checks of `POST /api/write`, for one row of a set: simulation-only attributes, the
/// right for the function, the allowed values and the confirmation. Starting a set counts as
/// confirming in a dialog; a set cannot ask for a password or a second person.
fn permitted(
    st: &ApiState,
    user: &str,
    role: Role,
    t: &TagInfo,
    value: &Value,
) -> anyhow::Result<()> {
    st.live
        .may_write(t)
        .map_err(|e| anyhow::anyhow!("{}: {e}", t.name))?;
    let function = t.function().unwrap_or(DEFAULT_FUNCTION);
    anyhow::ensure!(
        crate::rights::allowed(st, user, role, function),
        "{}: no right for `{function}`",
        t.name
    );
    anyhow::ensure!(
        Scope::of(st, user).operates_tag(&t.name),
        "{}",
        Scope::refusal(&t.name)
    );
    let mut level = st.rights.confirm(function);
    if let Some(o) = &t.operate {
        let (l, _) = o
            .check(value, t.data_type)
            .map_err(|e| anyhow::anyhow!("{}: {e}", t.name))?;
        level = level.max(l);
    }
    anyhow::ensure!(
        level <= Confirm::Confirm,
        "{} needs a password or a second person; write it by itself",
        t.name
    );
    Ok(())
}
fn active(st: &ApiState) -> anyhow::Result<()> {
    anyhow::ensure!(
        *st.live
            .role
            .read()
            .map_err(|_| anyhow::anyhow!("runtime state unavailable"))?
            != "standby",
        "standby cannot execute parameter changes"
    );
    Ok(())
}
fn deployment(st: &ApiState) -> anyhow::Result<Option<i64>> {
    Ok(*st
        .live
        .deployment
        .read()
        .map_err(|_| anyhow::anyhow!("deployment unavailable"))?)
}
fn driver(st: &ApiState, device: &str) -> anyhow::Result<Handle> {
    st.live
        .drivers
        .read()
        .map_err(|_| anyhow::anyhow!("drivers unavailable"))?
        .get(device)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("device not running"))
}
fn address(t: &TagInfo) -> anyhow::Result<TagAddress> {
    TagAddress::parse(&t.address, Some(t.data_type)).map_err(anyhow::Error::msg)
}
async fn read(d: &Handle, a: &TagAddress) -> anyhow::Result<Value> {
    let mut rows = tokio::time::timeout(Duration::from_secs(5), d.read(vec![a.clone()])).await?;
    Ok(rows
        .pop()
        .ok_or_else(|| anyhow::anyhow!("no read result"))??)
}
async fn rule(c: &Client, tag: &str) -> anyhow::Result<Rule> {
    match c
        .query_opt("SELECT rule FROM parameter_set_rule WHERE tag=$1", &[&tag])
        .await?
    {
        Some(r) => Ok(serde_json::from_value(r.get(0))?),
        None => Ok(Rule::default()),
    }
}
fn reason(s: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !s.trim().is_empty() && s.len() <= 2000,
        "a reason (1–2000 bytes) is required"
    );
    Ok(())
}
async fn save_rule(State(st): State<St>, h: HeaderMap, Json(req): Json<RuleRequest>) -> Response {
    let user = match require(&st, &h, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    response(async {
        reason(&req.reason)?; req.rule.validate()?; tag_info(&st,&req.tag)?;
        let c=connect(&st).await?;
        let old=rule(&c,&req.tag).await?;
        c.execute("INSERT INTO parameter_set_rule(tag,rule) VALUES($1,$2) ON CONFLICT(tag) DO UPDATE SET rule=excluded.rule",&[&req.tag,&serde_json::to_value(&req.rule)?]).await?;
        st.audit.record(AuditEvent::new(Category::OperatorAction,"parameter_rule",&user).object(&req.tag).comment(&req.reason).change(Some(serde_json::to_value(old)?),Some(serde_json::to_value(req.rule)?))).await;
        Ok(json!({"ok":true}))
    }.await)
}
/// The rows of a set that somebody may see.
fn visible(scope: &Scope, entries: serde_json::Value) -> Vec<serde_json::Value> {
    let mut rows = match entries {
        serde_json::Value::Array(rows) => rows,
        _ => Vec::new(),
    };
    scope.keep_tags(&mut rows, "tag");
    rows
}
async fn list(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    response(async {
        let c=connect(&st).await?;
        let scope=Scope::asking(&st,&h);
        let sets=c.query("SELECT id,created_at,created_by,reason,status,entries FROM parameter_set WHERE node=$1 ORDER BY id DESC LIMIT 100",&[&st.node]).await?.iter().filter(|r|scope.everything()||!visible(&scope,r.get(5)).is_empty()).map(|r|json!({"id":r.get::<_,i64>(0),"at":r.get::<_,chrono::DateTime<chrono::Utc>>(1),"by":r.get::<_,String>(2),"reason":r.get::<_,String>(3),"status":r.get::<_,String>(4)})).collect::<Vec<_>>();
        let tags=st.live.tags.read().map_err(|_|anyhow::anyhow!("metadata unavailable"))?.values().filter(|t|t.parameter && st.live.may_write(t).is_ok() && scope.sees_tag(&t.name)).map(|t|Shown{view_only:!scope.operates_tag(&t.name),row:t.clone()}).collect::<Vec<_>>();
        let mut rules=serde_json::Map::new();
        for row in c.query("SELECT tag,rule FROM parameter_set_rule",&[]).await? {if scope.sees_tag(row.get(0)) {rules.insert(row.get(0),row.get(1));}}
        Ok(json!({"sets":sets,"tags":tags,"rules":rules}))
    }.await)
}
async fn create(State(st): State<St>, h: HeaderMap, Json(req): Json<Proposal>) -> Response {
    let user = match require(&st, &h, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    response(async {
        active(&st)?;reason(&req.reason)?;
        anyhow::ensure!(!req.changes.is_empty() && req.changes.len()<=50,"select 1–50 parameters");
        let dep=deployment(&st)?;
        let role=st.auth.role_of(&user).ok_or_else(||anyhow::anyhow!("account unavailable"))?;
        let c=connect(&st).await?;let mut entries=Vec::new();let mut seen=HashSet::new();
        for ch in req.changes {
            anyhow::ensure!(seen.insert(ch.tag.clone()),"duplicate parameter");
            let t=tag_info(&st,&ch.tag)?;let r=rule(&c,&ch.tag).await?;
            let new=Value::parse_as(&ch.value,t.data_type)?;r.check(&new,role).map_err(|e|anyhow::anyhow!("{}: {e}",ch.tag))?;permitted(&st,&user,role,&t,&new)?;
            // Reject values the wire codec cannot represent exactly (e.g. S5TIME rounding).
            let bytes=skipper_s7::codec::encode(&new,t.data_type)?;
            anyhow::ensure!(skipper_s7::codec::decode(t.data_type,&bytes,0)?==new,"value is not exactly representable in PLC format");
            let old=read(&driver(&st,&t.device)?,&address(&t)?).await?;
            entries.push(Entry {tag:ch.tag,device:t.device,address:t.address,data_type:t.data_type,old,new,rule:r,status:"pending".into(),message:String::new(),readback:None});
        }
        anyhow::ensure!(deployment(&st)?==dep,"deployment changed; create a new proposal");
        let row=c.query_one("INSERT INTO parameter_set(node,created_by,reason,deployment,entries) VALUES($1,$2,$3,$4,$5) RETURNING id",&[&st.node,&user,&req.reason,&dep,&serde_json::to_value(entries)?]).await?;
        let id:i64=row.get(0);
        st.audit.record(AuditEvent::new(Category::OperatorAction,"parameter_set_created",&user).object(format!("parameter-set:{id}")).comment(&req.reason)).await;
        Ok(json!({"id":id}))
    }.await)
}
/// A proposal made by another screen: the same checks and preview as one made by hand.
pub(crate) async fn propose(
    st: St,
    h: HeaderMap,
    reason: String,
    changes: Vec<(String, String)>,
) -> Response {
    let changes = changes
        .into_iter()
        .map(|(tag, value)| Change { tag, value })
        .collect();
    create(State(st), h, Json(Proposal { reason, changes })).await
}
async fn detail(State(st): State<St>, h: HeaderMap, Query(id): Query<Id>) -> Response {
    if let Err(r) = require(&st, &h, Role::Viewer) {
        return r;
    }
    response(async {
        let c=connect(&st).await?;
        let r=c.query_opt("SELECT status,reason,entries,created_by,executed_by,started_at,finished_at FROM parameter_set WHERE id=$1 AND node=$2",&[&id.id,&st.node]).await?.ok_or_else(||anyhow::anyhow!("unknown set"))?;
        Ok(json!({"id":id.id,"status":r.get::<_,String>(0),"reason":r.get::<_,String>(1),"entries":visible(&Scope::asking(&st,&h),r.get(2)),"created_by":r.get::<_,String>(3),"executed_by":r.get::<_,Option<String>>(4),"started_at":r.get::<_,Option<chrono::DateTime<chrono::Utc>>>(5),"finished_at":r.get::<_,Option<chrono::DateTime<chrono::Utc>>>(6)}))
    }.await)
}
async fn execute(State(st): State<St>, h: HeaderMap, Json(id): Json<Id>) -> Response {
    let user = match require(&st, &h, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    response(async {
        active(&st)?;
        let c=connect(&st).await?;
        // Serialize sets across nodes; session lock is released when the connection drops.
        anyhow::ensure!(c.query_one("SELECT pg_try_advisory_lock($1)",&[&(LOCK+1)]).await?.get::<_,bool>(0),"another set is running");
        let row=c.query_opt("UPDATE parameter_set SET status='running',started_at=now(),executed_by=$3 WHERE id=$1 AND node=$2 AND status='draft' RETURNING entries,deployment,reason",&[&id.id,&st.node,&user]).await?.ok_or_else(||anyhow::anyhow!("set is not a draft; it will not be executed again"))?;
        let entries:Vec<Entry>=serde_json::from_value(row.get(0))?;let dep:Option<i64>=row.get(1);let why:String=row.get(2);
        // Own the operation independently of the HTTP connection. No automatic replay.
        tokio::spawn(async move {
            if let Err(e)=run(st,c,id.id,user,why,dep,entries).await { tracing::error!(set=id.id,error=%e,"parameter set interrupted; inspect intents and PLC, never retry automatically"); }
        });
        Ok(json!({"id":id.id,"status":"running"}))
    }.await)
}
async fn persist(c: &Client, id: i64, entries: &[Entry]) -> anyhow::Result<()> {
    c.execute(
        "UPDATE parameter_set SET entries=$2 WHERE id=$1",
        &[&id, &serde_json::to_value(entries)?],
    )
    .await?;
    Ok(())
}
async fn check_entry(
    st: &ApiState,
    c: &Client,
    user: &str,
    dep: Option<i64>,
    e: &Entry,
) -> anyhow::Result<(Handle, TagAddress)> {
    active(st)?;
    anyhow::ensure!(deployment(st)? == dep, "deployment changed");
    let role = st
        .auth
        .role_of(user)
        .ok_or_else(|| anyhow::anyhow!("account unavailable"))?;
    let t = tag_info(st, &e.tag)?;
    anyhow::ensure!(
        t.device == e.device && t.address == e.address && t.data_type == e.data_type,
        "mapping changed"
    );
    let current = rule(c, &e.tag).await?;
    anyhow::ensure!(
        current == e.rule,
        "parameter rule changed; make a new proposal"
    );
    current.check(&e.new, role)?;
    permitted(st, user, role, &t, &e.new)?;
    let d = driver(st, &e.device)?;
    let a = address(&t)?;
    anyhow::ensure!(
        read(&d, &a).await? == e.old,
        "PLC value changed since preview"
    );
    Ok((d, a))
}
/// Last look before dispatch, without waiting for anything: the read and the database may
/// have overlapped a takeover, a deployment or a change of rights.
fn still_permitted(st: &ApiState, user: &str, dep: Option<i64>, e: &Entry) -> anyhow::Result<()> {
    anyhow::ensure!(deployment(st)? == dep, "deployment changed");
    let role = st
        .auth
        .role_of(user)
        .ok_or_else(|| anyhow::anyhow!("account unavailable"))?;
    e.rule.check(&e.new, role)?;
    permitted(st, user, role, &tag_info(st, &e.tag)?, &e.new)
}
async fn run(
    st: St,
    c: Client,
    id: i64,
    user: String,
    why: String,
    dep: Option<i64>,
    mut entries: Vec<Entry>,
) -> anyhow::Result<()> {
    let mut stopped = false;
    for i in 0..entries.len() {
        if stopped {
            entries[i].status = "skipped".into();
            entries[i].message = "previous row did not complete".into();
            continue;
        }
        let mut checked = check_entry(&st, &c, &user, dep, &entries[i]).await;
        if checked.is_ok() {
            entries[i].status = "attempting".into();
            // Durable intent before dispatch. If this fails, no PLC write is sent.
            persist(&c, id, &entries).await?;
            if let Err(e) = still_permitted(&st, &user, dep, &entries[i]) {
                checked = Err(e);
            }
        }
        match checked {
            Err(e) => {
                entries[i].status = "rejected".into();
                entries[i].message = e.to_string();
                stopped = true;
            }
            Ok((d, a)) => {
                let requested = entries[i].new.clone();
                let result = tokio::time::timeout(
                    Duration::from_secs(5),
                    d.write(vec![(a.clone(), requested.clone())]),
                )
                .await;
                match result {
                    Ok(rows) if rows.len() == 1 && rows[0].is_ok() => {
                        if let Some(tx) = st.live.param_writes.get() {
                            let _ = tx.send(crate::parameters::Write {
                                tag: entries[i].tag.clone(),
                                value: crate::parameters::text(&requested),
                                by: user.clone(),
                                ts: chrono::Utc::now(),
                            });
                        }
                        match read(&d, &a).await {
                            Ok(v) => {
                                entries[i].readback = Some(v.clone());
                                if v == requested {
                                    entries[i].status = "confirmed".into();
                                } else {
                                    entries[i].status = "mismatch".into();
                                    entries[i].message = "PLC readback differs".into();
                                    stopped = true;
                                }
                            }
                            Err(e) => {
                                entries[i].status = "unconfirmed".into();
                                entries[i].message =
                                    format!("write acknowledged; readback failed: {e}");
                                stopped = true;
                            }
                        }
                    }
                    _ => {
                        entries[i].status = "unconfirmed".into();
                        entries[i].message =
                            "write result unknown; inspect PLC before creating another set".into();
                        stopped = true;
                    }
                }
            }
        }
        persist(&c, id, &entries).await?;
        let e = &entries[i];
        let event = AuditEvent::new(Category::OperatorAction, "parameter_set_row", &user)
            .object(&e.tag)
            .comment(&why)
            .change(Some(plain(&e.old)), Some(plain(&e.new)))
            .details(json!({"set":id,"status":e.status,"readback":e.readback.as_ref().map(plain),"message":e.message}));
        st.audit
            .record(if e.status == "confirmed" {
                event
            } else {
                event.failed(format!("{}: {}", e.status, e.message))
            })
            .await;
    }
    let status = if entries.iter().all(|e| e.status == "confirmed") {
        "completed"
    } else if entries.iter().any(|e| e.status == "confirmed") {
        "partial"
    } else {
        "stopped"
    };
    persist(&c, id, &entries).await?;
    c.execute(
        "UPDATE parameter_set SET status=$2,finished_at=now() WHERE id=$1",
        &[&id, &status],
    )
    .await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_enforce_permissions_finite_values_and_boundaries() {
        let r = Rule {
            min: Some(0.),
            max: Some(10.),
            role: Role::Engineer,
        };
        assert!(r.check(&Value::Real(5.), Role::Operator).is_err());
        assert!(r.check(&Value::Real(10.), Role::Engineer).is_ok());
        assert!(r.check(&Value::Real(10.1), Role::Engineer).is_err());
        assert!(Rule::default()
            .check(&Value::Real(f32::NAN), Role::Engineer)
            .is_err());
        assert!(Rule {
            min: Some(10.),
            max: Some(0.),
            role: Role::Engineer
        }
        .validate()
        .is_err());
        assert!(reason(" ").is_err());
    }
}

#[cfg(test)]
#[path = "parameter_sets_tests.rs"]
mod integration_tests;
