use grammers_tl_types::functions as f;
use grammers_tl_types::{Identifiable, Serializable};
use telegram_core::connection::request_body;
use telegram_core::methods::{allowed, is_allowed, may_resend};
use telegram_core::{Env, Kind};

const ENVS: [Env; 2] = [Env::Test, Env::Prod];

macro_rules! ids {
    ($($method:ty),* $(,)?) => {
        [$((stringify!($method), <$method>::CONSTRUCTOR_ID)),*]
    };
}

/// Every method a list may name, and whether bots and accounts get it.
fn table() -> Vec<(&'static str, u32, bool, bool)> {
    let both = ids![
        f::help::GetConfig,
        f::auth::LogOut,
        f::auth::ExportAuthorization,
        f::auth::ImportAuthorization,
        f::users::GetUsers,
        f::contacts::ResolveUsername,
        f::messages::GetMessages,
        f::channels::GetMessages,
        f::upload::GetFile,
    ];
    let bot = ids![
        f::auth::ImportBotAuthorization,
        f::channels::GetChannels,
        f::channels::GetFullChannel,
        f::messages::GetForumTopicsById,
        f::updates::GetState,
        f::updates::GetDifference,
        f::updates::GetChannelDifference,
    ];
    let account = ids![
        f::help::GetAppConfig,
        f::auth::SendCode,
        f::auth::ResendCode,
        f::auth::CancelCode,
        f::auth::SignIn,
        f::auth::CheckPassword,
        f::auth::ExportLoginToken,
        f::auth::ImportLoginToken,
        f::account::GetPassword,
        f::messages::GetDialogs,
        f::messages::GetPeerDialogs,
        f::messages::Search,
        f::messages::SearchGlobal,
        f::messages::GetSponsoredMessages,
        f::help::GetPeerColors,
        f::messages::GetHistory,
        f::messages::ViewSponsoredMessage,
        f::messages::ClickSponsoredMessage,
        f::messages::ReportSponsoredMessage,
        f::messages::GetInlineBotResults,
        f::messages::SendMessage,
        f::messages::GetBotCallbackAnswer,
    ];
    let both = both.map(|(name, id)| (name, id, true, true));
    let bot = bot.map(|(name, id)| (name, id, true, false));
    let account = account.map(|(name, id)| (name, id, false, true));
    both.into_iter().chain(bot).chain(account).collect()
}

#[test]
fn each_kind_gets_its_own_list() {
    for env in ENVS {
        for (name, id, bot, account) in table() {
            assert_eq!(is_allowed(env, Kind::Bot, id), bot, "bot {env:?} {name}");
            assert_eq!(
                is_allowed(env, Kind::Account, id),
                account,
                "account {env:?} {name}"
            );
        }
    }
}

fn test_writes() -> [(&'static str, u32); 3] {
    ids![
        f::auth::SignUp,
        f::auth::AcceptLoginToken,
        f::account::UpdatePasswordSettings,
    ]
}

/// The whole of each list, so that nothing can be added to one unnoticed.
#[test]
fn the_lists_hold_exactly_what_the_table_says() {
    fn sorted(mut ids: Vec<u32>) -> Vec<u32> {
        ids.sort_unstable();
        ids
    }
    for env in ENVS {
        let rows = table();
        let bot = rows.iter().filter(|r| r.2).map(|r| r.1).collect();
        let mut account: Vec<u32> = rows.iter().filter(|r| r.3).map(|r| r.1).collect();
        if env == Env::Test {
            account.extend(test_writes().map(|(_, id)| id));
        }
        assert_eq!(sorted(allowed(env, Kind::Bot)), sorted(bot), "bot {env:?}");
        assert_eq!(
            sorted(allowed(env, Kind::Account)),
            sorted(account),
            "account {env:?}"
        );
    }
}

#[test]
fn account_writes_are_for_the_test_servers_only() {
    for (name, id) in test_writes() {
        assert!(is_allowed(Env::Test, Kind::Account, id), "{name}");
        assert!(!is_allowed(Env::Prod, Kind::Account, id), "{name}");
        assert!(!is_allowed(Env::Test, Kind::Bot, id), "{name}");
    }
}

#[test]
fn sending_and_changing_the_account_are_refused_everywhere() {
    for env in ENVS {
        for kind in [Kind::Bot, Kind::Account] {
            for (name, id) in ids![
                f::messages::SendMedia,
                f::messages::SendInlineBotResult,
                f::messages::ForwardMessages,
                f::messages::EditMessage,
                f::messages::ReadHistory,
                f::messages::DeleteMessages,
                f::account::DeleteAccount,
            ] {
                assert!(!is_allowed(env, kind, id), "{name}");
            }
        }
    }
}

#[test]
fn signing_in_and_out_is_never_resent() {
    for (name, id) in ids![
        f::auth::ImportBotAuthorization,
        f::auth::ImportAuthorization,
        f::auth::SendCode,
        f::auth::ResendCode,
        f::auth::CancelCode,
        f::auth::SignIn,
        f::auth::SignUp,
        f::auth::CheckPassword,
        f::auth::ExportLoginToken,
        f::auth::ImportLoginToken,
        f::auth::AcceptLoginToken,
        f::auth::LogOut,
        f::account::UpdatePasswordSettings,
        f::messages::ViewSponsoredMessage,
        f::messages::ClickSponsoredMessage,
        f::messages::ReportSponsoredMessage,
        f::messages::SendMessage,
        f::messages::GetBotCallbackAnswer,
    ] {
        assert!(!may_resend(id), "{name}");
    }
    assert!(may_resend(f::upload::GetFile::CONSTRUCTOR_ID));
    // A read, though it goes out unwrapped like the sign-in.
    assert!(may_resend(f::account::GetPassword::CONSTRUCTOR_ID));
}

#[test]
fn everything_but_signing_in_asks_for_no_updates() {
    let read = f::help::GetConfig {};
    let wrapper = f::InvokeWithoutUpdates::<f::help::GetConfig>::CONSTRUCTOR_ID;
    let wrapped = [wrapper.to_le_bytes().to_vec(), read.to_bytes()].concat();
    assert_eq!(request_body(&read), wrapped);
    let sign_in = f::auth::ImportAuthorization {
        id: 1,
        bytes: Vec::new(),
    };
    assert_eq!(request_body(&sign_in), sign_in.to_bytes());
}
