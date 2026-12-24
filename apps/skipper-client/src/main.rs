//! Skipper client: shows the web screens of a Skipper server full screen on every monitor.
//!
//! There are no screens of its own. On monitor N (counted from left to right) it opens
//! `/station?station=<this PC>&screen=N`; what is on it is set up in Skipper on `/stations`.
//! The client does what a browser cannot: a window on every monitor, starting with Windows,
//! alarm sound without a click first, and going to the other server when one fails.
//!
//! ```text
//! skipper-client.exe              start
//! skipper-client.exe --setup      open the settings first (also on a locked workstation)
//! skipper-client.exe --config X   another settings file
//! skipper-client.exe --updated    an update starts it: wait for the old program to go
//! ```
#![cfg_attr(windows, windows_subsystem = "windows")]
// The logic without Windows calls is tested on every platform but only used on Windows.
#![cfg_attr(not(windows), allow(dead_code))]

mod config;
mod discovery;
mod fetch;
mod monitors;
mod old_name;
mod servers;
mod update;
mod version;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "skipper-client is a Windows program; elsewhere open /station?station=NAME&screen=1 in a browser"
    );
    std::process::exit(2);
}
