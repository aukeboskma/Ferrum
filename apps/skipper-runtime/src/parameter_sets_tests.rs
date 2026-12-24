use super::*;
use crate::test_support::{body, headers, state};
use skipper_core::DataType;
use skipper_model::Operate;
use skipper_s7::{DriverConfig, LinkConfig, S7Driver, ScanGroup, TagDef};
use snap7_server::{DataStore, S7Server, ServerConfig};

fn proposal(tags: &[&str], value: &str) -> Proposal {
    Proposal {
        reason: "Test parameter adjustment".into(),
        changes: tags
            .iter()
            .map(|t| Change {
                tag: (*t).into(),
                value: value.into(),
            })
            .collect(),
    }
}
async fn new_set(st: &St, tags: &[&str], value: &str) -> i64 {
    body(
        create(
            State(st.clone()),
            headers("engineer"),
            Json(proposal(tags, value)),
        )
        .await,
    )
    .await["id"]
        .as_i64()
        .expect("id")
}
async fn finish(st: &St, id: i64) -> serde_json::Value {
    body(execute(State(st.clone()), headers("engineer"), Json(Id { id })).await).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let d =
                body(detail(State(st.clone()), headers("engineer"), Query(Id { id })).await).await;
            if d["status"] != "running" {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("set completed")
}
#[tokio::test]
async fn sets_validate_persist_execute_once_and_stop_on_conflict() {
    let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set: parameter-set database test skipped");
        return;
    };
    let admin = skipper_historian::connect(&base).await.expect("database");
    let schema = format!("param_sets_{}", std::process::id());
    admin
        .batch_execute(&format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"
        ))
        .await
        .expect("schema");
    let st = state(format!("{base} options='-csearch_path={schema}'"));
    let memory = DataStore::new();
    memory.write_bytes(10, 0, &[0, 1, 0, 2, 0, 3]);
    let server = S7Server::bind(ServerConfig {
        bind_addr: "127.0.0.1:0".parse().expect("addr"),
        max_connections: 8,
    })
    .await
    .expect("server");
    let addr = server.local_addr().expect("addr");
    let task = tokio::spawn(server.serve(memory.clone()));
    let mut cfg = DriverConfig::new("PLC1", LinkConfig::new(addr, 0, 2));
    cfg.groups.push(ScanGroup {
        name: "parameters".into(),
        interval: Duration::from_millis(50),
        tags: (0..3)
            .map(|i| {
                TagDef::new(
                    format!("P{i}.SP"),
                    format!("DB10.DBW{}:INT", i * 2).parse().expect("addr"),
                )
            })
            .collect(),
    });
    let d = crate::drivers::Handle::from(S7Driver::spawn(cfg));
    let mut updates = d.subscribe();
    tokio::time::timeout(Duration::from_secs(5), updates.recv())
        .await
        .expect("scan")
        .expect("values");
    // P3 is meant for simulation only, P4 needs a password.
    let tags = (0..5)
        .map(|i| TagInfo {
            name: format!("P{i}.SP"),
            device: "PLC1".into(),
            address: format!("DB10.DBW{}:INT", i * 2),
            data_type: DataType::Int,
            writable: true,
            internal: false,
            sim_only: i == 3,
            operate: (i == 4).then(|| Operate::new("value.write", Confirm::Password)),
            historize: true,
            publish: false,
            parameter: true,
            unit: None,
            description: String::new(),
            description_i18n: Default::default(),
            alarms: vec![],
            role: None,
        })
        .collect();
    st.live
        .install(tags, &[("PLC1".into(), d.clone())], Some(1));
    // A set gives no way around the checks of a single write.
    for (tag, why) in [("P3.SP", "simulation"), ("P4.SP", "password")] {
        let r = create(
            State(st.clone()),
            headers("engineer"),
            Json(proposal(&[tag], "9")),
        )
        .await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        let text = axum::body::to_bytes(r.into_body(), 1024)
            .await
            .expect("body");
        let text = String::from_utf8_lossy(&text);
        assert!(text.contains(why), "{text}");
    }
    // Permission and range checks do not produce writes.
    assert_eq!(
        create(
            State(st.clone()),
            headers("viewer"),
            Json(proposal(&["P0.SP"], "9"))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    body(
        save_rule(
            State(st.clone()),
            headers("engineer"),
            Json(RuleRequest {
                tag: "P0.SP".into(),
                rule: Rule {
                    min: Some(0.),
                    max: Some(20.),
                    role: Role::Engineer,
                },
                reason: "Test bounds".into(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(
        create(
            State(st.clone()),
            headers("engineer"),
            Json(proposal(&["P0.SP"], "21"))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let id = new_set(&st, &["P0.SP"], "9").await;
    assert_eq!(
        memory.read_bytes(10, 0, 2),
        vec![0, 1],
        "preview never writes"
    );
    let done = finish(&st, id).await;
    assert_eq!(done["status"], "completed");
    assert_eq!(done["entries"][0]["readback"]["value"], 9);
    assert_eq!(
        execute(State(st.clone()), headers("engineer"), Json(Id { id }))
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "completed set cannot run twice"
    );
    // Persistence remains visible through a new connection.
    let c = connect(&st).await.expect("connection");
    assert_eq!(
        c.query_one("SELECT status FROM parameter_set WHERE id=$1", &[&id])
            .await
            .expect("row")
            .get::<_, String>(0),
        "completed"
    );
    // A changed second row stops the third; the first remains confirmed.
    let partial = new_set(&st, &["P0.SP", "P1.SP", "P2.SP"], "10").await;
    memory.write_bytes(10, 2, &[0, 7]);
    let result = finish(&st, partial).await;
    assert_eq!(result["status"], "partial");
    assert_eq!(result["entries"][0]["status"], "confirmed");
    assert_eq!(result["entries"][1]["status"], "rejected");
    assert_eq!(result["entries"][2]["status"], "skipped");
    assert_eq!(memory.read_bytes(10, 4, 2), vec![0, 3]);
    // Acknowledged write with different readback is not success.
    let mismatch = new_set(&st, &["P2.SP"], "11").await;
    memory.lock_area(0x84);
    let result = finish(&st, mismatch).await;
    memory.unlock_area(0x84);
    assert_eq!(result["entries"][0]["status"], "mismatch");
    // Rules and deployment are part of the preview.
    let changed = new_set(&st, &["P0.SP"], "12").await;
    body(
        save_rule(
            State(st.clone()),
            headers("engineer"),
            Json(RuleRequest {
                tag: "P0.SP".into(),
                rule: Rule {
                    min: Some(0.),
                    max: Some(15.),
                    role: Role::Engineer,
                },
                reason: "Changed bound".into(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(
        finish(&st, changed).await["entries"][0]["status"],
        "rejected"
    );
    let dep = new_set(&st, &["P2.SP"], "13").await;
    *st.live.deployment.write().expect("deployment") = Some(2);
    assert_eq!(finish(&st, dep).await["entries"][0]["status"], "rejected");
    *st.live.role.write().expect("role") = "standby";
    assert_eq!(
        execute(State(st.clone()), headers("engineer"), Json(Id { id: dep }))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    d.shutdown().await;
    task.abort();
    drop(c);
    admin
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .expect("cleanup");
}
