use grammers_mtproto::transport;
use grammers_mtsender::{InvocationError, RpcError};
use grammers_tl_types as tl;
use telegram_core::error::TgError;

fn rpc(code: i32, message: &str) -> InvocationError {
    InvocationError::Rpc(RpcError::from(tl::types::RpcError {
        error_code: code,
        error_message: message.into(),
    }))
}

fn home(code: i32, message: &str) -> TgError {
    TgError::from_invocation(rpc(code, message), true)
}

#[test]
fn each_name_has_its_kind() {
    let login = |name: &str| TgError::LoginRequired(name.into());
    for name in [
        "AUTH_KEY_DUPLICATED",
        "AUTH_KEY_UNREGISTERED",
        "SESSION_REVOKED",
        "AUTH_KEY_INVALID",
        "SESSION_EXPIRED",
        "USER_DEACTIVATED",
        "USER_DEACTIVATED_BAN",
    ] {
        assert_eq!(home(401, name), login(name));
    }
    assert_eq!(
        home(420, "FLOOD_WAIT_31"),
        TgError::RateLimited { seconds: 31 }
    );
    assert_eq!(
        home(420, "FLOOD_PREMIUM_WAIT_4"),
        TgError::RateLimited { seconds: 4 }
    );
    assert_eq!(home(420, "FROZEN_METHOD_INVALID"), TgError::Frozen);
    assert_eq!(home(400, "FROZEN_PARTICIPANT_MISSING"), TgError::Frozen);
    for name in ["PHONE_MIGRATE_4", "NETWORK_MIGRATE_4", "USER_MIGRATE_4"] {
        assert_eq!(home(303, name), TgError::Migrate { dc: 4 });
    }
    assert_eq!(home(303, "FILE_MIGRATE_5"), TgError::FileMigrate { dc: 5 });
    for name in [
        "FILE_REFERENCE_EXPIRED",
        "FILE_REFERENCE_0_EXPIRED",
        "FILE_REFERENCE_INVALID",
    ] {
        assert_eq!(home(400, name), TgError::FileReferenceExpired);
    }
    assert_eq!(home(400, "CHANNEL_PRIVATE"), TgError::NotFound);
    assert_eq!(home(400, "CHANNEL_INVALID"), TgError::PeerInvalid);
    let unknown = TgError::Rpc {
        code: 500,
        name: "SOMETHING_NEW".into(),
    };
    assert_eq!(home(500, "SOMETHING_NEW"), unknown);
}

#[test]
fn a_media_datacenter_cannot_end_the_login() {
    let error = TgError::from_invocation(rpc(401, "AUTH_KEY_UNREGISTERED"), false);
    assert_eq!(error, TgError::NotAuthorizedInDc);
}

#[test]
fn a_transport_status_keeps_only_its_number() {
    let status = transport::Error::BadStatus { status: 429 };
    assert_eq!(
        TgError::from_invocation(InvocationError::Transport(status), true),
        TgError::Transport { status: 429 }
    );
}

#[test]
fn failures_below_the_api_say_nothing_more() {
    let io = InvocationError::Io(std::io::Error::other("SECRET"));
    let error = TgError::from_invocation(io, true);
    assert_eq!(error, TgError::Network);
    assert!(!format!("{error} {error:?}").contains("SECRET"));
    assert_eq!(
        TgError::from_invocation(InvocationError::InvalidDc, true),
        TgError::Network
    );
    // The connection's own packets, so every request fails with it.
    let unread = tl::deserialize::Error::UnexpectedEof;
    assert_eq!(
        TgError::from_invocation(unread.into(), true),
        TgError::Network
    );
}
