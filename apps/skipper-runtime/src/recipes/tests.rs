use super::*;
use crate::api::{Live, TagInfo};
use crate::auth::{Authenticator, User};
use crate::test_support::{body, headers, state};
use skipper_core::{DataType, Quality, Sample, Value};
use skipper_s7::TagUpdate;

/// Two engineers and an operator, in a schema of their own. `None` without a test database.
async fn bench(name: &str, simulation: bool) -> Option<St> {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set: recipe database test skipped");
        return None;
    };
    let schema = format!("recipes_{name}_{}", std::process::id());
    let admin = skipper_historian::connect(&base).await.expect("database");
    admin
        .batch_execute(&format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"
        ))
        .await
        .expect("schema");
    let mut st = state(String::new());
    let s = Arc::get_mut(&mut st).expect("not shared yet");
    s.config_conn = Some(format!("{base} options='-csearch_path={schema}'"));
    s.live = Live::new(simulation);
    let hash = crate::auth::hash_password("test").expect("hash");
    s.auth = Authenticator::new(
        [
            ("anna", Role::Engineer),
            ("bert", Role::Engineer),
            ("operator", Role::Operator),
        ]
        .map(|(name, role)| User {
            name: name.into(),
            password_hash: hash.clone(),
            role,
            language: None,
            custom_role: None,
        })
        .into(),
    );
    Some(st)
}

fn recipe(name: &str, slot: i32, temp: f64) -> NewRecipe {
    serde_json::from_value(json!({
        "name": name, "unit": "WW200500", "slot": slot,
        "definition": { "parameters": [{ "name": "Temp_SP", "value": temp, "min": 60, "max": 80 }] },
    }))
    .expect("recipe")
}

async fn make(st: &St, user: &str, r: NewRecipe) -> i64 {
    let r = create(State(st.clone()), headers(user), Json(r)).await;
    body(r.into_response()).await["id"].as_i64().expect("id")
}

async fn look(st: &St, id: i64) -> serde_json::Value {
    body(
        detail(State(st.clone()), headers("anna"), Path(id))
            .await
            .into_response(),
    )
    .await
}

/// An action on the newest version, as somebody who just opened the recipe.
async fn does(st: &St, id: i64, user: &str, action: Action, password: &str) -> StatusCode {
    let v = look(st, id).await["versions"][0].clone();
    let req = StatusReq {
        action,
        version_id: v["id"].as_i64().expect("id"),
        rev: v["rev"].as_i64().expect("rev") as i32,
        comment: "because".into(),
        password: Some(password.into()),
    };
    status(State(st.clone()), headers(user), Path(id), Json(req))
        .await
        .into_response()
        .status()
}

async fn saves(st: &St, id: i64, user: &str, rev: Option<i32>, recipe: NewRecipe) -> StatusCode {
    save(
        State(st.clone()),
        headers(user),
        Path(id),
        Json(SaveReq { rev, recipe }),
    )
    .await
    .into_response()
    .status()
}

