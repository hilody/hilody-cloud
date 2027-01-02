//! The client against stand-in datacenters on 127.0.0.1.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::future::Future;
use std::io::Read;
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::fake::{attached, bytes, channel, channel_peer, document, found, group, message, user};
use common::stand::{code_sent_after, rpc_error, rpc_error_of, signed_in, Server, HASH};
use grammers_mtproto::transport;
use grammers_mtsender::{InvocationError, RpcError};
use grammers_session::types::DcOption;
use grammers_tl_types::{self as tl, functions as f, Deserializable, Identifiable, Serializable};
use telegram_core::client::types::{
    ChatId, ChatKind, SignInStep, TgFilter, TgMark, TgReportOutcome, TgReportStep, TgWriters,
};
use telegram_core::client::{Client, Config, Failure, FailureKind};
use telegram_core::connection::Limits;
use telegram_core::error::TgError;
use telegram_core::session::TgSession;
use telegram_core::{Env, Kind};

const CONFIG: u32 = f::help::GetConfig::CONSTRUCTOR_ID;
const APP_CONFIG: u32 = f::help::GetAppConfig::CONSTRUCTOR_ID;
const USERS: u32 = f::users::GetUsers::CONSTRUCTOR_ID;
const OUT: u32 = f::auth::LogOut::CONSTRUCTOR_ID;
const BOT: u32 = f::auth::ImportBotAuthorization::CONSTRUCTOR_ID;
const SEND: u32 = f::auth::SendCode::CONSTRUCTOR_ID;
const SIGN: u32 = f::auth::SignIn::CONSTRUCTOR_ID;
const DIALOGS: u32 = f::messages::GetDialogs::CONSTRUCTOR_ID;
const PEERS: u32 = f::messages::GetPeerDialogs::CONSTRUCTOR_ID;
const SEARCH: u32 = f::messages::Search::CONSTRUCTOR_ID;
const EVERY: u32 = f::messages::SearchGlobal::CONSTRUCTOR_ID;
const HISTORY: u32 = f::messages::GetHistory::CONSTRUCTOR_ID;
const MESSAGES: u32 = f::messages::GetMessages::CONSTRUCTOR_ID;
const IN_CHANNEL: u32 = f::channels::GetMessages::CONSTRUCTOR_ID;
const CHANNELS: u32 = f::channels::GetChannels::CONSTRUCTOR_ID;
const ADS: u32 = f::messages::GetSponsoredMessages::CONSTRUCTOR_ID;
const VIEW: u32 = f::messages::ViewSponsoredMessage::CONSTRUCTOR_ID;
const CLICK: u32 = f::messages::ClickSponsoredMessage::CONSTRUCTOR_ID;
const REPORT: u32 = f::messages::ReportSponsoredMessage::CONSTRUCTOR_ID;
const COLORS: u32 = f::help::GetPeerColors::CONSTRUCTOR_ID;
const TOKEN: &str = "1:abcdefghijklmnopqrstuvwxyz012345";

type Delivered = Arc<Mutex<Vec<Vec<u8>>>>;

fn client_on(dcs: Vec<DcOption>) -> (Arc<Client>, Delivered) {
    client_within(dcs, Duration::from_secs(8))
}

/// A client whose calls get `total`, one attempt 4 s of it.
fn client_within(dcs: Vec<DcOption>, total: Duration) -> (Arc<Client>, Delivered) {
    let delivered = Delivered::default();
    let sink = Arc::clone(&delivered);
    let config = Config {
        env: Env::Test,
        api_id: 4242,
        api_hash: HASH.into(),
        limits: Limits {
            request: Duration::from_secs(4),
            total,
            close: Duration::from_millis(400),
        },
        dcs,
    };
    let changes = Arc::new(move |bytes: &[u8]| sink.lock().unwrap().push(bytes.to_vec()));
    (Arc::new(Client::new(config, changes)), delivered)
}

/// A session of `kind` that was stored before.
fn stored(kind: Kind, dcs: &[DcOption]) -> Vec<u8> {
    let session = TgSession::new_as(kind, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    session.preset(dcs).unwrap();
    session.stored().unwrap()
}

async fn opened(server: &Server, kind: Kind) -> (Arc<Client>, Delivered) {
    let (client, delivered) = client_on(Vec::new());
    client
        .open(Some(&stored(kind, &server.dcs())))
        .await
        .unwrap();
    (client, delivered)
}

fn id(kind: ChatKind, id: i64) -> ChatId {
    ChatId { kind, id }
}

/// A channel the account has the hash of.
fn known(client: &Client, n: i64) -> ChatId {
    let chat = id(ChatKind::Channel, n);
    client.remember([(chat, n * 10)]);
    chat
}

/// An answer to `getChannels`.
fn chats_of(chats: Vec<tl::enums::Chat>) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::messages::Chats::Chats(
        tl::types::messages::Chats { chats },
    )))
}

fn me(n: i64) -> Option<Vec<u8>> {
    Some(bytes(vec![tl::enums::User::User(user(n))]))
}

fn kind<T>(answer: Result<T, Failure>) -> Option<FailureKind> {
    answer.err().map(|failure| failure.kind)
}

async fn until(what: impl Fn() -> bool) {
    while !what() {
        tokio::task::yield_now().await;
    }
}

/// Datacenters that take a connection and never answer; counts what is open.
fn silent() -> (Vec<DcOption>, Arc<Mutex<(usize, usize)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let SocketAddr::V4(address) = listener.local_addr().unwrap() else {
        unreachable!("bound to IPv4")
    };
    let seen = Arc::new(Mutex::new((0, 0)));
    let told = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let told = Arc::clone(&told);
            told.lock().unwrap().0 += 1;
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                while matches!(stream.read(&mut [0; 1024]), Ok(read) if read > 0) {}
                told.lock().unwrap().1 += 1;
            });
        }
    });
    let dcs = (1..=3)
        .map(|id| DcOption {
            id,
            ipv4: address,
            ipv6: "[::1]:1".parse().unwrap(),
            auth_key: Some([7; 256]),
        })
        .collect();
    (dcs, seen)
}

