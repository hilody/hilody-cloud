//! The kinds of failure the app knows, and which one each error is.
//!
//! `NotFound`, `ChatUnknown` and `Protocol` tell the app that one chat is at
//! fault: it goes on with the others, and takes the songs of one that stays
//! `NotFound` for gone. An answer about a chat that cannot be read is `Protocol`:
//! any other kind would stop the scan of every chat at that one. An error of the
//! account or the server, or any name not known here, must be another kind.

use std::fmt;

use crate::error::TgError;
use crate::login::LoginError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    LoginRequired,
    RateLimited,
    Timeout,
    Network,
    NotFound,
    ChatUnknown,
    NotMember,
    BasicGroup,
    NotAChannel,
    FileReferenceExpired,
    Protocol,
    Closed,
    BadToken,
    TokenExpired,
    PhoneInvalid,
    PhoneBanned,
    NoAccount,
    CodeInvalid,
    CodeExpired,
    PasswordInvalid,
    TryAgain,
    UnknownPasswordAlgorithm,
    TooManyAttempts,
    AppOutdated,
    Frozen,
    PaymentRequired,
    EmailRequired,
    OtherAccount,
    NotKept,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    /// How long to wait, with [`FailureKind::RateLimited`].
    pub seconds: u32,
    /// The number of an RPC error or of a transport error, 0 without one. Never
    /// with text of the server.
    pub code: i32,
}

impl Failure {
    pub fn of(kind: FailureKind) -> Self {
        Self {
            kind,
            seconds: 0,
            code: 0,
        }
    }

    /// Of a request that is about no single chat: it must not be blamed on the one
    /// it was sent for.
    pub(super) fn shared(self) -> Self {
        use FailureKind as K;
        match self.kind {
            K::NotFound | K::ChatUnknown | K::Protocol => Self {
                kind: K::Network,
                ..self
            },
            _ => self,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} ({} s)", self.kind, self.seconds)
    }
}

impl std::error::Error for Failure {}

impl From<TgError> for Failure {
    fn from(error: TgError) -> Self {
        use FailureKind as K;
        let code = match error {
            TgError::Rpc { code, .. } => code,
            TgError::Transport { status } => i32::try_from(status).unwrap_or(0),
            _ => 0,
        };
        let kind = match error {
            TgError::LoginRequired(_) => K::LoginRequired,
            TgError::RateLimited { seconds } => {
                return Self {
                    seconds,
                    ..Self::of(K::RateLimited)
                }
            }
            TgError::Frozen => K::Frozen,
            TgError::Timeout | TgError::Unanswered => K::Timeout,
            TgError::Closed => K::Closed,
            TgError::BadToken => K::BadToken,
            TgError::Protocol => K::Protocol,
            TgError::NotFound => K::NotFound,
            TgError::PeerInvalid => K::ChatUnknown,
            TgError::FileReferenceExpired | TgError::FileChanged => K::FileReferenceExpired,
            TgError::Rpc { name, .. } => match name.as_str() {
                "PEER_ID_INVALID" => K::ChatUnknown,
                "CHANNEL_PUBLIC_GROUP_NA" => K::NotFound,
                // Of one chat, but no proof that it is gone: `NotFound` would cost
                // its songs.
                "CHAT_ID_INVALID"
                | "CHAT_FORBIDDEN"
                | "CHAT_ADMIN_REQUIRED"
                | "CHANNEL_FORUM_MISSING" => K::Protocol,
                "ACCESS_TOKEN_INVALID" => K::BadToken,
                "ACCESS_TOKEN_EXPIRED" => K::TokenExpired,
                _ => K::Network,
            },
            // A method off the list is a fault of this library, never of a chat.
            TgError::NotAllowed
            | TgError::Network
            | TgError::Transport { .. }
            | TgError::SessionStore
            | TgError::NotAuthorizedInDc
            | TgError::Migrate { .. }
            | TgError::FileMigrate { .. } => K::Network,
        };
        Self {
            code,
            ..Self::of(kind)
        }
    }
}

impl From<LoginError> for Failure {
    fn from(error: LoginError) -> Self {
        use FailureKind as K;
        Self::of(match error {
            LoginError::PhoneInvalid => K::PhoneInvalid,
            LoginError::PhoneBanned => K::PhoneBanned,
            LoginError::NoAccount => K::NoAccount,
            LoginError::CodeInvalid => K::CodeInvalid,
            LoginError::CodeExpired => K::CodeExpired,
            LoginError::PasswordInvalid => K::PasswordInvalid,
            LoginError::RateLimited { seconds } => {
                return Self {
                    seconds,
                    ..Self::of(K::RateLimited)
                }
            }
            LoginError::TooManyAttempts => K::TooManyAttempts,
            LoginError::AppOutdated => K::AppOutdated,
            LoginError::Frozen => K::Frozen,
            LoginError::PaymentRequired => K::PaymentRequired,
            LoginError::EmailRequired => K::EmailRequired,
            LoginError::Unreachable => K::Network,
            LoginError::TryAgain => K::TryAgain,
            LoginError::UnknownPasswordAlgorithm => K::UnknownPasswordAlgorithm,
            LoginError::WrongStep | LoginError::AlreadySignedIn => K::Protocol,
            LoginError::Other(error) => return error.into(),
        })
    }
}
