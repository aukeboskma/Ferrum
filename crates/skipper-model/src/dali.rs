//! Settings of a router for DALI lighting. The addresses are in `skipper-dali`.

use serde::{Deserialize, Serialize};
use skipper_dali::LinkConfig;
use std::time::Duration;

/// One connection to a router. It answers for all routers it works together with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaliSettings {
    /// IP address or host name, optionally with `:port`.
    pub address: String,
    /// How long the lamps take to change after a command.
    #[serde(default = "fade")]
    pub fade_ms: u64,
    #[serde(default = "timeout")]
    pub timeout_ms: u64,
}

fn fade() -> u64 {
    700
}

fn timeout() -> u64 {
    3000
}

impl DaliSettings {
    pub fn link(&self) -> LinkConfig {
        let mut link = LinkConfig::new(&self.address);
        link.fade = Duration::from_millis(self.fade_ms);
        link.request_timeout = Duration::from_millis(self.timeout_ms.max(100));
        link
    }
}
