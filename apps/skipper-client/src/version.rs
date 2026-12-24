//! Which version this is. A server reads it from the program file when an engineer puts a new
//! client ready (`apps/skipper-runtime/src/client_program.rs`), so the form stays the same.

static MARK: &str = concat!(
    "skipper-client-version:",
    env!("SKIPPER_CLIENT_VERSION"),
    "\0"
);

/// Such as `0.1.0+r512.gabcdef0`: higher for every commit.
pub fn version() -> &'static str {
    // Through `black_box`, so the compiler keeps the text in one piece.
    std::hint::black_box(MARK)
        .split_once(':')
        .map_or("", |(_, v)| v.trim_end_matches('\0'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn has_a_version() {
        assert!(super::version().starts_with(env!("CARGO_PKG_VERSION")));
    }
}
