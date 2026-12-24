//! Puts the version and the icon in the Windows program.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    println!("cargo:rustc-env=SKIPPER_CLIENT_VERSION={}", version());
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        if let Err(e) = winresource::WindowsResource::new()
            .set_icon("../../assets/icon.ico")
            .compile()
        {
            println!("cargo:warning=program without icon: {e}");
        }
    }
}

/// As the packages of the servers have it: `0.1.0+r512.gabcdef0`.
fn version() -> String {
    let base = env!("CARGO_PKG_VERSION");
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_string())
    };
    match (
        git(&["rev-list", "--count", "HEAD"]),
        git(&["rev-parse", "--short=7", "HEAD"]),
    ) {
        (Some(n), Some(id)) => format!("{base}+r{n}.g{id}"),
        _ => base.to_string(),
    }
}
