use super::*;
use crate::test_support::{body, headers, state};

fn settings() -> Settings {
    Settings {
        enabled: true,
        domain: "Example.LAN. ".into(),
        servers: vec![" dc1.example.lan ".into(), String::new()],
        groups: vec![Group {
            name: " SCADA-Operators".into(),
            role: Role::Operator,
            custom_role: None,
        }],
        ..Default::default()
    }
    .tidy()
}

#[test]
fn names() {
    assert_eq!(bare(" EXAMPLE\\Jan ", "example.lan"), "jan");
    assert_eq!(bare("jan@Example.lan", "example.lan"), "jan");
    assert_eq!(
        bare("j.jansen@example.com", "example.lan"),
        "j.jansen@example.com"
    );
}

#[test]
fn settings_are_checked() {
    let ok = settings();
    assert_eq!((ok.domain.as_str(), ok.servers.len()), ("example.lan", 1));
    assert_eq!(ok.check(), Ok(()));
    let bad = |f: fn(&mut Settings)| {
        let mut s = settings();
        f(&mut s);
        s.check().is_err()
    };
    assert!(bad(|s| s.domain = "EXAMPLE".into()));
    assert!(bad(|s| s.servers = vec!["dc1/evil".into()]));
    assert!(bad(|s| s.servers.clear()));
    assert!(bad(|s| s.groups.clear()));
    assert!(bad(|s| s.hours = 0));
    assert!(bad(|s| s.ca_pem = "x".into()));
    assert_eq!(Settings::default().check(), Ok(()));
}

#[tokio::test]
async fn a_login_counts_for_a_while_and_own_users_come_first() {
    let st = state("unused".into());
    let dir = &st.auth.directory;
    let member = |hours| Member {
        full_name: String::new(),
        role: Role::Operator,
        custom_role: None,
        checked_at: Utc::now(),
        until: Utc::now() + chrono::Duration::hours(hours),
    };
    let members = [("jan", 1), ("piet", -1), ("viewer", 1)];
    dir.set(
        settings(),
        members.map(|(n, h)| (n.to_string(), member(h))).into(),
        ["els".to_string()].into(),
    );
    assert_eq!(st.auth.role_of("jan"), Some(Role::Operator));
    assert_eq!(st.auth.role_of("piet"), None, "must log in again");
    assert_eq!(
        st.auth.role_of("viewer"),
        Some(Role::Viewer),
        "own user wins"
    );
    assert!(st
        .auth
        .all_users()
        .contains(&("jan".into(), Role::Operator)));
    // Neither of these reaches a domain controller.
    assert_eq!(verify(&st, "viewer", "wrong").await, Err(Fail::Wrong));
    assert_eq!(verify(&st, "EXAMPLE\\Els", "x").await, Err(Fail::Wrong));
    assert_eq!(count_as(&st, "EXAMPLE\\Jan"), "jan");
}

