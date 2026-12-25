use super::*;
use crate::test_support::{body, headers, state};
use axum::extract::{Json, State};

fn object(name: &str, level: &str, parent: Option<&str>) -> ObjectInfo {
    ObjectInfo {
        name: name.into(),
        template: String::new(),
        templates: Vec::new(),
        template_version: String::new(),
        version: String::new(),
        parent: parent.map(Into::into),
        level: level.into(),
        description: String::new(),
        description_i18n: Default::default(),
    }
}

fn plant() -> Vec<ObjectInfo> {
    vec![
        object("SITE", "site", None),
        object("INTAKE", "area", Some("SITE")),
        object("TA100100", "unit", Some("INTAKE")),
        object("PV100101", "control_module", Some("TA100100")),
        object("STORAGE", "area", Some("SITE")),
        object("TA200100", "unit", Some("STORAGE")),
        object("WW300100", "unit", None),
        object("PU300110", "control_module", Some("WW300100")),
        object("PU900010", "control_module", None),
    ]
}

fn scope(elsewhere: Access, areas: &[(&str, Access)]) -> Scope {
    let areas = areas.iter().map(|(o, a)| (o.to_string(), *a)).collect();
    Scope {
        limit: Limit::By(Arc::new(Rule {
            name: "Intake".into(),
            base: Role::Operator,
            elsewhere,
            areas,
        })),
        places: Arc::new(Places::new(&plant())),
    }
}

#[test]
fn the_nearest_setting_counts() {
    use Access::*;
    let s = scope(
        View,
        &[("INTAKE", Operate), ("STORAGE", None), ("PV100101", View)],
    );
    assert_eq!(s.object("INTAKE"), Operate);
    assert_eq!(s.tag("TA100100.Level"), Operate);
    assert_eq!(s.tag("PV100101.Open"), View);
    assert_eq!(s.tag("TA200100.Status.Level"), None);
    assert_eq!(s.object("WW300100"), View);
    // Not in the plant (any more), or a system alarm.
    assert_eq!(s.tag("OLD.PV"), View);
    assert_eq!(s.tag("System"), View);
    assert!(!s.everything());
}

#[test]
fn the_tree_keeps_its_branches_and_empty_displays_go() {
    let s = scope(Access::None, &[("TA100100", Access::Operate)]);
    let list = s.objects(plant());
    let names: Vec<(&str, bool)> = list
        .iter()
        .map(|o| (o.row.name.as_str(), o.view_only))
        .collect();
    let above = [("SITE", true), ("INTAKE", true)];
    assert_eq!(
        names,
        [&above[..], &[("TA100100", false), ("PV100101", false)]].concat()
    );
    let shows = |v: Value| s.sees_document(&json!({ "elements": v }));
    assert!(shows(json!([{ "type": "text", "text": "Hello" }])));
    assert!(shows(
        json!([{ "object": "TA100100" }, { "object": "TA200100" }])
    ));
    assert!(!shows(
        json!([{ "object": "TA200100" }, { "tag": "PU300110.PV" }])
    ));
}

#[test]
fn places_to_choose_from() {
    let p = Places::new(&plant());
    let names: Vec<_> = choices(&plant(), &p)
        .iter()
        .map(|c| c["name"].clone())
        .collect();
    assert_eq!(names, ["SITE", "INTAKE", "STORAGE", "WW300100"]);
}

#[test]
fn names() {
    for good in ["Operator ontvangst", "Shift-1", "Café & bar"] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["", " x", "x ", "a/b", "a\nb", "<b>", &"x".repeat(41)] {
        assert!(!valid_name(bad), "{bad}");
    }
}

