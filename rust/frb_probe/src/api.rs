use flutter_rust_bridge::frb;
use telegram_core::{methods::is_allowed, Env, Kind};

#[frb(sync)]
pub fn probe_version() -> String {
    format!("probe {}", env!("CARGO_PKG_VERSION"))
}

/// Not `sync`: the async path has its own per-library state to keep apart.
/// Reaches the core without touching the network.
pub fn probe_core() -> bool {
    !is_allowed(Env::Prod, Kind::Account, 0)
}
