//! Version 3 against the SNMP server of net-snmp, with every kind of login and encryption.
//! Skipped when `snmpd` is not installed (`apt install snmpd`).

use skipper_snmp::address::parse_oid;
use skipper_snmp::settings::{Login, Privacy, Version};
use skipper_snmp::value::Raw;
use skipper_snmp::{Session, SnmpError, SnmpSettings};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const PASSWORD: &str = "login-password";
const PRIVACY: &str = "other-password";
const LOGINS: [(Login, &str); 4] = [
    (Login::Md5, "MD5"),
    (Login::Sha1, "SHA"),
    (Login::Sha256, "SHA-256"),
    (Login::Sha512, "SHA-512"),
];

struct Server {
    process: Child,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn run(snmpd: &str, dir: &Path, port: u16) -> Child {
    let state = dir.join("state");
    Command::new(snmpd)
        .args(["-f", "-Lf", "/dev/null", "-C", "-c"])
        .arg(dir.join("snmpd.conf"))
        .arg(format!("udp:127.0.0.1:{port}"))
        .env("SNMP_PERSISTENT_DIR", state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("snmpd")
}

fn settings(port: u16, user: &str) -> SnmpSettings {
    let mut s = SnmpSettings::new(format!("127.0.0.1:{port}"));
    s.version = Version::V3;
    s.user = user.into();
    s.password = PASSWORD.into();
    s.privacy_password = PRIVACY.into();
    s.timeout_ms = 1000;
    s
}

async fn name(s: &mut Session) -> Result<Vec<Raw>, SnmpError> {
    s.get(&[parse_oid("1.3.6.1.2.1.1.5.0").expect("oid")]).await
}

#[tokio::test]
async fn logins_and_encryption() {
    let places = ["/usr/sbin/snmpd", "/usr/local/sbin/snmpd"];
    let Some(snmpd) = places.into_iter().find(|p| Path::new(p).exists()) else {
        eprintln!("snmpd not installed, skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("skipper-snmpd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("state")).expect("dir");
    let free = std::net::UdpSocket::bind("127.0.0.1:0").expect("port");
    let port = free.local_addr().expect("port").port();
    drop(free);
    let mut conf = String::from("sysName demo\n");
    for (i, (_, login)) in LOGINS.iter().enumerate() {
        for (p, privacy) in [("aes", "AES"), ("des", "DES")] {
            let user = format!("{p}{i}");
            conf += &format!("createUser {user} {login} {PASSWORD} {privacy} {PRIVACY}\n");
            conf += &format!("rouser {user} auth\n");
        }
    }
    std::fs::write(dir.join("snmpd.conf"), conf).expect("conf");
    let mut server = Server {
        process: run(snmpd, &dir, port),
        dir: dir.clone(),
    };
    let demo = Ok(vec![Raw::Text(b"demo".to_vec())]);
    // Wait until it listens.
    for _ in 0..20 {
        if Session::connect(&settings(port, "aes2")).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for (i, (login, _)) in LOGINS.iter().enumerate() {
        for (p, privacy) in [
            ("aes", Privacy::Aes128),
            ("des", Privacy::Des),
            ("aes", Privacy::None),
        ] {
            let mut set = settings(port, &format!("{p}{i}"));
            (set.login, set.privacy) = (*login, privacy);
            let mut s = Session::connect(&set).await.expect("connect");
            assert_eq!(name(&mut s).await, demo, "{login:?} {privacy:?}");
        }
    }

    for change in [
        (|s| s.password = "wrong-password".into()) as fn(&mut SnmpSettings),
        |s| s.user = "nobody".into(),
        |s| s.privacy_password = "wrong-password".into(),
    ] {
        let mut set = settings(port, "aes2");
        change(&mut set);
        let mut s = Session::connect(&set).await.expect("connect");
        let e = name(&mut s).await;
        // To a wrong password for the encryption the server has no answer it can send.
        assert!(
            matches!(e, Err(SnmpError::Login | SnmpError::Silent)),
            "{e:?}"
        );
    }

    // The device starts again: its clock is another one, the connection goes on.
    let mut s = Session::connect(&settings(port, "aes2"))
        .await
        .expect("connect");
    assert_eq!(name(&mut s).await, demo);
    let _ = server.process.kill();
    let _ = server.process.wait();
    server.process = run(snmpd, &dir, port);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(name(&mut s).await, demo, "after a restart");
}