/// The whole way over HTTP: make a role, give it to a user, and see what that user gets.
#[tokio::test]
async fn a_department_sees_and_operates_its_own_part() {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        return;
    };
    let admin = skipper_historian::connect(&conn).await.expect("connect");
    let schema = format!("roles_test_{}", std::process::id());
    let create = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}");
    admin.batch_execute(&create).await.expect("schema");
    let conn = format!("{conn} options='-c search_path={schema}'");
    let mut st = state(conn.clone());
    let s = Arc::get_mut(&mut st).expect("state");
    s.config_conn = Some(conn.clone());
    s.rights = crate::rights::Rights::new(true);
    *st.live.objects.write().expect("objects") = plant();
    crate::alarms::feed::spawn(st.live.clone());
    for name in ["TA100100.SP", "TA200100.SP"] {
        let tag = crate::api::TagInfo {
            name: name.into(),
            device: "PLC1".into(),
            address: "DB1.DBD0".into(),
            data_type: skipper_core::DataType::Real,
            writable: true,
            internal: false,
            sim_only: false,
            operate: None,
            historize: false,
            publish: false,
            parameter: false,
            unit: None,
            description: String::new(),
            description_i18n: Default::default(),
            alarms: Vec::new(),
            role: None,
        };
        st.live.tags.write().expect("tags").insert(name.into(), tag);
    }

    let tags = ["TA100100.SP", "TA200100.SP", "PU300110.SP"];
    {
        let on = skipper_core::Value::Bool(true);
        let alarm = skipper_core::alarm::AlarmDef {
            name: "Fault".into(),
            condition: skipper_core::alarm::Condition::Equals { value: true },
            priority: 3,
            message: "Fault".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        let mut e = st.live.alarms.lock().expect("alarms");
        e.set_definitions(tags.map(|t| (Arc::from(t), vec![alarm.clone()])));
        for t in tags {
            e.on_sample(
                &Arc::from(t),
                &skipper_core::Sample::good(on.clone(), chrono::Utc::now()),
            );
        }
    }

    let role = |v: Value| {
        save(
            State(st.clone()),
            headers("engineer"),
            Json(serde_json::from_value(v).expect("request")),
        )
    };
    let intake = json!({
        "name": "Operator intake", "base": "operator", "elsewhere": "none",
        "areas": { "INTAKE": "operate", "STORAGE": "view" }, "new": true,
    });
    body(role(intake.clone()).await).await;
    assert_eq!(role(intake.clone()).await.status(), StatusCode::CONFLICT);
    let mut engineer = intake.clone();
    engineer["name"] = json!("engineer");
    assert_eq!(role(engineer).await.status(), StatusCode::BAD_REQUEST);

    let app = crate::api::router(st.clone());
    let call = |user: &'static str, method: &'static str, path: &'static str, v: Value| {
        let mut r = axum::http::Request::builder().method(method).uri(path);
        *r.headers_mut().expect("headers") = headers(user);
        let r = r.header("content-type", "application/json");
        let r = r
            .body(axum::body::Body::from(v.to_string()))
            .expect("request");
        let app = app.clone();
        async move { tower::ServiceExt::oneshot(app, r).await.expect("answer") }
    };
    let user = json!({ "name": "jan", "role": "operator", "custom_role": "Operator intake", "password": "test1234" });
    body(call("engineer", "POST", "/api/users/save", user).await).await;
    // The password that `test_support::headers` sends is too short for the screen.
    let c = skipper_historian::connect(&conn).await.expect("connect");
    let hash = crate::auth::hash_password("test").expect("hash");
    c.execute("UPDATE app_user SET password_hash = $1", &[&hash])
        .await
        .expect("hash");
    crate::users::reload(&st, &c).await;
    // The feed knows the objects within its first tick.
    tokio::time::sleep(Duration::from_millis(600)).await;

    let list = body(call("jan", "GET", "/api/tags", Value::Null).await).await;
    let seen: Vec<_> = list
        .as_array()
        .expect("list")
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap_or_default(),
                t["view_only"] == true,
            )
        })
        .collect();
    assert_eq!(seen, [("TA100100.SP", false), ("TA200100.SP", true)]);
    let objects = body(call("jan", "GET", "/api/objects", Value::Null).await).await;
    assert!(!objects.to_string().contains("WW300100"));
    let engineer = body(call("engineer", "GET", "/api/objects", Value::Null).await).await;
    assert_eq!(engineer.as_array().map(Vec::len), Some(plant().len()));

    // Alarms: the own area is acknowledged, the rest refused, and what is hidden stays so.
    let alarms = || async {
        let list = body(call("jan", "GET", "/api/alarms?shelved=true", Value::Null).await).await;
        let mut list: Vec<(String, bool, bool)> = list
            .as_array()
            .expect("list")
            .iter()
            .map(|a| {
                let tag = a["tag"].as_str().unwrap_or_default().to_string();
                (tag, a["view_only"] == true, a["phase"] == "active_unacked")
            })
            .collect();
        list.sort();
        list
    };
    let row = |t: &str, look, open| (t.to_string(), look, open);
    let before = [row(tags[0], false, true), row(tags[1], true, true)];
    assert_eq!(alarms().await, before);
    let items: Vec<Value> = tags
        .iter()
        .map(|t| json!({ "tag": t, "alarm": "Fault" }))
        .collect();
    let ack = call("jan", "POST", "/api/alarms/ack", json!({ "items": items })).await;
    assert_eq!(ack.status(), StatusCode::FORBIDDEN);
    let after = [row(tags[0], false, false), row(tags[1], true, true)];
    assert_eq!(alarms().await, after);
    let open = st.live.alarm_list();
    let hidden = open
        .iter()
        .find(|a| a.tag.as_ref() == tags[2])
        .expect("alarm");
    assert_eq!(json!(hidden)["phase"], "active_unacked");
    let own = crate::alarms::feed::full(&st.live);
    let own = crate::alarms::feed::limited(&Scope::of(&st, "jan"), &own);
    assert!(own.contains(tags[1]) && !own.contains(tags[2]));

    let write = |tag: &str| {
        call(
            "jan",
            "POST",
            "/api/write",
            json!({ "tag": tag, "value": 1.0 }),
        )
    };
    let refused = write("TA200100.SP").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    // Allowed; there is no driver in this test.
    assert_eq!(
        write("TA100100.SP").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    // In use: it stays. After that it goes, together with its rights.
    let gone = |name: &str| {
        call(
            "engineer",
            "POST",
            "/api/roles/delete",
            json!({ "name": name }),
        )
    };
    assert_eq!(gone("Operator intake").await.status(), StatusCode::CONFLICT);
    // Another base reaches the users that have the role.
    let mut change = intake;
    change["base"] = json!("viewer");
    change["new"] = json!(false);
    body(role(change).await).await;
    assert_eq!(st.auth.role_of("jan"), Some(Role::Viewer));
    let user = json!({ "name": "jan", "role": "operator" });
    body(call("engineer", "POST", "/api/users/save", user).await).await;
    assert!(Scope::of(&st, "jan").everything());
    body(gone("Operator intake").await).await;
    let drop = format!("DROP SCHEMA {schema} CASCADE");
    admin.batch_execute(&drop).await.expect("drop");
}

/// Somebody with a role that this node does not know (yet) sees nothing.
#[test]
fn an_unknown_role_sees_nothing() {
    let st = state("unused".into());
    let user = |custom: Option<&str>| crate::auth::User {
        name: "jan".into(),
        password_hash: String::new(),
        role: Role::Operator,
        language: None,
        custom_role: custom.map(Into::into),
    };
    st.auth.set_db_users(vec![user(Some("Gone"))]);
    assert_eq!(Scope::of(&st, "jan").object("TA100100"), Access::None);
    assert_eq!(Scope::of(&st, "nobody").object("TA100100"), Access::None);
    st.auth.set_db_users(vec![user(None)]);
    assert!(Scope::of(&st, "jan").everything());
    assert!(Scope::of(&st, "engineer").everything());
}
