//! From an error text to a cause a person understands.
//!
//! The codes are fixed: the page has a sentence for each (`system.cause.<code>`), and the
//! raw text stays in the event's details for whoever wants to look further.

/// Cause of a failed connection or query, from the error text of PostgreSQL, the network
/// or the PLC driver.
pub fn classify(error: &str) -> &'static str {
    let e = error.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["the votes do not answer"]) {
        "votes"
    } else if has(&["certificate", "no encryption", "tls handshake"]) {
        "certificate"
    } else if has(&[
        "password authentication failed",
        "no pg_hba.conf entry",
        "role \"",
        "permission denied",
    ]) {
        "login"
    } else if has(&["no space left", "could not extend file", "disk full"]) {
        "disk_full"
    } else if has(&[
        "read-only transaction",
        "in recovery",
        "starting up",
        "shutting down",
        "not yet accepting connections",
        "terminating connection due to administrator command",
    ]) {
        "db_restart"
    } else if has(&["connection refused"]) {
        "refused"
    } else if has(&[
        "no route to host",
        "network is unreachable",
        "name or service not known",
        "failed to lookup address",
        "temporary failure in name resolution",
    ]) {
        "network"
    } else if has(&[
        "does not answer",
        "timed out",
        "timeout",
        "deadline has elapsed",
    ]) {
        "timeout"
    } else if has(&[
        "connection reset",
        "connection closed",
        "broken pipe",
        "unexpected eof",
    ]) {
        "closed"
    } else if has(&["too many clients", "remaining connection slots"]) {
        "too_many_connections"
    } else if has(&["error connecting to server", "connect failed"]) {
        "unreachable"
    } else {
        "unknown"
    }
}

/// What to check first, in English, for the message in the journal.
pub fn advice(cause: &str) -> &'static str {
    match cause {
        "votes" => "at least two of the three votes must run and be reachable from here",
        "login" => "check the database password and pg_hba.conf",
        "certificate" => {
            "run `skipper-fleet apply` and check the clocks; certificates or encryption do not match"
        }
        "disk_full" => "free disk space on the database server",
        "db_restart" => "the database is restarting or read-only; wait or check its server",
        "refused" => "the database is not running or listens on another port",
        "network" => "check the network and the address",
        "timeout" => "the database or the network is slow or gone; check both",
        "closed" => "the connection was broken off; check the database server and the network",
        "too_many_connections" => "the database has no free connections",
        "unreachable" => "the database server cannot be reached: not running, or the network",
        _ => "see the details",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_texts() {
        for text in [
            "error performing TLS handshake: invalid peer certificate: UnknownIssuer",
            "FATAL: no pg_hba.conf entry for host \"192.0.2.1\", user \"skipper\", database \"x\", no encryption",
        ] {
            assert_eq!(classify(text), "certificate");
        }
        assert_eq!(
            classify("error connecting to server: Connection refused (os error 111)"),
            "refused"
        );
        assert_eq!(
            classify("configuration database does not answer"),
            "timeout"
        );
        assert_eq!(
            classify("db error: FATAL: password authentication failed for user \"skipper\""),
            "login"
        );
        assert_eq!(
            classify("db error: ERROR: could not extend file: No space left on device"),
            "disk_full"
        );
        assert_eq!(
            classify("db error: FATAL: the database system is shutting down"),
            "db_restart"
        );
        assert_eq!(classify("No route to host (os error 113)"), "network");
        assert_eq!(classify("connection closed"), "closed");
        assert_eq!(
            classify("connect failed: error connecting to server"),
            "unreachable"
        );
        assert_eq!(
            classify("the votes do not answer: 192.0.2.1:2379: Connection refused"),
            "votes"
        );
        assert_eq!(classify("something else"), "unknown");
    }
}
