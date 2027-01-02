//! The only Telegram methods this library may call. Anything else is refused
//! before it reaches the network.

use grammers_tl_types::functions as f;
use grammers_tl_types::Identifiable;

use crate::{Env, Kind};

/// A bot: its own sign-in and only what bots may call.
const BOT: &[u32] = &[
    f::help::GetConfig::CONSTRUCTOR_ID,
    f::auth::ImportBotAuthorization::CONSTRUCTOR_ID,
    f::auth::LogOut::CONSTRUCTOR_ID,
    f::auth::ExportAuthorization::CONSTRUCTOR_ID,
    f::auth::ImportAuthorization::CONSTRUCTOR_ID,
    f::users::GetUsers::CONSTRUCTOR_ID,
    f::contacts::ResolveUsername::CONSTRUCTOR_ID,
    f::channels::GetChannels::CONSTRUCTOR_ID,
    f::channels::GetFullChannel::CONSTRUCTOR_ID,
    f::channels::GetMessages::CONSTRUCTOR_ID,
    f::messages::GetMessages::CONSTRUCTOR_ID,
    f::messages::GetForumTopicsById::CONSTRUCTOR_ID,
    f::updates::GetState::CONSTRUCTOR_ID,
    f::updates::GetDifference::CONSTRUCTOR_ID,
    f::updates::GetChannelDifference::CONSTRUCTOR_ID,
    f::upload::GetFile::CONSTRUCTOR_ID,
];

/// An account: reading, signing in and out, and talking to a bot.
const ACCOUNT: &[u32] = &[
    f::help::GetConfig::CONSTRUCTOR_ID,
    f::help::GetAppConfig::CONSTRUCTOR_ID,
    f::auth::SendCode::CONSTRUCTOR_ID,
    f::auth::ResendCode::CONSTRUCTOR_ID,
    f::auth::CancelCode::CONSTRUCTOR_ID,
    f::auth::SignIn::CONSTRUCTOR_ID,
    f::auth::CheckPassword::CONSTRUCTOR_ID,
    f::auth::ExportLoginToken::CONSTRUCTOR_ID,
    f::auth::ImportLoginToken::CONSTRUCTOR_ID,
    f::auth::LogOut::CONSTRUCTOR_ID,
    f::auth::ExportAuthorization::CONSTRUCTOR_ID,
    f::auth::ImportAuthorization::CONSTRUCTOR_ID,
    f::account::GetPassword::CONSTRUCTOR_ID,
    f::users::GetUsers::CONSTRUCTOR_ID,
    f::messages::GetDialogs::CONSTRUCTOR_ID,
    f::messages::GetPeerDialogs::CONSTRUCTOR_ID,
    f::messages::Search::CONSTRUCTOR_ID,
    f::messages::SearchGlobal::CONSTRUCTOR_ID,
    f::messages::GetMessages::CONSTRUCTOR_ID,
    f::channels::GetMessages::CONSTRUCTOR_ID,
    f::messages::GetSponsoredMessages::CONSTRUCTOR_ID,
    // The colours a sponsored message names by number.
    f::help::GetPeerColors::CONSTRUCTOR_ID,
    // The 100 messages of one chat up to an id: a search needs a filter or a query.
    f::messages::GetHistory::CONSTRUCTOR_ID,
    // Talking to a bot: its username, its inline mode and, when the caller asks,
    // a text to it or a press of one of its buttons.
    f::contacts::ResolveUsername::CONSTRUCTOR_ID,
    f::messages::GetInlineBotResults::CONSTRUCTOR_ID,
    f::messages::SendMessage::CONSTRUCTOR_ID,
    f::messages::GetBotCallbackAnswer::CONSTRUCTOR_ID,
    // The other writes: what Telegram's terms ask of an app that shows sponsored
    // messages.
    f::messages::ViewSponsoredMessage::CONSTRUCTOR_ID,
    f::messages::ClickSponsoredMessage::CONSTRUCTOR_ID,
    f::messages::ReportSponsoredMessage::CONSTRUCTOR_ID,
    f::upload::GetFile::CONSTRUCTOR_ID,
];

/// Writes, only against the throwaway accounts of the test servers.
const TEST_ONLY: &[u32] = &[
    f::auth::SignUp::CONSTRUCTOR_ID,
    f::auth::AcceptLoginToken::CONSTRUCTOR_ID,
    f::account::UpdatePasswordSettings::CONSTRUCTOR_ID,
];

/// Signing in needs the updates a QR login sends, so these go out unwrapped.
const SIGN_IN: &[u32] = &[
    f::auth::ImportBotAuthorization::CONSTRUCTOR_ID,
    f::auth::ImportAuthorization::CONSTRUCTOR_ID,
    f::auth::SendCode::CONSTRUCTOR_ID,
    f::auth::ResendCode::CONSTRUCTOR_ID,
    f::auth::CancelCode::CONSTRUCTOR_ID,
    f::auth::SignIn::CONSTRUCTOR_ID,
    f::auth::SignUp::CONSTRUCTOR_ID,
    f::auth::CheckPassword::CONSTRUCTOR_ID,
    f::auth::ExportLoginToken::CONSTRUCTOR_ID,
    f::auth::ImportLoginToken::CONSTRUCTOR_ID,
    f::account::GetPassword::CONSTRUCTOR_ID,
];

/// Never sent a second time, as signing in is not: the first copy may have
/// arrived with only its answer lost. A repeated code request spends one of the
/// few allowed each day, a repeated sign-out reports failure.
const ONCE: &[u32] = &[
    f::auth::LogOut::CONSTRUCTOR_ID,
    f::auth::AcceptLoginToken::CONSTRUCTOR_ID,
    f::account::UpdatePasswordSettings::CONSTRUCTOR_ID,
    // A report that arrived twice would count twice.
    f::messages::ViewSponsoredMessage::CONSTRUCTOR_ID,
    f::messages::ClickSponsoredMessage::CONSTRUCTOR_ID,
    f::messages::ReportSponsoredMessage::CONSTRUCTOR_ID,
    // A message or a press that arrived twice would act twice.
    f::messages::SendMessage::CONSTRUCTOR_ID,
    f::messages::GetBotCallbackAnswer::CONSTRUCTOR_ID,
];

pub fn may_resend(constructor: u32) -> bool {
    // Unwrapped like the sign-in it precedes, but it only reads.
    constructor == f::account::GetPassword::CONSTRUCTOR_ID
        || (!is_sign_in(constructor) && !ONCE.contains(&constructor))
}

pub(crate) fn is_sign_in(constructor: u32) -> bool {
    SIGN_IN.contains(&constructor)
}

/// Everything a session of this kind may call on these servers.
pub fn allowed(env: Env, kind: Kind) -> Vec<u32> {
    match kind {
        Kind::Bot => BOT.to_vec(),
        Kind::Account if env == Env::Test => [ACCOUNT, TEST_ONLY].concat(),
        Kind::Account => ACCOUNT.to_vec(),
    }
}

pub fn is_allowed(env: Env, kind: Kind, constructor: u32) -> bool {
    allowed(env, kind).contains(&constructor)
}
