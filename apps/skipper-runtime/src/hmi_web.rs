//! Addresses of the display element `web` (a web page inside a process display, see
//! `web/hmi-web.js`). Only engineers save displays; this check keeps the address to
//! something a browser shows as a page: `https://…`, `http://…` or a path of this server.
//! No `javascript:`, `data:` or `file:`, no address with a user name or password in it.

/// `Ok` for an address a `web` element may show, else the reason in Dutch.
pub fn check_url(url: &str) -> Result<(), &'static str> {
    let u = url.trim();
    if u.is_empty() {
        return Ok(()); // not filled in yet: the editor and viewer say so
    }
    if u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("adres bevat spaties of stuurtekens");
    }
    if u.starts_with('/') {
        return if u.starts_with("//") || u.starts_with("/\\") {
            Err("gebruik https:// voor een andere server")
        } else {
            Ok(())
        };
    }
    let lower = u.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return Err("alleen https://, http:// of een pad van deze server (/…)");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return Err("adres zonder server");
    }
    if host.contains('@') {
        return Err("geen gebruikersnaam of wachtwoord in het adres");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_url;

    #[test]
    fn allows_pages_and_own_paths() {
        for u in [
            "",
            "https://grafana.example/d/abc?from={from_ms}&to={to_ms}",
            "http://192.168.10.20/camera.jpg",
            "/trend?tag=TA100100.Niveau",
            "/alarms?object={object}",
        ] {
            assert_eq!(check_url(u), Ok(()), "{u}");
        }
    }

    #[test]
    fn refuses_scripts_and_tricks() {
        for u in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<b>x</b>",
            "file:///etc/passwd",
            "//evil.example/",
            "https://user:pw@example.com/",
            "https:///nohost",
            "https://a b",
        ] {
            assert!(check_url(u).is_err(), "{u}");
        }
    }
}