/// Nothing answers here, so the paused clock runs straight to the deadline.
#[tokio::test(start_paused = true)]
async fn every_call_ends_at_its_deadline() {
    let started = tokio::time::Instant::now();
    let (dcs, _) = silent();
    let (client, _) = client_on(dcs.clone());
    client
        .open(Some(&stored(Kind::Account, &dcs)))
        .await
        .unwrap();
    assert_eq!(kind(client.me().await), Some(FailureKind::Timeout));
    let (client, _) = client_on(dcs.clone());
    assert_eq!(
        kind(client.send_code("1".into()).await),
        Some(FailureKind::Timeout)
    );
    let (client, _) = client_on(dcs);
    assert_eq!(
        kind(client.sign_in_bot(TOKEN.into()).await),
        Some(FailureKind::Timeout)
    );
    // Three calls, none longer than the client's limit.
    assert!(started.elapsed() <= Duration::from_secs(3 * 9));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_ends_what_waits_and_nothing_connects_again() {
    let (dcs, seen) = silent();
    let (client, _) = client_on(dcs.clone());
    client
        .open(Some(&stored(Kind::Account, &dcs)))
        .await
        .unwrap();
    let waiting = Arc::clone(&client);
    let call = tokio::spawn(async move { waiting.me().await });
    until(|| seen.lock().unwrap().0 == 1).await;
    client.close().await;
    assert_eq!(kind(call.await.unwrap()), Some(FailureKind::Closed));
    // The socket was closed before `close` returned; the server hears it next.
    until(|| seen.lock().unwrap().1 == 1).await;
    client.close().await;
    assert_eq!(kind(client.me().await), Some(FailureKind::Closed));
    assert_eq!(kind(client.open(None).await), Some(FailureKind::Closed));
    assert_eq!(
        kind(client.send_code("1".into()).await),
        Some(FailureKind::Closed)
    );
    assert_eq!(
        kind(client.sign_in_bot(TOKEN.into()).await),
        Some(FailureKind::Closed)
    );
    assert_eq!(seen.lock().unwrap().0, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_close_that_is_given_up_still_ends_what_waits() {
    let (dcs, seen) = silent();
    let (client, _) = client_on(dcs.clone());
    let signing = Arc::clone(&client);
    let call = tokio::spawn(async move { signing.send_code("1".into()).await });
    until(|| seen.lock().unwrap().0 == 1).await;
    // Polled once, then dropped.
    let mut close = Box::pin(client.close());
    std::future::poll_fn(|cx| {
        let _ = close.as_mut().poll(cx);
        std::task::Poll::Ready(())
    })
    .await;
    drop(close);
    assert_eq!(kind(call.await.unwrap()), Some(FailureKind::Closed));
    client.close().await;
    until(|| {
        let seen = seen.lock().unwrap();
        seen.0 == seen.1
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_gives_its_session_before_it_is_done_and_can_sign_out() {
    let server = Server::new();
    server.on(BOT, signed_in());
    server.on(OUT, rpc_error("AUTH_KEY_UNREGISTERED"));
    let (client, delivered) = client_on(server.dcs());
    let step = client.sign_in_bot(TOKEN.into()).await.unwrap();
    assert!(matches!(&step, SignInStep::Done { user } if user.id == 77));
    let session = delivered.lock().unwrap().last().unwrap().clone();
    assert_eq!(TgSession::stored_kind(&session), Ok(Kind::Bot));
    let root: HashMap<String, serde_json::Value> = serde_json::from_slice(&session).unwrap();
    assert!(!root.contains_key("bot") && !root.contains_key("account"));
    // The api id and hash are what the client was built with.
    let sent = server.sent(BOT);
    assert!(sent.windows(4).any(|w| w == 4242i32.to_le_bytes()));
    assert!(sent.windows(HASH.len()).any(|w| w == HASH.as_bytes()));
    assert_eq!(client.log_out().await, Ok(()));
    assert_eq!(server.count(OUT), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_signs_in_and_signs_out_on_the_stored_session() {
    let server = Server::new();
    server.on(SEND, code_sent_after(30));
    server.on(SIGN, signed_in());
    server.on(OUT, rpc_error("AUTH_KEY_UNREGISTERED"));
    let (client, delivered) = client_on(server.dcs());
    let step = client.send_code("9996621234".into()).await.unwrap();
    assert!(matches!(
        step,
        SignInStep::Code {
            wait: Some(30),
            length: Some(5),
            ..
        }
    ));
    assert!(
        delivered.lock().unwrap().is_empty(),
        "nothing before the sign-in is complete"
    );
    let step = client.submit_code("22222".into()).await.unwrap();
    assert!(matches!(&step, SignInStep::Done { user } if user.id == 77));
    assert_eq!(delivered.lock().unwrap().len(), 1);
    assert_eq!(client.log_out().await, Ok(()));
    assert_eq!(server.count(OUT), 1);
    // A sign-in that was answered stays.
    assert_eq!(client.cancel_sign_in().await, Ok(false));
    assert_eq!(server.count(OUT), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_ends_the_waiting_call_and_tells_of_a_session_left_open() {
    let server = Server::new();
    server.on(SEND, code_sent_after(30));
    server.on(SIGN, None);
    // Refused, not confirmed: the key may still be signed in.
    server.on(OUT, rpc_error("SOMETHING_NEW"));
    server.on(
        f::auth::CancelCode::CONSTRUCTOR_ID,
        Some(vec![0xb5, 0x75, 0x72, 0x99]),
    );
    let (client, _) = client_on(server.dcs());
    client.send_code("9996621234".into()).await.unwrap();
    let waiting = Arc::clone(&client);
    let call = tokio::spawn(async move { waiting.submit_code("22222".into()).await });
    until(|| server.count(SIGN) == 1).await;
    assert_eq!(
        kind(client.submit_code("1".into()).await),
        Some(FailureKind::Busy)
    );
    assert_eq!(client.cancel_sign_in().await, Ok(true));
    assert_eq!(kind(call.await.unwrap()), Some(FailureKind::Closed));
    assert_eq!(
        kind(client.submit_code("1".into()).await),
        Some(FailureKind::Protocol)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moved_account_is_followed_and_stored_before_the_answer() {
    let server = Server::new();
    server.on(USERS, rpc_error("USER_MIGRATE_3"));
    server.on(USERS, me(5));
    let (client, delivered) = opened(&server, Kind::Account).await;
    assert_eq!(client.me().await.unwrap().id, 5);
    let session = delivered.lock().unwrap().last().unwrap().clone();
    let session: serde_json::Value = serde_json::from_slice(&session).unwrap();
    assert_eq!(session["home_dc"], 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_goes_once_more_after_a_cut_or_a_fault_of_the_server() {
    // `None`: the connection is cut, which has no number.
    for (fault, code) in [
        (None, 0),
        (rpc_error_of(500, "INTERNAL"), 500),
        (rpc_error_of(-503, "Timeout"), -503),
    ] {
        let fail = |server: &Server, method| match &fault {
            Some(answer) => server.on(method, Some(answer.clone())),
            None => server.hang_up(method),
        };
        let server = Server::new();
        fail(&server, USERS);
        server.on(USERS, me(5));
        let (client, _) = opened(&server, Kind::Account).await;
        assert_eq!(client.me().await.unwrap().id, 5);
        assert_eq!(server.count(USERS), 2);

        // It goes on: an error, not a third time. A sign-out goes only once.
        let server = Server::new();
        fail(&server, USERS);
        fail(&server, OUT);
        let (client, _) = opened(&server, Kind::Account).await;
        let failed = client.me().await.err().unwrap();
        assert_eq!((failed.kind, failed.code), (FailureKind::Network, code));
        assert_eq!(server.count(USERS), 2);
        assert_eq!(kind(client.log_out().await), Some(FailureKind::Network));
        assert_eq!(server.count(OUT), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_or_a_rate_limit_is_not_sent_again() {
    for (answer, wanted, code) in [
        (rpc_error("SOMETHING_NEW"), FailureKind::Network, 400),
        // The wait says it all.
        (
            rpc_error_of(420, "FLOOD_WAIT_7"),
            FailureKind::RateLimited,
            0,
        ),
    ] {
        let server = Server::new();
        server.on(USERS, answer);
        let (client, _) = opened(&server, Kind::Account).await;
        let failed = client.me().await.err().unwrap();
        assert_eq!((failed.kind, failed.code), (wanted, code));
        assert_eq!(server.count(USERS), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_of_the_network_library_rebuilds_the_connection_once() {
    let server = Server::new();
    server.panic(USERS);
    server.on(USERS, me(5));
    let (client, _) = opened(&server, Kind::Account).await;
    assert_eq!(client.me().await.unwrap().id, 5);
    assert_eq!(server.count(USERS), 2);

    let server = Server::new();
    server.panic(USERS);
    let (client, _) = opened(&server, Kind::Account).await;
    assert_eq!(kind(client.me().await), Some(FailureKind::Network));
    assert_eq!(server.count(USERS), 2);
}

#[test]
fn each_server_error_has_its_kind() {
    use FailureKind as K;
    let of = |code, name: &str| {
        let error = InvocationError::Rpc(RpcError {
            code,
            name: name.into(),
            value: Some(7),
            caused_by: None,
        });
        Failure::from(TgError::from_invocation(error, true)).kind
    };
    let table = [
        ("CHANNEL_PRIVATE", K::NotFound),
        ("CHANNEL_INVALID", K::ChatUnknown),
        ("CHANNEL_PUBLIC_GROUP_NA", K::NotFound),
        ("CHAT_ADMIN_REQUIRED", K::Protocol),
        ("CHAT_FORBIDDEN", K::Protocol),
        ("CHAT_ID_INVALID", K::Protocol),
        ("PEER_ID_INVALID", K::ChatUnknown),
        ("CHANNEL_FORUM_MISSING", K::Protocol),
        ("AUTH_KEY_UNREGISTERED", K::LoginRequired),
        ("SESSION_REVOKED", K::LoginRequired),
        ("FROZEN_METHOD_INVALID", K::Frozen),
        ("FLOOD_WAIT", K::RateLimited),
        ("FLOOD_PREMIUM_WAIT", K::RateLimited),
        ("ACCESS_TOKEN_INVALID", K::BadToken),
        ("ACCESS_TOKEN_EXPIRED", K::TokenExpired),
        ("SOMETHING_NEW", K::Network),
        ("LIMIT_INVALID", K::Network),
        ("MSG_ID_INVALID", K::Network),
    ];
    for (name, wanted) in table {
        assert_eq!(of(400, name), wanted, "{name}");
    }
    assert_eq!(of(500, "INTERNAL"), K::Network);
    assert_eq!(of(-503, "Timeout"), K::Network);
    // A transport error has its number too, and it outlives `shared`, which the
    // request of the account goes through.
    let status = transport::Error::BadStatus { status: 429 };
    let cut = TgError::from_invocation(InvocationError::Transport(status), true);
    let failed = Failure::from(cut);
    assert_eq!((failed.kind, failed.code), (K::Network, 429));
    for error in [TgError::NotAllowed, TgError::SessionStore, TgError::Network] {
        assert_eq!(Failure::from(error).kind, K::Network);
    }
    let waited = Failure::from(TgError::RateLimited { seconds: 7 });
    assert_eq!((waited.kind, waited.seconds), (K::RateLimited, 7));
}

fn dialog(peer: tl::enums::Peer, top_message: i32, pts: Option<i32>) -> tl::enums::Dialog {
    tl::types::Dialog {
        pinned: false,
        unread_mark: false,
        view_forum_as_messages: false,
        peer,
        top_message,
        read_inbox_max_id: 0,
        read_outbox_max_id: 0,
        unread_count: 0,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        notify_settings: tl::types::PeerNotifySettings::from_bytes(&[0; 4])
            .unwrap()
            .into(),
        pts,
        draft: None,
        folder_id: None,
        ttl_period: None,
    }
    .into()
}

fn group_peer(chat_id: i64) -> tl::enums::Peer {
    tl::types::PeerChat { chat_id }.into()
}

fn user_peer(user_id: i64) -> tl::enums::Peer {
    tl::types::PeerUser { user_id }.into()
}

fn peer_dialogs(dialogs: Vec<tl::enums::Dialog>, chats: Vec<tl::enums::Chat>) -> Option<Vec<u8>> {
    let state = tl::types::updates::State {
        pts: 0,
        qts: 0,
        date: 0,
        seq: 0,
        unread_count: 0,
    };
    Some(bytes(tl::enums::messages::PeerDialogs::Dialogs(
        tl::types::messages::PeerDialogs {
            dialogs,
            messages: Vec::new(),
            chats,
            users: Vec::new(),
            state: state.into(),
        },
    )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marks_are_one_request_of_pts_and_newest_messages() {
    let server = Server::new();
    server.on(USERS, me(5));
    server.on(
        PEERS,
        peer_dialogs(
            vec![
                dialog(channel_peer(1), 90, Some(11)),
                dialog(channel_peer(2), 90, None),
                dialog(group_peer(3), 33, Some(12)),
                dialog(user_peer(5), 44, None),
            ],
            vec![group(3).into()],
        ),
    );
    let mut gone = group(3);
    gone.left = true;
    server.on(
        PEERS,
        peer_dialogs(vec![dialog(group_peer(3), 33, None)], vec![gone.into()]),
    );
    let (client, _) = opened(&server, Kind::Account).await;
    let (one, two) = (known(&client, 1), known(&client, 2));
    let (small, saved) = (id(ChatKind::Group, 3), id(ChatKind::User, 5));
    let marks = client.marks(&[one, two, small, saved]).await.unwrap();
    assert_eq!(marks, HashMap::from([(one, 11), (small, 33), (saved, 44)]));
    assert_eq!(server.count(PEERS), 1);
    assert_eq!(
        kind(client.marks(&[small]).await),
        Some(FailureKind::NotFound)
    );

    let many: Vec<ChatId> = (0..101).map(|n| id(ChatKind::Group, n)).collect();
    assert_eq!(kind(client.marks(&many).await), Some(FailureKind::Network));
    let unknown = id(ChatKind::Channel, 9);
    assert_eq!(
        kind(client.marks(&[unknown]).await),
        Some(FailureKind::ChatUnknown)
    );
    assert_eq!(server.count(PEERS), 2);
}

fn song(number: i32, peer: tl::enums::Peer) -> tl::types::Message {
    let mut message = message(number, peer, 1000);
    message.media = Some(attached(document("audio/mpeg", Vec::new())));
    message
}

fn empty(number: i32) -> tl::enums::Message {
    tl::types::MessageEmpty {
        id: number,
        peer_id: None,
    }
    .into()
}

fn answer(messages: Vec<tl::enums::Message>, chats: Vec<tl::enums::Chat>) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::messages::Messages::Messages(
        tl::types::messages::Messages {
            messages,
            topics: Vec::new(),
            chats,
            users: Vec::new(),
        },
    )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_holds_every_id_and_must_move_down() {
    let server = Server::new();
    let messages = vec![song(9, channel_peer(1)).into(), empty(8)];
    server.on(SEARCH, answer(messages, Vec::new()));
    server.on(
        SEARCH,
        Some(found(vec![song(9, channel_peer(1)).into()], 3, true)),
    );
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    let page = client
        .files(chat, TgFilter::Music, None, 100, "")
        .await
        .unwrap();
    assert_eq!((page.ids.clone(), page.files.len()), (vec![9, 8], 1));
    assert_eq!((page.count, page.empty, page.inexact), (2, true, false));
    let file = &page.files[0];
    assert_eq!(
        (file.chat, file.message, file.date, file.topic),
        (chat, 9, Some(1000), 1)
    );
    let stuck = client.files(chat, TgFilter::Music, Some(9), 100, "").await;
    assert_eq!(kind(stuck), Some(FailureKind::Protocol));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_files_before_a_message_are_one_read_of_the_history() {
    let server = Server::new();
    server.on(USERS, me(5));
    let messages = vec![song(7, user_peer(5)).into(), song(4, user_peer(5)).into()];
    server.on(HISTORY, answer(messages, Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let files = client.files_before(id(ChatKind::User, 5), 7).await.unwrap();
    assert_eq!(files.iter().map(|f| f.message).collect::<Vec<_>>(), [7, 4]);
    let sent = server.sent(HISTORY);
    let sent = f::messages::GetHistory::from_bytes_request(&sent);
    assert_eq!((sent.0, sent.1), (8, 100));
    assert_eq!(server.count(HISTORY), 1);
}

/// The offset id and limit of a `getHistory` of Saved Messages as it was sent.
trait Sent {
    fn from_bytes_request(sent: &[u8]) -> (i32, i32);
}

impl Sent for f::messages::GetHistory {
    fn from_bytes_request(sent: &[u8]) -> (i32, i32) {
        // method, inputPeerSelf, offset_id, offset_date, add_offset, limit
        let word = |at: usize| i32::from_le_bytes(sent[at..at + 4].try_into().unwrap());
        (word(8), word(20))
    }
}

fn restricted(platform: &str, reason: &str) -> Option<Vec<tl::enums::RestrictionReason>> {
    Some(vec![tl::types::RestrictionReason {
        platform: platform.into(),
        reason: reason.into(),
        text: "Not here".into(),
    }
    .into()])
}

fn ignored(reason: &str) -> Option<Vec<u8>> {
    let list = tl::types::JsonArray {
        value: vec![tl::types::JsonString {
            value: reason.into(),
        }
        .into()],
    };
    let entry = tl::types::JsonObjectValue {
        key: "ignore_restriction_reasons".into(),
        value: list.into(),
    };
    let object = tl::types::JsonObject {
        value: vec![entry.into()],
    };
    Some(bytes(tl::enums::help::AppConfig::Config(
        tl::types::help::AppConfig {
            hash: 0,
            config: object.into(),
        },
    )))
}

fn dialogs(dialogs: Vec<tl::enums::Dialog>, chats: Vec<tl::enums::Chat>) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::messages::Dialogs::Dialogs(
        tl::types::messages::Dialogs {
            dialogs,
            messages: Vec::new(),
            chats,
            users: Vec::new(),
        },
    )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_list_keeps_what_can_be_opened_and_its_hashes() {
    let server = Server::new();
    let mut left = channel(2, true);
    left.left = true;
    let mut min = channel(3, true);
    min.min = true;
    let mut bare = channel(4, true);
    bare.access_hash = None;
    let mut direct = channel(6, false);
    direct.monoforum = true;
    let mut moved = group(7);
    moved.migrated_to = Some(
        tl::types::InputChannel {
            channel_id: 8,
            access_hash: 80,
        }
        .into(),
    );
    let mut forum = channel(8, false);
    forum.forum = true;
    let peers = [1, 2, 3, 4, 6].map(channel_peer).into_iter();
    let peers = peers.chain([group_peer(7), channel_peer(8), group_peer(9), user_peer(5)]);
    server.on(
        DIALOGS,
        dialogs(
            peers.map(|peer| dialog(peer, 1, None)).collect(),
            vec![
                channel(1, true).into(),
                left.into(),
                min.into(),
                bare.into(),
                direct.into(),
                moved.into(),
                forum.into(),
                group(9).into(),
            ],
        ),
    );
    // The archive.
    server.on(DIALOGS, dialogs(Vec::new(), Vec::new()));
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let page = client.chats(None).await.unwrap();
    assert_eq!(server.count(DIALOGS), 1);
    let ids: Vec<i64> = page.chats.iter().map(|chat| chat.id.id).collect();
    assert_eq!(ids, [1, 8, 9]);
    let forum = &page.chats[1];
    assert!(forum.forum && forum.supergroup && forum.access_hash == 80);
    let last = client.chats(page.next.as_deref()).await.unwrap();
    assert_eq!((last.chats.len(), last.next), (0, None));
    let chat = id(ChatKind::Channel, 8);
    assert!(client
        .files(chat, TgFilter::Music, None, 100, "")
        .await
        .is_ok());
    let unlisted = client
        .files(id(ChatKind::Channel, 2), TgFilter::Music, None, 100, "")
        .await;
    assert_eq!(kind(unlisted), Some(FailureKind::ChatUnknown));
    assert_eq!(server.count(SEARCH), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forbidden_chat_is_not_found_and_a_forbidden_message_is_marked() {
    let server = Server::new();
    let mut shut = channel(1, true);
    shut.restriction_reason = restricted("all", "terms");
    server.on(APP_CONFIG, ignored("sensitive"));
    server.on(
        SEARCH,
        answer(vec![song(2, channel_peer(1)).into()], vec![shut.into()]),
    );
    let messages = [("all", "terms"), ("all", "sensitive"), ("wp", "terms")]
        .into_iter()
        .zip([4, 3, 2])
        .map(|((platform, reason), number)| {
            let mut message = song(number, channel_peer(2));
            message.restriction_reason = restricted(platform, reason);
            message.into()
        })
        .collect();
    server.on(HISTORY, answer(messages, vec![channel(2, true).into()]));
    let (client, _) = opened(&server, Kind::Account).await;
    let shut = known(&client, 1);
    let page = client.files(shut, TgFilter::Music, None, 100, "").await;
    assert_eq!(kind(page), Some(FailureKind::NotFound));
    // Known forbidden from now on: nothing more is asked about it.
    assert_eq!(
        kind(client.marks(&[shut]).await),
        Some(FailureKind::NotFound)
    );
    assert_eq!(
        kind(client.file(shut, 2).await),
        Some(FailureKind::NotFound)
    );
    assert_eq!((server.count(PEERS), server.count(IN_CHANNEL)), (0, 0));

    let open = known(&client, 2);
    let files = client.files_before(open, 4).await.unwrap();
    let marked: Vec<bool> = files.iter().map(|f| f.restricted).collect();
    assert_eq!(marked, [true, false, false]);
    assert_eq!(server.count(APP_CONFIG), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_the_list_shows_as_forbidden_is_gone_until_it_is_listed_again() {
    let shut_group = tl::types::ChatForbidden {
        id: 3,
        title: "Secret group".into(),
    };
    let shut_channel = tl::types::ChannelForbidden {
        broadcast: true,
        megagroup: false,
        monoforum: false,
        id: 4,
        access_hash: 40,
        title: "Secret chat name".into(),
        until_date: None,
    };
    let mut restricted_channel = channel(2, true);
    restricted_channel.restriction_reason = restricted("all", "terms");
    let peers = || {
        [
            group_peer(3),
            channel_peer(4),
            channel_peer(2),
            group_peer(9),
        ]
        .into_iter()
        .map(|peer| dialog(peer, 1, None))
        .collect()
    };
    let server = Server::new();
    server.on(APP_CONFIG, ignored("sensitive"));
    server.on(PEERS, rpc_error("PEER_ID_INVALID"));
    server.on(PEERS, peer_dialogs(Vec::new(), Vec::new()));
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let listed = |three: tl::enums::Chat, four: tl::enums::Chat| {
        let chats = vec![
            three,
            four,
            restricted_channel.clone().into(),
            group(9).into(),
        ];
        dialogs(peers(), chats)
    };
    server.on(DIALOGS, listed(shut_group.into(), shut_channel.into()));
    server.on(DIALOGS, listed(group(3).into(), channel(4, true).into()));
    let (client, _) = opened(&server, Kind::Account).await;
    let (three, nine) = (id(ChatKind::Group, 3), id(ChatKind::Group, 9));
    assert_eq!(
        kind(client.marks(&[three]).await),
        Some(FailureKind::ChatUnknown)
    );

    let page = client.chats(None).await.unwrap();
    assert_eq!(ids(&page), [2, 9]);
    let (two, four) = (id(ChatKind::Channel, 2), known(&client, 4));
    for gone in [three, four, two] {
        let marks = client.marks(&[gone]).await;
        assert_eq!(kind(marks), Some(FailureKind::NotFound));
        let files = client.files(gone, TgFilter::Music, None, 100, "").await;
        assert_eq!(kind(files), Some(FailureKind::NotFound));
        let before = client.files_before(gone, 4).await;
        assert_eq!(kind(before), Some(FailureKind::NotFound));
        let file = client.file(gone, 2).await;
        assert_eq!(kind(file), Some(FailureKind::NotFound));
    }
    assert_eq!((server.count(PEERS), server.count(SEARCH)), (1, 0));
    assert!(client.marks(&[nine]).await.is_ok());

    // Invited back, on the same connection.
    let page = client.chats(None).await.unwrap();
    assert_eq!(ids(&page), [3, 4, 2, 9]);
    for back in [three, four] {
        assert!(client.marks(&[back]).await.is_ok());
        let files = client.files(back, TgFilter::Music, None, 100, "").await;
        assert!(files.is_ok());
    }
    let marks = client.marks(&[two]).await;
    assert_eq!(kind(marks), Some(FailureKind::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_reads_by_id_only_what_is_the_chat_s_own() {
    let server = Server::new();
    let messages = vec![
        song(3, user_peer(5)).into(),
        song(4, user_peer(6)).into(),
        empty(5),
    ];
    server.on(MESSAGES, answer(messages, Vec::new()));
    server.on(CHANNELS, chats_of(vec![channel(1, true).into()]));
    let mut closed = channel(1, true);
    closed.noforwards = true;
    closed.restriction_reason = restricted("all", "terms");
    server.on(
        IN_CHANNEL,
        answer(vec![song(2, channel_peer(1)).into()], vec![closed.into()]),
    );
    let (client, _) = opened(&server, Kind::Bot).await;
    let owner = id(ChatKind::User, 5);
    let page = client.messages_by_id(owner, &[3, 4, 5]).await.unwrap();
    assert_eq!(
        page.files.iter().map(|f| f.message).collect::<Vec<_>>(),
        [3]
    );
    assert_eq!((page.answered, page.top), (3, 4));
    assert_eq!(page.files[0].topic, 1);
    let page = client
        .messages_by_id(id(ChatKind::Channel, 1), &[2])
        .await
        .unwrap();
    assert!(page.files[0].no_forwards && page.files[0].restricted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_channel_that_was_left_does_not_spoil_the_others() {
    let server = Server::new();
    let seen = |n| {
        let chats = vec![channel(n, true).into()];
        Some(bytes(tl::enums::messages::Chats::Chats(
            tl::types::messages::Chats { chats },
        )))
    };
    // Both together, then each alone.
    server.on(CHANNELS, rpc_error("CHANNEL_PRIVATE"));
    server.on(CHANNELS, seen(1));
    server.on(CHANNELS, rpc_error("CHANNEL_PRIVATE"));
    let (client, _) = opened(&server, Kind::Bot).await;
    let asked = [known(&client, 1), known(&client, 2)];
    let chats = client.channels(&asked).await.unwrap();
    assert_eq!(chats.iter().map(|c| c.id.id).collect::<Vec<_>>(), [1]);
    assert_eq!(server.count(CHANNELS), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channels_without_a_hash_are_asked_one_by_one() {
    let server = Server::new();
    for n in [1, 2, 3] {
        server.on(CHANNELS, chats_of(vec![channel(n, true).into()]));
    }
    server.on(CHANNELS, rpc_error("FLOOD_WAIT_9"));
    let (client, _) = opened(&server, Kind::Bot).await;
    let asked = [1, 2, 3, 4].map(|n| id(ChatKind::Channel, n));
    let failed = client.channels(&asked).await;
    assert_eq!(kind(failed), Some(FailureKind::RateLimited));
    assert_eq!(server.count(CHANNELS), 4);
    // Those answered before the failure are not asked alone again.
    let chats = client.channels(&asked[..3]).await;
    assert_eq!(kind(chats), Some(FailureKind::RateLimited));
    assert_eq!(server.count(CHANNELS), 5);
    // One request for the three: the last answer of the script.
    let sent = server.sent(CHANNELS);
    for hash in [10i64, 20, 30] {
        assert!(sent.windows(8).any(|w| w == hash.to_le_bytes()));
    }
}

fn sponsored() -> Option<Vec<u8>> {
    sponsored_with(&[None])
}

/// One message of each colour.
fn sponsored_with(colors: &[Option<tl::enums::PeerColor>]) -> Option<Vec<u8>> {
    let text = "🎵 t.me/x and more";
    let link = tl::types::MessageEntityUrl {
        offset: 3,
        length: 6,
    };
    let ad = tl::types::SponsoredMessage {
        recommended: false,
        can_report: true,
        random_id: vec![1, 2],
        url: "https://t.me/y".into(),
        title: "Title".into(),
        message: text.into(),
        entities: Some(vec![link.into()]),
        photo: None,
        media: Some(attached(document("video/mp4", Vec::new()))),
        color: None,
        button_text: "Open".into(),
        sponsor_info: None,
        additional_info: None,
        min_display_duration: None,
        max_display_duration: None,
    };
    Some(bytes(tl::enums::messages::SponsoredMessages::Messages(
        tl::types::messages::SponsoredMessages {
            posts_between: Some(10),
            start_delay: None,
            between_delay: None,
            messages: colors
                .iter()
                .map(|color| {
                    let mut ad = ad.clone();
                    ad.color = color.clone();
                    ad.into()
                })
                .collect(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sponsored_messages_are_read_and_their_three_reports_sent() {
    use tl::enums::channels::SponsoredMessageReportResult as R;
    let server = Server::new();
    server.on(ADS, sponsored());
    // boolTrue
    server.on(VIEW, Some(0x9972_75b5u32.to_le_bytes().to_vec()));
    server.on(CLICK, Some(0x9972_75b5u32.to_le_bytes().to_vec()));
    server.on(REPORT, Some(R::Reported.to_bytes()));
    server.on(REPORT, rpc_error("AD_EXPIRED"));
    server.on(REPORT, rpc_error("PREMIUM_ACCOUNT_REQUIRED"));
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    let page = client.sponsored(chat).await.unwrap();
    assert_eq!(
        (page.posts_between, page.first_after_posts),
        (Some(10), None)
    );
    let ad = &page.ads[0];
    assert_eq!(
        (ad.links[0].offset, ad.links[0].url.as_str()),
        (3, "https://t.me/x")
    );
    client.sponsored_viewed(&ad.random_id).await.unwrap();
    client
        .sponsored_clicked(&ad.random_id, true, false)
        .await
        .unwrap();
    for wanted in [
        TgReportOutcome::Reported,
        TgReportOutcome::Expired,
        TgReportOutcome::NeedsPremium,
    ] {
        let step = client.report_sponsored(&ad.random_id, &[]).await.unwrap();
        assert_eq!(step, TgReportStep::Done(wanted));
    }
    assert_eq!(
        (
            server.count(VIEW),
            server.count(CLICK),
            server.count(CONFIG)
        ),
        (1, 1, 0)
    );
}

fn numbered(color: i32) -> Option<tl::enums::PeerColor> {
    let found = tl::types::PeerColor {
        color: Some(color),
        background_emoji_id: None,
    };
    Some(found.into())
}

/// The colour 9 with a dark one, 10 without.
fn palette() -> Option<Vec<u8>> {
    let set = |colors: Vec<i32>| Some(tl::types::help::PeerColorSet { colors }.into());
    let option = |color_id, colors, dark_colors| {
        tl::types::help::PeerColorOption {
            hidden: false,
            color_id,
            colors,
            dark_colors,
            channel_min_level: None,
            group_min_level: None,
        }
        .into()
    };
    let colors = vec![
        option(3, set(vec![0x333333]), None),
        option(9, set(vec![0x111111, 0x999999]), set(vec![0x222222])),
        option(10, set(vec![0x444444]), None),
    ];
    let found = tl::types::help::PeerColors { hash: 1, colors };
    Some(bytes(tl::enums::help::PeerColors::Colors(found)))
}

type Accent = (Option<i32>, Option<i32>, Option<i32>);

async fn accents(client: &Client, chat: ChatId) -> Vec<Accent> {
    let page = client.sponsored(chat).await.unwrap();
    page.ads
        .iter()
        .map(|ad| (ad.color, ad.accent, ad.accent_dark))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_colours_of_the_palette_are_asked_for_once_and_only_when_named() {
    let collectible: tl::enums::PeerColor = tl::types::PeerColorCollectible {
        collectible_id: 1,
        gift_emoji_id: 2,
        background_emoji_id: 3,
        accent_color: 0x555555,
        colors: vec![1],
        dark_accent_color: Some(0x666666),
        dark_colors: None,
    }
    .into();
    let server = Server::new();
    // The six that are the app's own, and one that carries its accent.
    server.on(ADS, sponsored_with(&[numbered(3), Some(collectible), None]));
    server.on(
        ADS,
        sponsored_with(&[numbered(9), numbered(10), numbered(11)]),
    );
    server.on(COLORS, palette());
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    assert_eq!(
        accents(&client, chat).await,
        [
            (Some(3), None, None),
            (None, Some(0x555555), Some(0x666666)),
            (None, None, None),
        ]
    );
    assert_eq!(server.count(COLORS), 0);
    for _ in 0..2 {
        assert_eq!(
            accents(&client, chat).await,
            [
                (Some(9), Some(0x111111), Some(0x222222)),
                (Some(10), Some(0x444444), Some(0x444444)),
                (Some(11), None, None),
            ]
        );
    }
    assert_eq!(server.count(COLORS), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_palette_that_fails_costs_the_colour_and_not_the_message() {
    let server = Server::new();
    server.on(ADS, sponsored_with(&[numbered(9)]));
    server.on(COLORS, rpc_error("FLOOD_WAIT_60"));
    server.on(COLORS, palette());
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    for _ in 0..2 {
        assert_eq!(accents(&client, chat).await, [(Some(9), None, None)]);
    }
    assert_eq!(server.count(COLORS), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_palette_that_never_answers_costs_the_colour_and_not_the_message() {
    let server = Server::new();
    server.on(ADS, sponsored_with(&[numbered(9)]));
    server.on(COLORS, None);
    // The palette alone takes as long as the whole call may.
    let (client, _) = client_within(Vec::new(), Duration::from_secs(4));
    client
        .open(Some(&stored(Kind::Account, &server.dcs())))
        .await
        .unwrap();
    let chat = known(&client, 1);
    // Both wait for the one request.
    let (one, two) = tokio::join!(accents(&client, chat), accents(&client, chat));
    assert_eq!(
        [one, two],
        [[(Some(9), None, None)], [(Some(9), None, None)]]
    );
    let asked = server.count(COLORS);
    assert_eq!(accents(&client, chat).await, [(Some(9), None, None)]);
    assert_eq!(server.count(COLORS), asked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_ends_a_call_that_waits_for_the_palette() {
    let server = Server::new();
    server.on(ADS, sponsored_with(&[numbered(9)]));
    server.on(COLORS, None);
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    let waiting = Arc::clone(&client);
    let call = tokio::spawn(async move { waiting.sponsored(chat).await });
    until(|| server.count(COLORS) == 1).await;
    client.close().await;
    assert_eq!(kind(call.await.unwrap()), Some(FailureKind::Closed));
}

#[test]
fn nothing_secret_is_printed() {
    let step = SignInStep::Qr {
        link: "tg://login?token=secret".into(),
        left: 30,
    };
    assert_eq!(format!("{step:?}"), "SignInStep");
    assert_eq!(
        format!("{:?}", id(ChatKind::Channel, 1_357_924_680)),
        "ChatId"
    );
}

const FILE: u32 = f::upload::GetFile::CONSTRUCTOR_ID;
const FULL: u32 = f::channels::GetFullChannel::CONSTRUCTOR_ID;
const STATE: u32 = f::updates::GetState::CONSTRUCTOR_ID;
const BOX: u32 = f::updates::GetDifference::CONSTRUCTOR_ID;
const LOG: u32 = f::updates::GetChannelDifference::CONSTRUCTOR_ID;
const RESOLVE: u32 = f::contacts::ResolveUsername::CONSTRUCTOR_ID;
const EXPORT: u32 = f::auth::ExportLoginToken::CONSTRUCTOR_ID;

fn file_bytes(content: &[u8]) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::upload::File::File(
        tl::types::upload::File {
            r#type: tl::enums::storage::FileType::FileUnknown,
            mtime: 0,
            bytes: content.to_vec(),
        },
    )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parts_and_previews_of_a_file_are_read() {
    let server = Server::new();
    let mut with_preview = document("audio/mpeg", Vec::new());
    with_preview.dc_id = 2;
    with_preview.thumbs = Some(vec![
        tl::types::PhotoSize {
            r#type: "s".into(),
            w: 1,
            h: 1,
            size: 2,
        }
        .into(),
        tl::types::PhotoSize {
            r#type: "m".into(),
            w: 2,
            h: 2,
            size: 3,
        }
        .into(),
    ]);
    let mut posted = message(2, channel_peer(1), 0);
    posted.media = Some(attached(with_preview));
    server.on(IN_CHANNEL, answer(vec![posted.into()], Vec::new()));
    server.on(FILE, file_bytes(b"abc"));
    server.on(FILE, rpc_error("FILE_REFERENCE_EXPIRED"));
    server.on(FILE, rpc_error("LOCATION_INVALID"));
    server.on(FILE, rpc_error_of(401, "SOMETHING_NEW"));
    let (client, _) = opened(&server, Kind::Account).await;
    let file = client.file(known(&client, 1), 2).await.unwrap().unwrap();
    assert_eq!(client.thumbnail(&file).await.unwrap().unwrap(), b"abc");
    // The larger preview.
    assert!(server.sent(FILE).windows(2).any(|w| w == [1, b'm']));
    for (offset, limit) in [(1, 1024), (0, 1000), (0, 0), (1024, 1024 * 1024)] {
        let part = client.part(&file, offset, limit).await;
        assert_eq!(kind(part), Some(FailureKind::Protocol));
    }
    let expired = client.part(&file, 0, 1024).await;
    assert_eq!(kind(expired), Some(FailureKind::FileReferenceExpired));
    // Refused: this file is at fault. Not so with an error of the login.
    let refused = client.part(&file, 0, 1024).await;
    assert_eq!(kind(refused), Some(FailureKind::Protocol));
    let unknown = client.part(&file, 0, 1024).await;
    assert_eq!(kind(unknown), Some(FailureKind::Network));
    assert_eq!(server.count(FILE), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_follows_the_change_logs() {
    let server = Server::new();
    let state = |pts| -> tl::enums::updates::State {
        tl::types::updates::State {
            pts,
            qts: 0,
            date: 9,
            seq: 0,
            unread_count: 0,
        }
        .into()
    };
    server.on(STATE, Some(bytes(state(3))));
    let mut start = message(6, user_peer(5), 0);
    start.message = "/start code".into();
    server.on(
        BOX,
        Some(bytes(tl::enums::updates::Difference::Difference(
            tl::types::updates::Difference {
                new_messages: vec![song(7, user_peer(5)).into(), start.into()],
                new_encrypted_messages: Vec::new(),
                other_updates: vec![tl::types::UpdateDeleteMessages {
                    messages: vec![2],
                    pts: 4,
                    pts_count: 1,
                }
                .into()],
                chats: Vec::new(),
                users: Vec::new(),
                state: state(8),
            },
        ))),
    );
    server.on(
        LOG,
        Some(bytes(tl::enums::updates::ChannelDifference::Difference(
            tl::types::updates::ChannelDifference {
                r#final: true,
                pts: 12,
                timeout: None,
                new_messages: vec![song(4, channel_peer(1)).into()],
                other_updates: Vec::new(),
                chats: vec![channel(1, true).into()],
                users: Vec::new(),
            },
        ))),
    );
    server.on(CHANNELS, chats_of(vec![channel(1, true).into()]));
    server.on(FULL, rpc_error("CHANNEL_INVALID"));
    server.on(RESOLVE, rpc_error("USERNAME_NOT_OCCUPIED"));
    let (client, _) = opened(&server, Kind::Bot).await;
    let channel = id(ChatKind::Channel, 1);
    assert_eq!(client.mark(None).await.unwrap().pts, 3);
    assert_eq!(
        kind(client.mark(Some(channel)).await),
        Some(FailureKind::NotFound)
    );
    assert_eq!(server.count(FULL), 1);
    let owner = id(ChatKind::User, 5);
    let since = client.mark(None).await.unwrap();
    let changes = client.changes(owner, since).await.unwrap();
    assert_eq!((changes.files.len(), changes.deleted), (1, vec![2]));
    assert_eq!((changes.next.pts, changes.done), (8, true));
    let started = client.started_by("code", since).await.unwrap().writers;
    assert_eq!(started.len(), 1);
    assert_eq!(
        (started[0].user.id, started[0].message, started[0].code),
        (5, 6, true)
    );
    let changes = client.changes(channel, since).await.unwrap();
    assert_eq!(
        (changes.files.len(), changes.next.pts, changes.done),
        (1, 12, true)
    );
    let nobody = client.chat_of(Some("nobody"), None).await;
    assert_eq!(kind(nobody), Some(FailureKind::NotFound));
}

fn said(id: i32, peer: tl::enums::Peer, text: &str) -> tl::enums::Message {
    let mut said = message(id, peer, 0);
    said.message = text.into();
    said.into()
}

fn private_box(messages: Vec<tl::enums::Message>, users: Vec<tl::enums::User>) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::updates::Difference::Difference(
        tl::types::updates::Difference {
            new_messages: messages,
            new_encrypted_messages: Vec::new(),
            other_updates: Vec::new(),
            chats: Vec::new(),
            users,
            state: tl::types::updates::State {
                pts: 60,
                qts: 0,
                date: 9,
                seq: 0,
                unread_count: 0,
            }
            .into(),
        },
    )))
}

fn person(id: i64, name: &str, bot: bool) -> tl::enums::User {
    let mut person = user(id);
    person.first_name = Some(name.into());
    person.username = Some(format!("{name}_u"));
    person.bot = bot;
    // Both sit on one flag: without the number the answer cannot be read.
    person.bot_info_version = bot.then_some(1);
    person.into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_wrote_without_the_code_is_named_and_the_code_names_one() {
    let server = Server::new();
    let mut own = message(4, user_peer(9), 0);
    own.out = true;
    let group: tl::enums::Peer = tl::types::PeerChat { chat_id: 3 }.into();
    let talk = vec![
        said(1, user_peer(5), "/start"),
        said(2, group, "/start code"),
        said(3, user_peer(8), "/start code"),
        own.into(),
        said(5, user_peer(6), "hi"),
        said(6, user_peer(5), "/start other"),
    ];
    let users = vec![
        person(5, "Ann", false),
        person(6, "Bob", false),
        person(8, "Robot", true),
        person(9, "Own", false),
    ];
    server.on(BOX, private_box(talk.clone(), users.clone()));
    let mut with_code = talk;
    with_code.push(said(7, user_peer(6), "/start code"));
    server.on(BOX, private_box(with_code, users));
    let (client, _) = opened(&server, Kind::Bot).await;
    let since = TgMark {
        pts: 3,
        qts: 0,
        date: 9,
    };
    let heard = |found: &TgWriters| -> Vec<(i64, String, Option<String>, i32, bool)> {
        found
            .writers
            .iter()
            .map(|w| {
                let user = &w.user;
                (
                    user.id,
                    user.name.clone(),
                    user.username.clone(),
                    w.message,
                    w.code,
                )
            })
            .collect()
    };
    let found = client.started_by("code", since).await.unwrap();
    assert_eq!(
        heard(&found),
        [
            (5, "Ann".into(), Some("Ann_u".into()), 6, false),
            (6, "Bob".into(), Some("Bob_u".into()), 5, false),
        ]
    );
    assert_eq!(found.next, since);
    let found = client.started_by("code", since).await.unwrap();
    assert_eq!(
        heard(&found),
        [(6, "Bob".into(), Some("Bob_u".into()), 7, true)]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn past_a_lost_part_of_the_box_the_new_mark_is_read_and_kept() {
    let server = Server::new();
    server.on(
        BOX,
        Some(bytes(tl::enums::updates::Difference::TooLong(
            tl::types::updates::DifferenceTooLong { pts: 50 },
        ))),
    );
    server.on(
        BOX,
        private_box(
            vec![said(8, user_peer(5), "/start code")],
            vec![person(5, "Ann", false)],
        ),
    );
    let (client, _) = opened(&server, Kind::Bot).await;
    let since = TgMark {
        pts: 3,
        qts: 0,
        date: 9,
    };
    let found = client.started_by("code", since).await.unwrap();
    assert_eq!(found.writers.len(), 1);
    assert_eq!(found.next.pts, 50);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_qr_sign_in_is_asked_again_after_a_failure() {
    let server = Server::new();
    let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
        expires: 0,
        token: vec![1, 2, 3],
    }
    .into();
    server.on(EXPORT, rpc_error("SOMETHING_NEW"));
    server.on(EXPORT, Some(token.to_bytes()));
    let (client, _) = client_on(server.dcs());
    assert_eq!(kind(client.qr_next().await), Some(FailureKind::Network));
    let step = client.qr_next().await.unwrap();
    // A link past its time is still shown for the shortest wait.
    assert!(matches!(step, SignInStep::Qr { link, left: 5 } if link == "tg://login?token=AQID"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_qr_link_tells_how_long_it_lives() {
    let server = Server::new();
    let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
        expires: i32::MAX,
        token: vec![1],
    }
    .into();
    server.on(EXPORT, Some(token.to_bytes()));
    let (client, _) = client_on(server.dcs());
    let step = client.qr_next().await.unwrap();
    assert!(matches!(step, SignInStep::Qr { left: 30, .. }));
}

/// An answer nobody can read.
fn garbage() -> Option<Vec<u8>> {
    Some(vec![1, 2, 3, 4])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_unreadable_answer_about_a_chat_is_blamed_on_it() {
    let server = Server::new();
    server.on(USERS, garbage());
    server.on(DIALOGS, garbage());
    server.on(DIALOGS, rpc_error("CHANNEL_PRIVATE"));
    server.on(DIALOGS, rpc_error("CHANNEL_INVALID"));
    server.on(PEERS, garbage());
    server.on(SEARCH, garbage());
    let mut shut = channel(1, true);
    shut.restriction_reason = restricted("all", "terms");
    server.on(
        SEARCH,
        answer(vec![song(2, channel_peer(1)).into()], vec![shut.into()]),
    );
    server.on(APP_CONFIG, garbage());
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    // Of the account or its list.
    assert_eq!(kind(client.me().await), Some(FailureKind::Network));
    for _ in 0..3 {
        assert_eq!(kind(client.chats(None).await), Some(FailureKind::Network));
    }
    // Of the chat asked about.
    let marks = client.marks(&[chat]).await;
    assert_eq!(kind(marks), Some(FailureKind::Protocol));
    let files = client.files(chat, TgFilter::Music, None, 100, "").await;
    assert_eq!(kind(files), Some(FailureKind::Protocol));
    // Of what applies to every chat, met while reading this one.
    let files = client.files(chat, TgFilter::Music, None, 100, "").await;
    assert_eq!(kind(files), Some(FailureKind::Network));
    assert_eq!(server.count(APP_CONFIG), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_left_out_of_an_answer_is_not_gone() {
    let server = Server::new();
    server.on(IN_CHANNEL, answer(Vec::new(), Vec::new()));
    server.on(IN_CHANNEL, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = known(&client, 1);
    assert_eq!(
        kind(client.file(chat, 2).await),
        Some(FailureKind::Protocol)
    );
    assert_eq!(client.file(chat, 2).await, Ok(None));
}

/// One of many pages: channels `ids`, each with its newest message.
fn dialog_slice(ids: &[i64], date: i32) -> Option<Vec<u8>> {
    let peers = ids.iter().map(|&n| dialog(channel_peer(n), 1, None));
    Some(bytes(tl::enums::messages::Dialogs::Slice(
        tl::types::messages::DialogsSlice {
            count: 100,
            dialogs: peers.collect(),
            messages: ids
                .iter()
                .map(|&n| message(1, channel_peer(n), date).into())
                .collect(),
            chats: ids.iter().map(|&n| channel(n, true).into()).collect(),
            users: Vec::new(),
        },
    )))
}

fn ids(page: &telegram_core::client::types::TgChatPage) -> Vec<i64> {
    page.chats.iter().map(|chat| chat.id.id).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_list_ends_and_no_other_reading_of_it_takes_chats_away() {
    let server = Server::new();
    // Listing one, its second page asked for after that of listing two, which
    // found another chat on top.
    server.on(DIALOGS, dialog_slice(&[1, 2], 20));
    server.on(DIALOGS, dialog_slice(&[5, 1], 20));
    server.on(DIALOGS, dialog_slice(&[2, 3], 10));
    server.on(DIALOGS, dialog_slice(&[2, 3], 10));
    // The same page again: its answer was lost on the way to the app.
    server.on(DIALOGS, dialog_slice(&[2, 3], 10));
    // The end of the folder, its first page again, the archive.
    server.on(DIALOGS, dialog_slice(&[], 0));
    server.on(DIALOGS, dialog_slice(&[4, 1], 30));
    server.on(DIALOGS, dialogs(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let one = client.chats(None).await.unwrap();
    let two = client.chats(None).await.unwrap();
    assert_eq!((ids(&one), ids(&two)), (vec![1, 2], vec![5, 1]));
    let two = client.chats(two.next.as_deref()).await.unwrap();
    assert_eq!(ids(&two), [2, 3]);
    for _ in 0..2 {
        let again = client.chats(one.next.as_deref()).await.unwrap();
        assert_eq!(ids(&again), [3]);
        assert_eq!(again.next.is_some(), two.next.is_some());
    }
    let mut next = two.next;
    let mut rest = Vec::new();
    while let Some(token) = next {
        let page = client.chats(Some(&token)).await.unwrap();
        rest.extend(ids(&page));
        next = page.next;
    }
    assert_eq!(rest, [4]);
    assert_eq!(server.count(DIALOGS), 8);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_list_that_goes_round_is_not_a_whole_one() {
    let server = Server::new();
    server.on(DIALOGS, dialog_slice(&[1, 2], 20));
    let (client, _) = opened(&server, Kind::Account).await;
    let page = client.chats(None).await.unwrap();
    let round = client.chats(page.next.as_deref()).await;
    assert_eq!(kind(round), Some(FailureKind::Network));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_bot_sign_in_can_still_be_taken_back() {
    let server = Server::new();
    server.hold(BOT);
    server.on(OUT, rpc_error("SOMETHING_NEW"));
    let (client, _) = client_on(server.dcs());
    let held = client.sign_in_bot(TOKEN.into()).await;
    assert_eq!(kind(held), Some(FailureKind::Timeout));
    assert_eq!(client.cancel_sign_in().await, Ok(true));
    assert_eq!((server.count(BOT), server.count(OUT)), (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_sign_in_without_an_answer_can_still_be_taken_back() {
    let server = Server::new();
    server.hang_up(BOT);
    server.on(OUT, rpc_error("SOMETHING_NEW"));
    let (client, delivered) = client_on(server.dcs());
    let lost = client.sign_in_bot(TOKEN.into()).await;
    assert_eq!(kind(lost), Some(FailureKind::Network));
    assert_eq!(client.cancel_sign_in().await, Ok(true));
    assert_eq!((server.count(BOT), server.count(OUT)), (1, 1));
    assert_eq!(client.cancel_sign_in().await, Ok(false));
    assert!(delivered.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_token_sent_again_first_takes_the_lost_sign_in_back() {
    // What the lost session answers to the sign-out, and what is left of it.
    for (out, left_open) in [
        (rpc_error("AUTH_KEY_UNREGISTERED"), false),
        (rpc_error("SOMETHING_NEW"), true),
        (None, true),
    ] {
        let server = Server::new();
        server.hang_up(BOT);
        server.on(BOT, signed_in());
        server.on(OUT, out);
        // A second is what an attempt leaves for the sign-out.
        let (client, _) = client_within(server.dcs(), Duration::from_secs(5));
        let lost = client.sign_in_bot(TOKEN.into()).await;
        assert_eq!(kind(lost), Some(FailureKind::Network));
        let started = tokio::time::Instant::now();
        let step = client.sign_in_bot(TOKEN.into()).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(matches!(step, SignInStep::Done { .. }));
        assert_eq!((server.count(BOT), server.count(OUT)), (2, 1));
        assert_eq!(client.cancel_sign_in().await, Ok(left_open));
        assert_eq!(client.cancel_sign_in().await, Ok(false));
        assert_eq!(server.count(OUT), 1);
    }
}

/// A place of the box that was never read has no date.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_box_is_never_asked_from_no_date() {
    let server = Server::new();
    let empty = tl::types::updates::DifferenceEmpty { date: 9, seq: 0 };
    let empty = tl::enums::updates::Difference::Empty(empty);
    server.on(BOX, Some(bytes(empty)));
    let (client, _) = opened(&server, Kind::Bot).await;
    let since = telegram_core::client::types::TgMark {
        pts: 1,
        ..Default::default()
    };
    let changes = client.changes(id(ChatKind::User, 5), since).await.unwrap();
    assert_eq!((changes.next.pts, changes.next.date), (1, 9));
    // method, flags, pts, date, qts
    let sent = server.sent(BOX);
    assert_eq!(sent[12..16], 1i32.to_le_bytes());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_is_told_apart_and_topics_keep_their_titles() {
    let server = Server::new();
    let chats = |chat: tl::enums::Chat| {
        Some(bytes(tl::enums::messages::Chats::Chats(
            tl::types::messages::Chats { chats: vec![chat] },
        )))
    };
    let mut forum = channel(1, false);
    forum.forum = true;
    let mut left = channel(1, true);
    left.left = true;
    server.on(CHANNELS, chats(forum.into()));
    server.on(CHANNELS, chats(left.into()));
    server.on(CHANNELS, rpc_error("CHANNEL_INVALID"));
    let resolved = |peer, chats| {
        Some(bytes(tl::enums::contacts::ResolvedPeer::Peer(
            tl::types::contacts::ResolvedPeer {
                peer,
                chats,
                users: Vec::new(),
            },
        )))
    };
    server.on(RESOLVE, resolved(user_peer(5), Vec::new()));
    server.on(RESOLVE, resolved(group_peer(3), vec![group(3).into()]));
    let titles = f::messages::GetForumTopicsById::CONSTRUCTOR_ID;
    server.on(titles, rpc_error("CHANNEL_INVALID"));
    server.on(titles, rpc_error("CHANNEL_FORUM_MISSING"));
    let (client, _) = opened(&server, Kind::Bot).await;
    let found = client.chat_of(None, Some(1)).await.unwrap();
    assert!(found.forum && found.supergroup);
    assert_eq!((found.id.id, found.access_hash), (1, 10));
    for _ in 0..2 {
        let refused = client.chat_of(None, Some(1)).await;
        assert_eq!(kind(refused), Some(FailureKind::NotMember));
    }
    for wanted in [FailureKind::NotAChannel, FailureKind::BasicGroup] {
        assert_eq!(kind(client.chat_of(Some("name"), None).await), Some(wanted));
    }
    for wanted in [FailureKind::NotFound, FailureKind::Protocol] {
        let topics = client.topic_titles(found.id, vec![1]).await;
        assert_eq!(kind(topics), Some(wanted));
    }
}

/// On one thread, so that nothing closes the connection while the call is polled.
#[tokio::test]
async fn a_sign_in_whose_call_was_dropped_at_the_end_is_answered_by_the_next() {
    let server = Server::new();
    server.on(SEND, code_sent_after(30));
    server.on(SIGN, signed_in());
    server.on(USERS, me(77));
    let (client, delivered) = client_on(server.dcs());
    client.send_code("9996621234".into()).await.unwrap();
    let mut call = Box::pin(client.submit_code("22222".into()));
    // Dropped once the session is delivered, while its connection closes.
    std::future::poll_fn(|cx| {
        let answered = call.as_mut().poll(cx).is_ready();
        assert!(!answered, "dropped too late to tell anything");
        if delivered.lock().unwrap().is_empty() {
            return std::task::Poll::Pending;
        }
        std::task::Poll::Ready(())
    })
    .await;
    drop(call);
    let step = client.submit_code("22222".into()).await.unwrap();
    assert!(matches!(&step, SignInStep::Done { user } if user.id == 77));
    assert_eq!(client.me().await.unwrap().id, 77);
    assert_eq!(delivered.lock().unwrap().len(), 1);
    assert_eq!((server.count(SIGN), server.count(OUT)), (1, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_never_takes_a_second_session() {
    let server = Server::new();
    server.on(USERS, me(5));
    let (client, _) = opened(&server, Kind::Account).await;
    let session = stored(Kind::Account, &server.dcs());
    assert!(client.open(Some(&session)).await.is_err());
    assert!(client.sign_in_bot(TOKEN.into()).await.is_err());
    assert!(client.send_code("9996621234".into()).await.is_err());
    assert_eq!(client.me().await.unwrap().id, 5);
    assert_eq!((server.count(BOT), server.count(SEND)), (0, 0));
}

/// A stored session keeps no hash of a channel: whichever request comes first
/// asks for it, and carries it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_asks_for_the_hash_of_a_channel_before_its_first_request() {
    let titles = f::messages::GetForumTopicsById::CONSTRUCTOR_ID;
    let chat = id(ChatKind::Channel, 1);
    // `channel(1)` of the fake has the hash 10.
    let hash = 10i64.to_le_bytes();
    for method in [IN_CHANNEL, FULL, LOG, titles] {
        let server = Server::new();
        server.on(CHANNELS, chats_of(vec![channel(1, true).into()]));
        // Only what was sent matters here.
        server.on(method, rpc_error("SOMETHING_NEW"));
        let (client, _) = opened(&server, Kind::Bot).await;
        for _ in 0..2 {
            let failed = match method {
                IN_CHANNEL => kind(client.file(chat, 2).await),
                FULL => kind(client.mark(Some(chat)).await),
                LOG => kind(client.changes(chat, Default::default()).await),
                _ => kind(client.topic_titles(chat, vec![1]).await),
            };
            assert_eq!(failed, Some(FailureKind::Network));
        }
        assert!(server.sent(method).windows(8).any(|w| w == hash));
        assert_eq!((server.count(CHANNELS), server.count(method)), (1, 2));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_made_together_ask_for_a_hash_once() {
    let server = Server::new();
    server.on(CHANNELS, chats_of(vec![channel(1, true).into()]));
    server.on(IN_CHANNEL, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Bot).await;
    let chat = id(ChatKind::Channel, 1);
    let (one, two, three) = tokio::join!(
        client.file(chat, 2),
        client.file(chat, 2),
        client.file(chat, 2)
    );
    assert!(one.is_ok() && two.is_ok() && three.is_ok());
    assert_eq!((server.count(CHANNELS), server.count(IN_CHANNEL)), (1, 3));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_refusal_of_the_channel_makes_it_gone_before_the_first_request() {
    let mut left = channel(1, true);
    left.left = true;
    let shut = tl::types::ChannelForbidden {
        broadcast: true,
        megagroup: false,
        monoforum: false,
        id: 1,
        access_hash: 10,
        title: "Secret".into(),
        until_date: None,
    };
    use FailureKind as K;
    for (answer, wanted) in [
        (rpc_error("CHANNEL_PRIVATE"), K::NotFound),
        (rpc_error("CHANNEL_INVALID"), K::NotFound),
        (chats_of(Vec::new()), K::NotFound),
        (chats_of(vec![shut.into()]), K::NotFound),
        (chats_of(vec![left.into()]), K::NotFound),
        (rpc_error("FLOOD_WAIT_900"), K::RateLimited),
        (rpc_error("SOMETHING_NEW"), K::Network),
    ] {
        let server = Server::new();
        server.on(CHANNELS, answer);
        let (client, _) = opened(&server, Kind::Bot).await;
        let chat = id(ChatKind::Channel, 1);
        assert_eq!(kind(client.mark(Some(chat)).await), Some(wanted));
        assert_eq!(kind(client.file(chat, 2).await), Some(wanted));
        assert_eq!((server.count(FULL), server.count(IN_CHANNEL)), (0, 0));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moved_bot_is_followed_when_it_asks_for_a_hash() {
    let server = Server::new();
    server.on(CHANNELS, rpc_error("USER_MIGRATE_3"));
    server.on(CHANNELS, chats_of(vec![channel(1, true).into()]));
    server.on(IN_CHANNEL, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Bot).await;
    let found = client.file(id(ChatKind::Channel, 1), 2).await;
    assert!(found.unwrap().is_none());
    let calls = server.calls();
    assert!(calls.contains(&(3, CHANNELS)) && calls.contains(&(3, IN_CHANNEL)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_and_a_private_chat_ask_for_no_hash() {
    let server = Server::new();
    server.on(IN_CHANNEL, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let unknown = client.file(id(ChatKind::Channel, 1), 2).await;
    assert_eq!(kind(unknown), Some(FailureKind::ChatUnknown));
    assert!(client.file(known(&client, 1), 2).await.unwrap().is_none());
    assert_eq!(server.count(CHANNELS), 0);

    let server = Server::new();
    server.on(MESSAGES, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Bot).await;
    let owner = id(ChatKind::User, 5);
    assert!(client.file(owner, 2).await.unwrap().is_none());
    assert_eq!(server.count(CHANNELS), 0);
}

fn asked(q: &str, offset_rate: i32, offset_peer: tl::enums::InputPeer, offset_id: i32) -> Vec<u8> {
    f::messages::SearchGlobal {
        broadcasts_only: false,
        groups_only: false,
        users_only: false,
        folder_id: None,
        community: None,
        q: q.into(),
        filter: tl::enums::MessagesFilter::InputMessagesFilterMusic,
        min_date: 0,
        max_date: 0,
        offset_rate,
        offset_peer,
        offset_id,
        limit: 100,
    }
    .to_bytes()
}

fn slice(
    next_rate: Option<i32>,
    messages: Vec<tl::enums::Message>,
    chats: Vec<tl::enums::Chat>,
    users: Vec<tl::enums::User>,
) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::messages::Messages::Slice(
        tl::types::messages::MessagesSlice {
            inexact: false,
            count: 50,
            next_rate,
            offset_id_offset: None,
            search_flood: None,
            messages,
            topics: Vec::new(),
            chats,
            users,
        },
    )))
}

fn named_channel(channel_id: i64, access_hash: i64) -> tl::enums::InputPeer {
    tl::types::InputPeerChannel {
        channel_id,
        access_hash,
    }
    .into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_of_every_chat_tells_of_each_and_goes_on_from_the_last() {
    let server = Server::new();
    let mut shut = channel(2, true);
    shut.restriction_reason = restricted("all", "terms");
    let mut min = channel(3, true);
    min.min = true;
    min.access_hash = Some(999);
    let messages = vec![
        song(9, user_peer(5)).into(),
        song(8, channel_peer(2)).into(),
        song(7, group_peer(4)).into(),
        song(6, channel_peer(1)).into(),
        song(5, channel_peer(3)).into(),
    ];
    let chats = vec![
        channel(1, true).into(),
        shut.into(),
        min.into(),
        group(4).into(),
    ];
    server.on(APP_CONFIG, ignored("sensitive"));
    server.on(
        EVERY,
        slice(Some(777), messages, chats, vec![user(5).into()]),
    );
    // No rate: the date of the last message stands for it.
    let last = vec![song(4, user_peer(5)).into()];
    let bot = person(5, "Robot", true);
    server.on(EVERY, slice(None, last, Vec::new(), vec![bot]));
    server.on(EVERY, answer(Vec::new(), Vec::new()));
    // After the end: the forbidden chat, with no word of it.
    let messages = vec![song(3, channel_peer(2)).into()];
    let chats = vec![channel(2, true).into()];
    server.on(EVERY, slice(None, messages, chats, Vec::new()));
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let three = known(&client, 3);

    let page = client
        .search_all("song", TgFilter::Music, None, 500)
        .await
        .unwrap();
    assert_eq!(
        server.sent(EVERY),
        asked("song", 0, tl::enums::InputPeer::Empty, 0)
    );
    let files: Vec<i32> = page.files.iter().map(|f| f.message).collect();
    assert_eq!(files, [9, 7, 6, 5]);
    let told: Vec<(ChatKind, i64, i64)> = page
        .chats
        .iter()
        .map(|c| (c.id.kind, c.id.id, c.access_hash))
        .collect();
    assert_eq!(
        told,
        [
            (ChatKind::User, 5, 50),
            (ChatKind::Group, 4, 0),
            (ChatKind::Channel, 1, 10),
            (ChatKind::Channel, 3, 30),
        ]
    );

    assert!(page.chats.iter().all(|c| !c.bot));

    let second = client
        .search_all("song", TgFilter::Music, page.next.as_deref(), 100)
        .await
        .unwrap();
    assert!(second.chats[0].bot);
    // The `min` channel is named by the hash kept from before, not its own.
    assert_eq!(
        server.sent(EVERY),
        asked("song", 777, named_channel(3, 30), 5)
    );
    let end = client
        .search_all("song", TgFilter::Music, second.next.as_deref(), 100)
        .await
        .unwrap();
    let private = tl::types::InputPeerUser {
        user_id: 5,
        access_hash: 50,
    };
    assert_eq!(server.sent(EVERY), asked("song", 1000, private.into(), 4));
    assert_eq!((end.files.len(), end.next), (0, None));

    // A channel of the results opens at once; the forbidden one does not.
    for chat in [id(ChatKind::Channel, 1), three] {
        assert!(client
            .files(chat, TgFilter::Music, None, 100, "")
            .await
            .is_ok());
    }
    let shut = client
        .files(id(ChatKind::Channel, 2), TgFilter::Music, None, 100, "")
        .await;
    assert_eq!(kind(shut), Some(FailureKind::NotFound));

    // Once forbidden, a chat stays out also when a result does not say so.
    let again = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    assert!(again.oldest.is_some());
    assert_eq!((again.files.len(), again.chats.len()), (0, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_that_ends_in_a_chat_of_no_known_hash_is_kept() {
    let server = Server::new();
    let mut min = channel(3, true);
    min.min = true;
    let messages = vec![
        song(9, channel_peer(1)).into(),
        song(5, channel_peer(3)).into(),
    ];
    let chats = vec![channel(1, true).into(), min.into()];
    server.on(EVERY, slice(Some(777), messages, chats, Vec::new()));
    server.on(EVERY, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let page = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    assert_eq!(page.files.len(), 2);
    client
        .search_all("song", TgFilter::Music, page.next.as_deref(), 100)
        .await
        .unwrap();
    assert_eq!(
        server.sent(EVERY),
        asked("song", 777, named_channel(3, 0), 5)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_that_does_not_move_or_says_nothing_is_refused() {
    let server = Server::new();
    server.on(
        EVERY,
        slice(
            Some(777),
            vec![song(6, channel_peer(1)).into()],
            vec![channel(1, true).into()],
            Vec::new(),
        ),
    );
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    for (query, token) in [("", None), ("  ", None), ("song", Some("junk"))] {
        let refused = client.search_all(query, TgFilter::Music, token, 100).await;
        assert!(refused.is_err(), "{query:?}");
    }
    assert_eq!(server.count(EVERY), 0);

    let page = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    let stuck = client
        .search_all("song", TgFilter::Music, page.next.as_deref(), 100)
        .await;
    // No chat is to blame, as with the chat list.
    assert_eq!(kind(stuck), Some(FailureKind::Network));

    // The text of a search in one chat goes as given.
    let chat = known(&client, 1);
    for query in ["", "song"] {
        client
            .files(chat, TgFilter::Music, None, 100, query)
            .await
            .unwrap();
        let expected = f::messages::Search {
            peer: named_channel(1, 10),
            q: query.into(),
            from_id: None,
            saved_peer_id: None,
            saved_reaction: None,
            top_msg_id: None,
            filter: tl::enums::MessagesFilter::InputMessagesFilterMusic,
            min_date: 0,
            max_date: 0,
            offset_id: 0,
            add_offset: 0,
            limit: 100,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        assert_eq!(server.sent(SEARCH), expected.to_bytes());
    }

    let (bot, _) = opened(&server, Kind::Bot).await;
    let refused = bot.search_all("song", TgFilter::Music, None, 100).await;
    assert!(refused.is_err());
    assert_eq!(server.count(EVERY), 2);
}

fn private(user_id: i64, access_hash: i64) -> Vec<u8> {
    let peer: tl::enums::InputPeer = tl::types::InputPeerUser {
        user_id,
        access_hash,
    }
    .into();
    peer.to_bytes()
}

/// Whether the newest request of `method` named `peer`.
fn named_in(server: &Server, method: u32, peer: &[u8]) -> bool {
    server.sent(method).windows(peer.len()).any(|w| w == peer)
}

fn own(n: i64) -> tl::types::User {
    let mut me = user(n);
    me.is_self = true;
    me
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_list_tells_of_private_chats_that_can_be_opened() {
    let server = Server::new();
    let mut partial = user(7);
    partial.min = true;
    let mut shut = user(8);
    shut.restriction_reason = restricted("all", "terms");
    shut.bot = true;
    // Both sit on one flag: without the number the answer cannot be read.
    shut.bot_info_version = Some(1);
    server.on(APP_CONFIG, ignored("sensitive"));
    server.on(
        DIALOGS,
        Some(bytes(tl::enums::messages::Dialogs::Dialogs(
            tl::types::messages::Dialogs {
                dialogs: [5, 6, 7, 8].map(|n| dialog(user_peer(n), 1, None)).into(),
                messages: Vec::new(),
                chats: Vec::new(),
                users: vec![own(5).into(), user(6).into(), partial.into(), shut.into()],
            },
        ))),
    );
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let page = client.chats(None).await.unwrap();
    // Neither Saved Messages nor a person without a hash that opens them.
    let told: Vec<(ChatKind, i64, i64)> = page
        .chats
        .iter()
        .map(|c| (c.id.kind, c.id.id, c.access_hash))
        .collect();
    assert_eq!(told, [(ChatKind::User, 6, 60), (ChatKind::User, 8, 80)]);
    assert!(page.chats[1].restriction.is_some());
    assert_eq!([page.chats[0].bot, page.chats[1].bot], [false, true]);

    let friend = id(ChatKind::User, 6);
    client
        .files(friend, TgFilter::Music, None, 100, "")
        .await
        .unwrap();
    assert!(named_in(&server, SEARCH, &private(6, 60)));
    let refused = client
        .files(id(ChatKind::User, 8), TgFilter::Music, None, 100, "")
        .await;
    assert_eq!(kind(refused), Some(FailureKind::NotFound));
    assert_eq!((server.count(SEARCH), server.count(USERS)), (1, 0));
}

/// On a later connection only the hash is kept: the answer itself tells that a
/// bot is forbidden here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_chat_with_a_forbidden_user_is_not_found() {
    let server = Server::new();
    let mut shut = user(8);
    shut.restriction_reason = restricted("all", "terms");
    server.on(APP_CONFIG, ignored("sensitive"));
    server.on(
        SEARCH,
        slice(None, Vec::new(), Vec::new(), vec![shut.into()]),
    );
    let (client, _) = opened(&server, Kind::Account).await;
    let chat = id(ChatKind::User, 8);
    client.remember([(chat, 80)]);
    let refused = client.files(chat, TgFilter::Music, None, 100, "").await;
    assert_eq!(kind(refused), Some(FailureKind::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_chat_without_a_hash_is_unknown_and_never_saved_messages() {
    let server = Server::new();
    server.on(USERS, me(5));
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    server.on(MESSAGES, answer(vec![empty(2)], Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let (saved, friend) = (id(ChatKind::User, 5), id(ChatKind::User, 6));
    let unknown = FailureKind::ChatUnknown;
    let found = client.files(friend, TgFilter::Music, None, 100, "").await;
    assert_eq!(kind(found), Some(unknown));
    assert_eq!(kind(client.files_before(friend, 2).await), Some(unknown));
    assert_eq!(kind(client.marks(&[friend]).await), Some(unknown));
    assert_eq!(kind(client.file(friend, 2).await), Some(unknown));
    assert_eq!(
        (
            server.count(SEARCH),
            server.count(HISTORY),
            server.count(PEERS)
        ),
        (0, 0, 0)
    );

    // Saved Messages needs no hash, and who we are is asked once.
    client
        .files(saved, TgFilter::Music, None, 100, "")
        .await
        .unwrap();
    assert_eq!(server.count(USERS), 1);

    // A part whose file reference ran out asks for the message again.
    client.remember([(friend, 60)]);
    assert!(client.file(friend, 2).await.unwrap().is_none());
    // Zero is no hash: it hides none.
    client.remember([(friend, 0)]);
    client
        .files(friend, TgFilter::Music, None, 100, "")
        .await
        .unwrap();
    assert!(named_in(&server, SEARCH, &private(6, 60)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hash_of_a_partial_user_does_not_replace_a_good_one() {
    let server = Server::new();
    let mut partial = user(6);
    partial.min = true;
    partial.access_hash = Some(999);
    server.on(
        EVERY,
        slice(
            Some(777),
            vec![song(9, user_peer(6)).into()],
            Vec::new(),
            vec![partial.into()],
        ),
    );
    server.on(SEARCH, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let friend = id(ChatKind::User, 6);
    client.remember([(friend, 60)]);
    let page = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    assert_eq!(page.chats[0].access_hash, 60);
    client
        .files(friend, TgFilter::Music, None, 100, "")
        .await
        .unwrap();
    assert!(named_in(&server, SEARCH, &private(6, 60)));
    // The next page starts after that chat, named by the good hash.
    client
        .search_all("song", TgFilter::Music, page.next.as_deref(), 100)
        .await
        .ok();
    assert!(named_in(&server, EVERY, &private(6, 60)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_leaves_out_chats_we_are_not_in_and_dates_its_oldest_message() {
    let server = Server::new();
    let mut left = group(2);
    left.left = true;
    let mut moved = group(3);
    moved.migrated_to = Some(
        tl::types::InputChannel {
            channel_id: 30,
            access_hash: 300,
        }
        .into(),
    );
    let mut direct = channel(4, false);
    direct.monoforum = true;
    let mut gone = channel(5, true);
    gone.left = true;
    // No file, and the oldest of the page.
    let words = message(1, group_peer(2), 400);
    let messages = vec![
        song(9, group_peer(2)).into(),
        song(8, group_peer(3)).into(),
        song(7, channel_peer(4)).into(),
        song(6, channel_peer(5)).into(),
        message(5, channel_peer(1), 500).into(),
        words.into(),
    ];
    let chats = vec![
        left.into(),
        moved.into(),
        direct.into(),
        gone.into(),
        channel(1, true).into(),
    ];
    server.on(EVERY, slice(Some(1), messages, chats, Vec::new()));
    server.on(EVERY, answer(Vec::new(), Vec::new()));
    let (client, _) = opened(&server, Kind::Account).await;
    let page = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    assert_eq!(page.files.len(), 0);
    assert_eq!(page.chats.iter().map(|c| c.id.id).collect::<Vec<_>>(), [1]);
    assert_eq!(page.oldest, Some(400));
    let empty = client
        .search_all("song", TgFilter::Music, None, 100)
        .await
        .unwrap();
    assert_eq!(empty.oldest, None);
}

/// A remembered hash of a person is for reading: the way to message a bot still
/// takes only one Telegram says is a bot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hash_of_a_person_opens_no_way_to_message_them() {
    let server = Server::new();
    server.on(USERS, Some(bytes(vec![tl::enums::User::User(user(6))])));
    let (client, _) = opened(&server, Kind::Account).await;
    client.remember([(id(ChatKind::User, 6), 60)]);
    let refused = client.open_bot(6, 60).await;
    assert_eq!(kind(refused), Some(FailureKind::NotFound));
    assert_eq!(server.count(f::messages::SendMessage::CONSTRUCTOR_ID), 0);
}
