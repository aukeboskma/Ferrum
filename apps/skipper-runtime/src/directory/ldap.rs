//! What Skipper asks a domain controller: is this password right, and which groups is the
//! user in. Always over TLS, and always as the user: no service account is needed.

use super::{Fail, Found, Settings, Transport};
use crate::auth::Role;
use ldap3::{ldap_escape, Ldap, LdapConnAsync, LdapConnSettings, LdapError, Scope, SearchEntry};
use rustls::pki_types::{pem::PemObject, CertificateDer};
use std::sync::Arc;
use std::time::Duration;

const CONNECT_WAIT: Duration = Duration::from_secs(4);
const ANSWER_WAIT: Duration = Duration::from_secs(6);
/// "Member of this group, also by way of other groups" in Active Directory.
const IN_CHAIN: &str = "1.2.840.113556.1.4.1941";

/// TLS that trusts only the certificates in `pem`.
fn tls(pem: &str) -> Result<rustls::ClientConfig, String> {
    let mut roots = rustls::RootCertStore::empty();
    for c in CertificateDer::pem_slice_iter(pem.as_bytes()) {
        let c = c.map_err(|e| format!("certificate: {e}"))?;
        roots.add(c).map_err(|e| format!("certificate: {e}"))?;
    }
    if roots.is_empty() {
        return Err("certificate: no PEM certificate found".into());
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

pub fn check_certificate(pem: &str) -> Result<(), String> {
    tls(pem).map(|_| ())
}

/// `DC=example,DC=lan` for `example.lan`.
pub fn base_dn(domain: &str) -> String {
    let parts: Vec<String> = domain.split('.').map(|p| format!("DC={p}")).collect();
    parts.join(",")
}

async fn connect(s: &Settings, server: &str) -> Result<Ldap, String> {
    let mut set = LdapConnSettings::new().set_conn_timeout(CONNECT_WAIT);
    if !s.ca_pem.trim().is_empty() {
        set = set.set_config(Arc::new(tls(&s.ca_pem)?));
    }
    let url = match s.transport {
        Transport::Ldaps => format!("ldaps://{server}"),
        Transport::StartTls => {
            set = set.set_starttls(true);
            format!("ldap://{server}")
        }
    };
    let (conn, ldap) = LdapConnAsync::with_settings(set, &url)
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        if let Err(e) = conn.drive().await {
            tracing::debug!(error = %e, "connection with the domain controller ended");
        }
    });
    Ok(ldap)
}

/// Why the domain controller refuses. It only tells more once the password was right.
fn refused(text: &str) -> Fail {
    let code = text
        .split("data ")
        .nth(1)
        .and_then(|r| r.split(|c: char| !c.is_ascii_hexdigit()).next());
    match code {
        Some("532" | "773") => Fail::Expired,
        _ => Fail::Wrong,
    }
}

async fn bind(ldap: &mut Ldap, dn: &str, password: &str) -> Result<(), Fail> {
    let r = ldap.with_timeout(ANSWER_WAIT).simple_bind(dn, password);
    let r = r.await.map_err(unavailable)?;
    match r.rc {
        0 => Ok(()),
        // Invalid credentials.
        49 => Err(refused(&r.text)),
        _ => Err(Fail::Unavailable(r.to_string())),
    }
}

fn unavailable(e: LdapError) -> Fail {
    Fail::Unavailable(e.to_string())
}

async fn search(
    ldap: &mut Ldap,
    base: &str,
    filter: &str,
    attrs: Vec<&str>,
) -> Result<Vec<SearchEntry>, Fail> {
    let (rows, _) = ldap
        .with_timeout(ANSWER_WAIT)
        .search(base, Scope::Subtree, filter, attrs)
        .await
        .and_then(|r| r.success())
        .map_err(unavailable)?;
    // A domain also answers with references to its other parts.
    let own = rows
        .into_iter()
        .filter(|r| !r.is_ref() && !r.is_intermediate());
    Ok(own.map(SearchEntry::construct).collect())
}

