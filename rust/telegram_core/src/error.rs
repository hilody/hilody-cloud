//! What went wrong, without anything secret: at most Telegram's name for the
//! error and a number.

use std::fmt;

use grammers_mtproto::transport;
use grammers_mtsender::{InvocationError, RpcError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TgError {
    /// The method is not on the list for these servers.
    NotAllowed,
    /// Not the shape of a bot token: nothing was sent.
    BadToken,
    /// The connection was closed while the request waited.
    Closed,
    Timeout,
    /// The connection answers pings, but no answer to this request came.
    Unanswered,
    Network,
    /// A network error the server gave a number for, such as 429.
    Transport {
        status: u32,
    },
    /// An answer the library cannot work with.
    Protocol,
    SessionStore,
    /// The session is gone: sign in again.
    LoginRequired(String),
    /// Another datacenter does not know this login yet.
    NotAuthorizedInDc,
    RateLimited {
        seconds: u32,
    },
    /// The account is frozen. Not a rate limit, whatever its code says.
    Frozen,
    /// The account or the number lives in another datacenter.
    Migrate {
        dc: i32,
    },
    FileMigrate {
        dc: i32,
    },
    FileReferenceExpired,
    /// The message now holds another file: open it again from the start.
    FileChanged,
    NotFound,
    /// The access hash no longer fits: read the chat list again.
    PeerInvalid,
    Rpc {
        code: i32,
        name: String,
    },
}

impl fmt::Display for TgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("method not allowed"),
            Self::BadToken => f.write_str("that is not a bot token"),
            Self::Closed => f.write_str("connection closed"),
            Self::Timeout => f.write_str("timed out"),
            Self::Unanswered => f.write_str("no answer to the request"),
            Self::Network => f.write_str("network error"),
            Self::Transport { status } => write!(f, "network error ({status})"),
            Self::Protocol => f.write_str("protocol error"),
            Self::SessionStore => f.write_str("the session could not be read or saved"),
            Self::LoginRequired(name) => write!(f, "sign in again ({name})"),
            Self::NotAuthorizedInDc => f.write_str("not signed in on that datacenter"),
            Self::RateLimited { seconds } => write!(f, "rate limited for {seconds} s"),
            Self::Frozen => f.write_str("the account is frozen"),
            Self::Migrate { dc } | Self::FileMigrate { dc } => {
                write!(f, "moved to datacenter {dc}")
            }
            Self::FileReferenceExpired => f.write_str("the file reference expired"),
            Self::FileChanged => f.write_str("the file was replaced"),
            Self::NotFound => f.write_str("not found"),
            Self::PeerInvalid => f.write_str("unknown chat"),
            Self::Rpc { code, name } => write!(f, "{name} ({code})"),
        }
    }
}

impl std::error::Error for TgError {}

impl TgError {
    /// `on_home`: the request went to the account's own datacenter. Only there
    /// does a rejected key end the login.
    pub fn from_invocation(error: InvocationError, on_home: bool) -> Self {
        match error {
            InvocationError::Rpc(rpc) => Self::from_rpc(rpc, on_home),
            InvocationError::Transport(transport::Error::BadStatus { status }) => {
                Self::Transport { status }
            }
            InvocationError::Io(_)
            | InvocationError::Transport(_)
            | InvocationError::Dropped(_)
            | InvocationError::Authentication(_)
            // Not the answer to one request, which `Connection` reads itself, but
            // the packets or the greeting of the connection: it fails every request.
            | InvocationError::Deserialize(_)
            | InvocationError::InvalidDc => Self::Network,
            InvocationError::Session(_) => Self::SessionStore,
        }
    }

    fn from_rpc(rpc: RpcError, on_home: bool) -> Self {
        let target = rpc.value.and_then(|value| i32::try_from(value).ok());
        match (rpc.name.as_str(), target) {
            (name, _) if name.starts_with("FROZEN_") => Self::Frozen,
            ("FLOOD_WAIT" | "FLOOD_PREMIUM_WAIT", _) => Self::RateLimited {
                seconds: rpc.value.unwrap_or(0),
            },
            ("PHONE_MIGRATE" | "NETWORK_MIGRATE" | "USER_MIGRATE", Some(dc)) => {
                Self::Migrate { dc }
            }
            ("FILE_MIGRATE", Some(dc)) => Self::FileMigrate { dc },
            (
                "AUTH_KEY_UNREGISTERED"
                | "AUTH_KEY_INVALID"
                | "AUTH_KEY_DUPLICATED"
                | "SESSION_REVOKED"
                | "SESSION_EXPIRED"
                | "USER_DEACTIVATED"
                | "USER_DEACTIVATED_BAN",
                _,
            ) => {
                if on_home {
                    Self::LoginRequired(rpc.name)
                } else {
                    Self::NotAuthorizedInDc
                }
            }
            ("CHANNEL_PRIVATE", _) => Self::NotFound,
            ("CHANNEL_INVALID", _) => Self::PeerInvalid,
            (name, _) if name.starts_with("FILE_REFERENCE_") => Self::FileReferenceExpired,
            _ => Self::Rpc {
                code: rpc.code,
                name: rpc.name,
            },
        }
    }
}
