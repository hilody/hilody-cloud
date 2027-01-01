//! Telegram access: reading, and an account talking to a bot. No FFI.

pub mod account;
pub mod bot;
pub mod chats;
pub mod client;
pub mod connection;
pub mod download;
pub mod error;
pub mod files;
pub mod links;
pub mod log;
pub mod login;
pub mod methods;
pub mod session;
pub mod sponsored;
pub mod walk;

/// Which Telegram servers a session belongs to. Keys never work across them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Env {
    Test,
    Prod,
}

/// Who signed in. Each kind has its own list of allowed methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bot,
    Account,
}