/// Against a real domain controller. Set `SKIPPER_TEST_AD` to `scripts/test-ad.sh`'s output;
/// skipped otherwise.
#[tokio::test]
async fn domain_controller() {
    let Ok(v) = std::env::var("SKIPPER_TEST_AD") else {
        eprintln!("SKIPPER_TEST_AD not set, skipping");
        return;
    };
    // As `main` does.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let v: serde_json::Value = serde_json::from_str(&v).expect("json");
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let pw = text("password");
    let s = Settings {
        enabled: true,
        domain: text("domain"),
        servers: vec!["127.0.0.1:1".into(), text("server")],
        ca_pem: std::fs::read_to_string(text("ca")).expect("ca"),
        groups: [
            ("SCADA-Operators", Role::Operator),
            ("SCADA-Engineers", Role::Engineer),
            ("Nobody-Knows", Role::Engineer),
        ]
        .map(|(n, role)| Group {
            name: n.into(),
            role,
            custom_role: None,
        })
        .into(),
        ..Default::default()
    };
    assert_eq!(s.check(), Ok(()));
    let role = |f: Result<Found, Fail>| f.map(|f| (f.name, f.role));

    for transport in [Transport::Ldaps, Transport::StartTls] {
        let s = Settings {
            transport,
            ..s.clone()
        };
        let jan = ldap::login(&s, "jan.operator", &pw).await.expect("login");
        assert_eq!(jan.role, Some(Role::Operator));
        assert_eq!(jan.groups, ["SCADA-Operators"]);
        assert_eq!(jan.unknown_groups, ["Nobody-Knows"]);
    }
    let ok = |n: &str, r| Ok((n.to_string(), r));
    let login = |n: &'static str, p: String| {
        let s = s.clone();
        async move { role(ldap::login(&s, n, &p).await) }
    };
    // In the group by way of another group.
    let nested = login("piet.nested", pw.clone()).await;
    assert_eq!(nested, ok("piet.nested", Some(Role::Operator)));
    let both = login("els engineer", pw.clone()).await;
    assert_eq!(
        both,
        ok("els engineer", Some(Role::Engineer)),
        "highest role"
    );
    let none = login("karel.norole", pw.clone()).await;
    assert_eq!(none, ok("karel.norole", None));
    for (name, p) in [
        ("jan.operator", "wrong".to_string()),
        ("jan.operator", String::new()),
        ("uit.gezet", pw.clone()),
        ("nobody", pw.clone()),
        ("*", pw.clone()),
        ("jan*", pw.clone()),
    ] {
        assert_eq!(login(name, p).await, Err(Fail::Wrong), "{name}");
    }
    // Without the right certificate nothing is sent.
    let mut no_ca = s.clone();
    no_ca.ca_pem.clear();
    let r = ldap::login(&no_ca, "jan.operator", &pw).await;
    assert!(matches!(r, Err(Fail::Unavailable(_))), "{r:?}");
}

/// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
#[tokio::test]
async fn settings_are_stored_and_end_old_logins() {
    let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
        eprintln!("SKIPPER_TEST_PG not set, skipping");
        return;
    };
    let schema = "directory_test";
    let admin = skipper_historian::connect(&conn).await.expect("connect");
    let fresh = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}");
    admin.batch_execute(&fresh).await.expect("schema");
    let mut st = state("unused".into());
    let inner = Arc::get_mut(&mut st).expect("one owner");
    inner.config_conn = Some(format!("{conn} options='-c search_path={schema}'"));

    let put = |s: Settings, who: &'static str| save(State(st.clone()), headers(who), Json(s));
    assert_eq!(
        put(settings(), "viewer").await.status(),
        StatusCode::FORBIDDEN
    );
    body(put(settings(), "engineer").await).await;
    let c = connect(&st).await.expect("connect");
    let member = Member {
        full_name: "Jan".into(),
        role: Role::Operator,
        custom_role: None,
        checked_at: Utc::now(),
        until: Utc::now() + chrono::Duration::hours(1),
    };
    store_member(&st, "jan", &member, &[]).await.expect("store");
    load(&st, &c).await.expect("load");
    assert_eq!(st.auth.role_of("jan"), Some(Role::Operator));

    // Other hours: who is logged in stays so. Other groups: everybody logs in again.
    let mut other = settings();
    other.hours = 8;
    body(put(other.clone(), "engineer").await).await;
    assert_eq!(st.auth.role_of("jan"), Some(Role::Operator));
    other.groups[0].role = Role::Viewer;
    body(put(other.clone(), "engineer").await).await;
    assert_eq!(st.auth.role_of("jan"), None);
    let shown = body(show(State(st.clone()), headers("engineer")).await).await;
    assert_eq!(shown, json!(other));
    let drop = format!("DROP SCHEMA {schema} CASCADE");
    admin.batch_execute(&drop).await.expect("drop");
}
