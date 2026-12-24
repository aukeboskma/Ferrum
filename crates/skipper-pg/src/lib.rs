//! Connections to PostgreSQL.
//!
//! A database can run on two servers, of which one accepts changes. Name both in the
//! connection string: `host=192.0.2.1,192.0.2.2 user=...`. [`connect`] tries them at the same
//! time and takes the one that accepts changes, so a server that is off costs no time.
//!
//! With `sslmode=verify-full sslrootcert=<file>` the connection is encrypted, see [`tls`].
//!
//! It also sets limits when the connection string has none, because a server that lost its
//! power or network says nothing: without them a call would wait for many minutes.

use futures_util::future::{select_ok, FutureExt};
use std::time::Duration;
use tokio_postgres::config::{Host, TargetSessionAttrs};
use tokio_postgres::{Client, Config, Connection, Error, Socket};

mod tls;
pub use tls::TlsStream;

const CONNECT: Duration = Duration::from_secs(5);
/// Unanswered on the network for this long: the connection is lost.
const SILENCE: Duration = Duration::from_secs(6);

pub type Connected = (Client, Connection<Socket, TlsStream>);

/// Connect with a libpq-style connection string or URL. The caller has to run the connection.
pub async fn connect(conn: &str) -> Result<Connected, Error> {
    let (conn, tls) = tls::take(conn);
    let mut config = with_limits(conn.parse()?);
    config.ssl_mode(tls.mode());
    let each = split(&config);
    if each.is_empty() {
        return config.connect(tls).await;
    }
    let tries = each.iter().map(|c| c.connect(tls.clone()).boxed());
    select_ok(tries).await.map(|(connected, _)| connected)
}

fn with_limits(mut c: Config) -> Config {
    if c.get_connect_timeout().is_none() {
        c.connect_timeout(CONNECT);
    }
    if c.get_tcp_user_timeout().is_none() {
        c.tcp_user_timeout(SILENCE);
    }
    if c.get_keepalives_interval().is_none() && c.get_keepalives_retries().is_none() {
        c.keepalives_idle(Duration::from_secs(2));
        c.keepalives_interval(Duration::from_secs(2));
        c.keepalives_retries(2);
    }
    c
}

/// One configuration per server; empty when there is only one server.
fn split(c: &Config) -> Vec<Config> {
    let hosts = c.get_hosts();
    if hosts.len() < 2 || !c.get_hostaddrs().is_empty() {
        return Vec::new();
    }
    let ports = c.get_ports();
    hosts
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let mut one = Config::new();
            match host {
                Host::Tcp(h) => one.host(h),
                #[cfg(unix)]
                Host::Unix(p) => one.host_path(p),
            };
            if let Some(p) = ports.get(i).or(ports.first()) {
                one.port(*p);
            }
            if let Some(v) = c.get_user() {
                one.user(v);
            }
            if let Some(v) = c.get_password() {
                one.password(v);
            }
            if let Some(v) = c.get_dbname() {
                one.dbname(v);
            }
            if let Some(v) = c.get_options() {
                one.options(v);
            }
            if let Some(v) = c.get_application_name() {
                one.application_name(v);
            }
            if let Some(v) = c.get_connect_timeout() {
                one.connect_timeout(*v);
            }
            if let Some(v) = c.get_tcp_user_timeout() {
                one.tcp_user_timeout(*v);
            }
            one.ssl_mode(c.get_ssl_mode())
                .ssl_negotiation(c.get_ssl_negotiation())
                .channel_binding(c.get_channel_binding())
                .keepalives(c.get_keepalives())
                .keepalives_idle(c.get_keepalives_idle())
                .target_session_attrs(match c.get_target_session_attrs() {
                    // The copy refuses changes.
                    TargetSessionAttrs::Any => TargetSessionAttrs::ReadWrite,
                    other => other,
                });
            if let Some(v) = c.get_keepalives_interval() {
                one.keepalives_interval(v);
            }
            if let Some(v) = c.get_keepalives_retries() {
                one.keepalives_retries(v);
            }
            one
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_server_stays_as_it_is() {
        let c = with_limits("host=a user=u".parse().expect("config"));
        assert!(split(&c).is_empty());
        assert_eq!(c.get_connect_timeout(), Some(&CONNECT));
        assert_eq!(c.get_target_session_attrs(), TargetSessionAttrs::Any);
        let own = "host=a connect_timeout=9 tcp_user_timeout=1000";
        let c = with_limits(own.parse().expect("config"));
        assert_eq!(c.get_connect_timeout(), Some(&Duration::from_secs(9)));
        assert_eq!(c.get_tcp_user_timeout(), Some(&Duration::from_secs(1)));
    }

    #[test]
    fn two_servers_want_the_one_that_accepts_changes() {
        let text = "host=a,b port=5432,5433 user=u password=p dbname=d options='-csearch_path=x'";
        let two = split(&with_limits(text.parse().expect("config")));
        assert_eq!(two.len(), 2);
        assert_eq!(two[1].get_hosts(), [Host::Tcp("b".into())]);
        assert_eq!(two[1].get_ports(), [5433]);
        for c in &two {
            assert_eq!(c.get_target_session_attrs(), TargetSessionAttrs::ReadWrite);
            assert_eq!((c.get_user(), c.get_dbname()), (Some("u"), Some("d")));
            assert_eq!(c.get_options(), Some("-csearch_path=x"));
        }
        let url = "postgres://u:p@a:1,b:2/d";
        let two = split(&with_limits(url.parse().expect("config")));
        assert_eq!(
            (two[0].get_ports(), two[1].get_ports()),
            (&[1][..], &[2][..])
        );
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn a_server_that_is_off_costs_no_time() {
        let Ok(base) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        // 192.0.2.0/24 never answers.
        for two in [
            format!("host=192.0.2.1 {base}"),
            format!("{base} host=192.0.2.1"),
        ] {
            let begin = std::time::Instant::now();
            let (client, connection) = connect(&two).await.expect("connect");
            tokio::spawn(connection);
            assert!(begin.elapsed() < Duration::from_secs(2));
            client.query_one("SELECT 1", &[]).await.expect("query");
        }
        let begin = std::time::Instant::now();
        let none = connect("host=192.0.2.1,192.0.2.2 user=u connect_timeout=1").await;
        assert!(none.is_err());
        assert!(begin.elapsed() < Duration::from_secs(3));
    }
}