#[tokio::test]
async fn a_version_is_fixed_once_somebody_else_approved_it() {
    let Some(st) = bench("life", false).await else {
        return;
    };
    let refused = create(
        State(st.clone()),
        headers("operator"),
        Json(recipe("A", 1, 70.0)),
    )
    .await
    .into_response();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    let id = make(&st, "anna", recipe("Milk", 1, 90.0)).await;
    assert_eq!(
        does(&st, id, "anna", Action::Submit, "").await,
        StatusCode::BAD_REQUEST,
        "outside its limits"
    );
    assert_eq!(
        saves(&st, id, "anna", Some(1), recipe("Milk", 1, 70.0)).await,
        StatusCode::OK
    );
    assert_eq!(
        saves(&st, id, "bert", Some(1), recipe("Milk", 1, 71.0)).await,
        StatusCode::CONFLICT,
        "opened before the last change"
    );
    assert_eq!(
        does(&st, id, "anna", Action::Submit, "").await,
        StatusCode::OK
    );
    assert_eq!(
        saves(&st, id, "anna", Some(2), recipe("Milk", 1, 72.0)).await,
        StatusCode::CONFLICT,
        "in review"
    );
    for (user, password, want) in [
        ("operator", "test", StatusCode::FORBIDDEN),
        ("anna", "test", StatusCode::FORBIDDEN),
        ("bert", "wrong", StatusCode::FORBIDDEN),
        ("bert", "", StatusCode::BAD_REQUEST),
        ("bert", "test", StatusCode::OK),
    ] {
        assert_eq!(
            does(&st, id, user, Action::Approve, password).await,
            want,
            "{user} {password}"
        );
    }

    // The next version takes its place; the number follows the change.
    assert_eq!(
        saves(&st, id, "bert", None, recipe("Other", 1, 72.0)).await,
        StatusCode::CONFLICT,
        "the name is fixed"
    );
    assert_eq!(
        saves(&st, id, "bert", None, recipe("Milk", 1, 72.0)).await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, id, "bert", Action::Submit, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, id, "anna", Action::Reject, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, id, "bert", Action::Submit, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, id, "anna", Action::Approve, "test").await,
        StatusCode::OK
    );
    let d = look(&st, id).await;
    let of = |i: usize| {
        (
            d["versions"][i]["version"].clone(),
            d["versions"][i]["status"].clone(),
        )
    };
    assert_eq!(of(0), (json!("1.1.0"), json!("approved")));
    assert_eq!(of(1), (json!("1.0.0"), json!("superseded")));

    let c = connect(&st).await.expect("connection");
    for sql in [
        "UPDATE recipe_version SET definition = '{}' WHERE version = '1.0.0'",
        "UPDATE recipe_version SET approved_by = 'x' WHERE version = '1.1.0'",
        "DELETE FROM recipe_version",
    ] {
        assert!(c.execute(sql, &[]).await.is_err(), "{sql}");
    }

    // One approved recipe per place in the PLC.
    let second = make(&st, "anna", recipe("Cream", 1, 65.0)).await;
    assert_eq!(
        does(&st, second, "anna", Action::Submit, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, second, "bert", Action::Approve, "test").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        does(&st, id, "bert", Action::Withdraw, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, second, "bert", Action::Approve, "test").await,
        StatusCode::OK
    );

    // Without the rule the author may approve; a recipe with only a draft can go.
    let off = Json(Settings { four_eyes: false });
    let r = settings(State(st.clone()), headers("anna"), off).await;
    assert!(r.is_ok());
    let own = make(&st, "anna", recipe("Whey", 2, 65.0)).await;
    assert_eq!(
        does(&st, own, "anna", Action::Submit, "").await,
        StatusCode::OK
    );
    assert_eq!(
        does(&st, own, "anna", Action::Approve, "test").await,
        StatusCode::OK
    );
    let gone = make(&st, "anna", recipe("Try", 3, 65.0)).await;
    assert_eq!(
        does(&st, gone, "anna", Action::Discard, "").await,
        StatusCode::OK
    );
    let r = detail(State(st.clone()), headers("anna"), Path(gone)).await;
    assert_eq!(r.into_response().status(), StatusCode::NOT_FOUND);
}

fn plc_values(st: &St, values: &[(&str, &str, Value)]) {
    let tag = |(name, address, v): &(&str, &str, Value)| TagInfo {
        name: (*name).into(),
        device: "PLC1".into(),
        address: (*address).into(),
        data_type: match v {
            Value::Real(_) => DataType::Real,
            _ => DataType::Int,
        },
        writable: true,
        internal: false,
        sim_only: true,
        operate: None,
        historize: false,
        publish: false,
        parameter: true,
        unit: Some("°C".into()),
        description: "From the PLC".into(),
        description_i18n: Default::default(),
        alarms: Vec::new(),
        role: None,
    };
    st.live
        .install(values.iter().map(tag).collect(), &[], Some(1));
    let updates = values.iter().map(|(name, _, v)| TagUpdate {
        device: "PLC1".into(),
        tag: (*name).into(),
        sample: Sample {
            value: Some(v.clone()),
            quality: Quality::Good,
            timestamp: chrono::Utc::now(),
        },
    });
    st.live.apply(Arc::new(updates.collect()));
}

async fn take(st: &St, slots: Vec<i32>) -> serde_json::Value {
    let req = FromPlc {
        unit: "WW200500".into(),
        slots,
    };
    body(
        from_plc(State(st.clone()), headers("anna"), Json(req))
            .await
            .into_response(),
    )
    .await
}