fn first(e: &SearchEntry, name: &str) -> String {
    let hit = e.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
    hit.and_then(|(_, v)| v.first())
        .cloned()
        .unwrap_or_default()
}

/// Check a password and look the user up. `Ok` also without a role: see [`Found::role`].
pub async fn login(s: &Settings, typed: &str, password: &str) -> Result<Found, Fail> {
    // A bind with an empty password is an anonymous one, and succeeds for everybody.
    if password.is_empty() || typed.is_empty() {
        return Err(Fail::Wrong);
    }
    let mut errors = Vec::new();
    for server in &s.servers {
        let mut ldap = match connect(s, server).await {
            Ok(l) => l,
            Err(e) => {
                errors.push(format!("{server}: {e}"));
                continue;
            }
        };
        let r = ask(&mut ldap, s, typed, password).await;
        let _ = ldap.with_timeout(Duration::from_secs(1)).unbind().await;
        match r {
            Err(Fail::Unavailable(e)) => errors.push(format!("{server}: {e}")),
            r => return r,
        }
    }
    Err(Fail::Unavailable(errors.join("; ")))
}

async fn ask(ldap: &mut Ldap, s: &Settings, typed: &str, password: &str) -> Result<Found, Fail> {
    let base = base_dn(&s.domain);
    let (attribute, login) = if typed.contains('@') {
        ("userPrincipalName", typed.to_string())
    } else {
        ("sAMAccountName", format!("{typed}@{}", s.domain))
    };
    bind(ldap, &login, password).await?;
    let filter = format!(
        "(&(objectCategory=person)(objectClass=user)({attribute}={}))",
        ldap_escape(typed)
    );
    let attrs = vec!["sAMAccountName", "displayName"];
    let mut users = search(ldap, &base, &filter, attrs).await?;
    let (Some(user), true) = (users.pop(), users.is_empty()) else {
        return Err(Fail::Wrong);
    };
    // The name that was typed can mean somebody else to the domain controller than to the
    // search above (an e-mail address, an account of a trusted domain). The password must
    // belong to exactly the account that was found.
    bind(ldap, &user.dn, password).await?;

    let (mut role, mut groups, mut unknown) = (None::<Role>, Vec::new(), Vec::new());
    let mut custom_role = None;
    for g in &s.groups {
        let name = ldap_escape(&g.name);
        let filter = format!("(&(objectCategory=group)(|(sAMAccountName={name})(cn={name})))");
        let found = search(ldap, &base, &filter, vec!["cn"]).await?;
        if found.is_empty() {
            unknown.push(g.name.clone());
        }
        let mut member = false;
        for e in found {
            let filter = format!(
                "(&(sAMAccountName={})(memberOf:{IN_CHAIN}:={}))",
                ldap_escape(first(&user, "sAMAccountName")),
                ldap_escape(e.dn.as_str())
            );
            member |= !search(ldap, &base, &filter, vec!["cn"]).await?.is_empty();
        }
        if member {
            groups.push(g.name.clone());
            if role < Some(g.role) {
                role = Some(g.role);
                custom_role = g.custom_role.clone();
            }
        }
    }
    let name = first(&user, "sAMAccountName").to_lowercase();
    if name.is_empty() {
        return Err(Fail::Wrong);
    }
    Ok(Found {
        name,
        full_name: first(&user, "displayName"),
        role,
        custom_role,
        groups,
        unknown_groups: unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_and_answers() {
        assert_eq!(base_dn("plant.example.lan"), "DC=plant,DC=example,DC=lan");
        let text = |c: &str| {
            format!("80090308: LdapErr: DSID-0C0903A9, comment: AcceptSecurityContext error, data {c}, v1db1")
        };
        assert_eq!(refused(&text("532")), Fail::Expired);
        assert_eq!(refused(&text("773")), Fail::Expired);
        assert_eq!(refused(&text("52e")), Fail::Wrong);
        assert_eq!(refused(""), Fail::Wrong);
        assert!(check_certificate("nonsense").is_err());
    }
}
