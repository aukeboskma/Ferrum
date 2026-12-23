//! Semantic Versioning (<https://semver.org>) for Skipper.
//!
//! Two things carry a version:
//!
//! * the Skipper software itself (workspace version in `Cargo.toml`), and
//! * every engineering object (template, instance, script). An object version
//!   is bumped when the object is changed and deployed, so the runtime can
//!   always report which version of an object is running and the audit log can
//!   show what changed between versions.
//!
//! The rule for objects mirrors the rule for code:
//!
//! * MAJOR: an incompatible change (an attribute removed or renamed, a data type changed).
//! * MINOR: a compatible addition (a new attribute, a new alarm).
//! * PATCH: a change without interface impact (description, limits, scaling).

pub use semver::Version;

/// Kind of change made to an object, used to compute its next version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    Patch,
    Minor,
    Major,
}

/// The version that follows `current` for a change of the given kind.
/// Pre-release and build metadata are dropped. A pre-release of the target
/// version is promoted to that release (`1.0.0-rc.1` + patch = `1.0.0`).
pub fn bump(current: &Version, change: ChangeKind) -> Version {
    if !current.pre.is_empty() {
        let promote = match change {
            ChangeKind::Patch => true,
            ChangeKind::Minor => current.patch == 0,
            ChangeKind::Major => current.patch == 0 && current.minor == 0,
        };
        if promote {
            return Version::new(current.major, current.minor, current.patch);
        }
    }
    match change {
        ChangeKind::Major => Version::new(current.major + 1, 0, 0),
        ChangeKind::Minor => Version::new(current.major, current.minor + 1, 0),
        ChangeKind::Patch => Version::new(current.major, current.minor, current.patch + 1),
    }
}

/// Version of the Skipper crates, as compiled.
pub fn skipper_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bumps_follow_semver() {
        let v = Version::parse("1.4.2").unwrap_or_else(|_| Version::new(0, 0, 0));
        assert_eq!(bump(&v, ChangeKind::Patch), Version::new(1, 4, 3));
        assert_eq!(bump(&v, ChangeKind::Minor), Version::new(1, 5, 0));
        assert_eq!(bump(&v, ChangeKind::Major), Version::new(2, 0, 0));
    }

    #[test]
    fn prerelease_is_promoted() {
        let v = Version::parse("1.0.0-rc.1").unwrap_or_else(|_| Version::new(0, 0, 0));
        assert_eq!(bump(&v, ChangeKind::Patch), Version::new(1, 0, 0));
        assert_eq!(bump(&v, ChangeKind::Major), Version::new(1, 0, 0));
        let v = Version::parse("1.2.3-beta").unwrap_or_else(|_| Version::new(0, 0, 0));
        assert_eq!(bump(&v, ChangeKind::Minor), Version::new(1, 3, 0));
    }

    #[test]
    fn crate_version_parses() {
        assert!(skipper_version() > Version::new(0, 0, 0));
    }
}