#[tokio::test]
async fn takes_over_from_the_plc_and_sees_what_differs() {
    let Some(st) = bench("plc", true).await else {
        return;
    };
    let real = |v| {
        (
            "WW200500_Recipes.Recipe01_Temp_SP",
            "DB10.DBD2:REAL",
            Value::Real(v),
        )
    };
    let pumps = (
        "WW200500_Recipes.Recipe01_Pumps",
        "DB10.DBW0",
        Value::Int(2),
    );
    plc_values(&st, &[real(72.4), pumps.clone()]);
    assert_eq!(take(&st, vec![1]).await["new"], 1);
    assert_eq!(take(&st, vec![1]).await["same"], 1);
    let id = body(
        list(State(st.clone()), headers("anna"))
            .await
            .into_response(),
    )
    .await["recipes"][0]["id"]
        .as_i64()
        .expect("id");
    let d = look(&st, id).await["versions"][0]["definition"]["parameters"].clone();
    assert_eq!(
        (d[0]["name"].clone(), d[0]["value"].clone()),
        (json!("Pumps"), json!(2)),
        "in the order of the addresses"
    );
    assert_eq!(d[1]["value"], json!(72.4));

    does(&st, id, "anna", Action::Submit, "").await;
    does(&st, id, "bert", Action::Approve, "test").await;
    let version_id = look(&st, id).await["versions"][0]["id"]
        .as_i64()
        .expect("id");
    let req = DownloadReq {
        version_id,
        reason: "test".into(),
    };
    let propose = |st: St| async move {
        proposal(
            &st,
            &headers("anna"),
            id,
            &DownloadReq {
                version_id,
                reason: "test".into(),
            },
        )
        .await
        .map_err(|r| r.status())
    };
    assert_eq!(
        propose(st.clone()).await,
        Err(StatusCode::CONFLICT),
        "equal"
    );
    plc_values(&st, &[real(70.0), pumps]);
    let (reason, changes) = propose(st.clone()).await.expect("proposal");
    assert_eq!(reason, "WW200500/Recipe 01 1.0.0: test");
    assert_eq!(
        changes,
        [("WW200500_Recipes.Recipe01_Temp_SP".into(), "72.4".into())]
    );
    let r = proposal(&st, &headers("operator"), id, &req).await;
    assert_eq!(r.map_err(|r| r.status()), Err(StatusCode::FORBIDDEN));

    // What changed in the PLC comes back as the next version, with the rest of the recipe kept.
    assert_eq!(take(&st, vec![1]).await["changed"], 1);
    assert_eq!(look(&st, id).await["versions"][0]["version"], "1.1.0");

    // The same against a real PLC.
    let Some(real_plc) = bench("real", false).await else {
        return;
    };
    let id = make(&real_plc, "anna", recipe("Milk", 1, 70.0)).await;
    let r = proposal(&real_plc, &headers("anna"), id, &req).await;
    assert_eq!(r.map_err(|r| r.status()), Err(StatusCode::FORBIDDEN));
}

#[tokio::test]
async fn an_export_goes_into_another_environment() {
    let (Some(a), Some(b)) = (bench("from", false).await, bench("to", false).await) else {
        return;
    };
    make(&a, "anna", recipe("Milk", 1, 70.0)).await;
    make(&a, "anna", recipe("Cream", 2, 65.0)).await;
    let q = Query(ExportQuery { ids: String::new() });
    let file = body(
        export(State(a.clone()), headers("anna"), q)
            .await
            .into_response(),
    )
    .await;
    let load = |mut v: serde_json::Value, temp: Option<f64>| {
        let b = b.clone();
        if let Some(t) = temp {
            v["recipes"][0]["definition"]["parameters"][0]["value"] = json!(t);
        }
        async move {
            let f: File = serde_json::from_value(v).expect("file");
            body(
                import(State(b), headers("bert"), Json(f))
                    .await
                    .into_response(),
            )
            .await
        }
    };
    assert_eq!(load(file.clone(), None).await["new"], 2);
    assert_eq!(load(file.clone(), None).await["same"], 2);
    let r = load(file, Some(71.0)).await;
    assert_eq!(r["busy"], json!(["WW200500/Milk"]), "its draft stays");
}
