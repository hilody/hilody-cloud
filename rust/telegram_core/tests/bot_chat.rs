//! Talking to a bot, against stand-in datacenters on 127.0.0.1.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::fake::{attached, bytes, channel, channel_peer, document, message, user};
use common::stand::{rpc_error, rpc_error_of, Server, HASH};
use grammers_tl_types::{self as tl, functions as f, Deserializable, Identifiable, Serializable};
use telegram_core::client::types::{ChatId, ChatKind, TgBot, TgButtonKind, TgSent};
use telegram_core::client::{Client, Config, Failure, FailureKind};
use telegram_core::connection::Limits;
use telegram_core::session::TgSession;
use telegram_core::{Env, Kind};

const RESOLVE: u32 = f::contacts::ResolveUsername::CONSTRUCTOR_ID;
const HISTORY: u32 = f::messages::GetHistory::CONSTRUCTOR_ID;
const MESSAGES: u32 = f::messages::GetMessages::CONSTRUCTOR_ID;
const INLINE: u32 = f::messages::GetInlineBotResults::CONSTRUCTOR_ID;
const SEND: u32 = f::messages::SendMessage::CONSTRUCTOR_ID;
const PRESS: u32 = f::messages::GetBotCallbackAnswer::CONSTRUCTOR_ID;
const USERS: u32 = f::users::GetUsers::CONSTRUCTOR_ID;

async fn opened(server: &Server, kind: Kind) -> Arc<Client> {
    let session = TgSession::new_as(kind, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    session.preset(&server.dcs()).unwrap();
    let config = Config {
        env: Env::Test,
        api_id: 4242,
        api_hash: HASH.into(),
        // One attempt is long enough for the ping that tells a held request.
        limits: Limits {
            request: Duration::from_millis(1500),
            total: Duration::from_millis(4000),
            close: Duration::from_millis(400),
        },
        dcs: Vec::new(),
    };
    let client = Arc::new(Client::new(config, Arc::new(|_: &[u8]| {})));
    client.open(Some(&session.stored().unwrap())).await.unwrap();
    client
}

fn peer(user_id: i64) -> tl::enums::Peer {
    tl::types::PeerUser { user_id }.into()
}

fn resolved(peer: tl::enums::Peer, bot: Option<bool>) -> Option<Vec<u8>> {
    let mut found = user(5);
    found.bot = bot == Some(true);
    // One flag with `bot` on the wire.
    found.bot_info_version = found.bot.then_some(1);
    found.first_name = Some("Secret".into());
    found.username = Some("some_bot".into());
    let (users, chats) = match bot {
        Some(_) => (vec![found.into()], Vec::new()),
        None => (Vec::new(), vec![channel(5, true).into()]),
    };
    Some(bytes(tl::enums::contacts::ResolvedPeer::Peer(
        tl::types::contacts::ResolvedPeer { peer, chats, users },
    )))
}

/// An account that has found bot 5.
async fn talking() -> (Server, Arc<Client>, TgBot) {
    let server = Server::new();
    server.on(RESOLVE, resolved(peer(5), Some(true)));
    let client = opened(&server, Kind::Account).await;
    let bot = client.find_bot("some_bot").await.unwrap();
    (server, client, bot)
}

fn kind<T>(answer: Result<T, Failure>) -> Option<FailureKind> {
    answer.err().map(|failure| failure.kind)
}

fn answer(messages: Vec<tl::enums::Message>) -> Option<Vec<u8>> {
    Some(bytes(tl::enums::messages::Messages::Messages(
        tl::types::messages::Messages {
            messages,
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    )))
}

fn said(id: i32, from: i64, text: &str) -> tl::types::Message {
    let mut said = message(id, peer(from), 100);
    said.message = text.into();
    said
}

fn inline(text: &str, kind: tl::enums::InlineButtonType) -> tl::enums::KeyboardInlineButton {
    tl::types::KeyboardInlineButton {
        style: None,
        text: text.into(),
        r#type: kind,
    }
    .into()
}

#[tokio::test]
async fn only_a_bot_is_found() {
    let (_, client, bot) = talking().await;
    assert_eq!((bot.id, bot.name.as_str()), (5, "Secret"));
    assert_eq!(bot.username.as_deref(), Some("some_bot"));
    assert_eq!(client.bot(5), Ok(bot));
    assert_eq!(kind(client.bot(6)), Some(FailureKind::ChatUnknown));

    for found in [
        resolved(peer(5), Some(false)),
        resolved(channel_peer(5), None),
        rpc_error("USERNAME_NOT_OCCUPIED"),
    ] {
        let server = Server::new();
        server.on(RESOLVE, found);
        let client = opened(&server, Kind::Account).await;
        assert_eq!(
            kind(client.find_bot("name").await),
            Some(FailureKind::NotFound)
        );
        assert_eq!(kind(client.bot(5)), Some(FailureKind::ChatUnknown));
    }
    let server = Server::new();
    let client = opened(&server, Kind::Account).await;
    assert_eq!(kind(client.find_bot("").await), Some(FailureKind::NotFound));
    assert_eq!(server.count(RESOLVE), 0);
}

/// What `users.getUsers` answers: user `id`, a bot or not.
fn users(id: i64, bot: bool) -> Option<Vec<u8>> {
    let mut found = user(id);
    found.bot = bot;
    found.bot_info_version = bot.then_some(1);
    Some(bytes(vec![tl::enums::User::User(found)]))
}

#[tokio::test]
async fn a_kept_bot_is_opened_again_without_its_username() {
    let (_, _, kept) = talking().await;
    let server = Server::new();
    server.on(USERS, users(5, true));
    let client = opened(&server, Kind::Account).await;
    let bot = client.open_bot(kept.id, kept.access_hash()).await.unwrap();
    assert_eq!((bot.id, bot.access_hash()), (5, 50));
    assert_eq!(format!("{bot:?}"), "TgBot");
    assert_eq!(client.bot(5), Ok(bot));
    assert_eq!(server.count(RESOLVE), 0);
    let sent = f::users::GetUsers::from_bytes(&server.sent(USERS)[4..]).unwrap();
    let wanted: tl::enums::InputUser = tl::types::InputUser {
        user_id: 5,
        access_hash: 50,
    }
    .into();
    assert_eq!(sent.id[0].to_bytes(), wanted.to_bytes());
}

#[tokio::test]
async fn only_a_bot_telegram_still_names_is_opened_again() {
    let empty = tl::enums::User::Empty(tl::types::UserEmpty { id: 5 });
    for (found, wanted) in [
        (users(5, false), FailureKind::NotFound),
        (users(6, true), FailureKind::ChatUnknown),
        (Some(bytes(vec![empty])), FailureKind::ChatUnknown),
        (
            Some(bytes(Vec::<tl::enums::User>::new())),
            FailureKind::ChatUnknown,
        ),
        (rpc_error("USER_ID_INVALID"), FailureKind::ChatUnknown),
        (rpc_error("PEER_ID_INVALID"), FailureKind::ChatUnknown),
        (rpc_error_of(420, "FLOOD_WAIT_7"), FailureKind::RateLimited),
    ] {
        let server = Server::new();
        server.on(USERS, found);
        let client = opened(&server, Kind::Account).await;
        assert_eq!(kind(client.open_bot(5, 50).await), Some(wanted));
        assert_eq!(kind(client.bot(5)), Some(FailureKind::ChatUnknown));
    }
}

#[tokio::test]
async fn a_support_bot_is_neither_found_nor_opened() {
    let mut support = user(5);
    support.bot = true;
    support.bot_info_version = Some(1);
    support.support = true;
    let found = tl::types::contacts::ResolvedPeer {
        peer: peer(5),
        chats: Vec::new(),
        users: vec![support.clone().into()],
    };
    let server = Server::new();
    server.on(
        RESOLVE,
        Some(bytes(tl::enums::contacts::ResolvedPeer::Peer(found))),
    );
    server.on(USERS, Some(bytes(vec![tl::enums::User::User(support)])));
    let client = opened(&server, Kind::Account).await;
    let refused = Some(FailureKind::NotFound);
    assert_eq!(kind(client.find_bot("some_bot").await), refused);
    assert_eq!(kind(client.open_bot(5, 50).await), refused);
    assert_eq!(kind(client.bot(5)), Some(FailureKind::ChatUnknown));
}

#[tokio::test]
async fn a_bot_session_talks_to_no_bot() {
    let (_, _, bot) = talking().await;
    let server = Server::new();
    let client = opened(&server, Kind::Bot).await;
    let refused = Some(FailureKind::Network);
    assert_eq!(kind(client.find_bot("some_bot").await), refused);
    assert_eq!(kind(client.open_bot(5, 50).await), refused);
    assert_eq!(kind(client.bot_messages(&bot, 0).await), refused);
    assert_eq!(kind(client.bot_message(&bot, 1).await), refused);
    assert_eq!(kind(client.ask_inline(&bot, "a", "").await), refused);
    assert_eq!(kind(client.send_text(&bot, "a").await), refused);
    assert_eq!(kind(client.press(&bot, 1, b"a").await), refused);
    assert!(server.calls().is_empty());
}

#[tokio::test]
async fn a_lost_answer_is_not_sent_again_and_is_not_a_refusal() {
    for method in [SEND, PRESS] {
        for cut in [true, false] {
            let (server, client, bot) = talking().await;
            if cut {
                server.hang_up(method);
            } else {
                server.on(method, rpc_error_of(500, "INTERNAL"));
            }
            let found = if method == SEND {
                kind(client.send_text(&bot, "a").await)
            } else {
                kind(client.press(&bot, 1, b"a").await)
            };
            assert_eq!(found, Some(FailureKind::Network), "{method} {cut}");
            assert_eq!(server.count(method), 1, "{method} {cut}");
        }
        // A link that dies: neither closed nor answering.
        let (server, client, bot) = talking().await;
        server.on(method, None);
        let found = if method == SEND {
            kind(client.send_text(&bot, "a").await)
        } else {
            kind(client.press(&bot, 1, b"a").await)
        };
        assert_eq!(found, Some(FailureKind::Timeout), "{method}");
        assert_eq!(server.count(method), 1, "{method}");
    }
}

/// Not one of the kinds that say nothing was done.
#[tokio::test]
async fn a_text_taken_but_not_named_may_have_been_sent() {
    let (server, client, bot) = talking().await;
    let nameless = tl::types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1000,
        seq: 0,
    };
    server.on(SEND, Some(bytes(tl::enums::Updates::from(nameless))));
    assert_eq!(
        kind(client.send_text(&bot, "a").await),
        Some(FailureKind::Protocol)
    );
    assert_eq!(server.count(SEND), 1);
}

#[tokio::test]
async fn a_refusal_of_telegram_says_so() {
    for (error, wanted) in [
        (rpc_error_of(403, "USER_IS_BLOCKED"), FailureKind::Refused),
        (rpc_error("YOU_BLOCKED_USER"), FailureKind::Refused),
        (rpc_error_of(420, "FLOOD_WAIT_7"), FailureKind::RateLimited),
        (rpc_error("PEER_ID_INVALID"), FailureKind::ChatUnknown),
    ] {
        let (server, client, bot) = talking().await;
        server.on(SEND, error.clone());
        server.on(PRESS, error);
        assert_eq!(kind(client.send_text(&bot, "a").await), Some(wanted));
        assert_eq!(kind(client.press(&bot, 1, b"a").await), Some(wanted));
    }
}

#[tokio::test]
async fn a_text_is_sent_to_the_bot_and_named() {
    let (server, client, bot) = talking().await;
    let short = tl::types::UpdateShortSentMessage {
        out: true,
        id: 41,
        pts: 1,
        pts_count: 1,
        date: 1000,
        media: None,
        entities: None,
        ttl_period: None,
    };
    server.on(SEND, Some(bytes(tl::enums::Updates::from(short))));
    assert_eq!(
        client.send_text(&bot, "hello").await,
        Ok(TgSent {
            message: 41,
            date: 1000
        })
    );
    let sent = f::messages::SendMessage::from_bytes(&server.sent(SEND)[4..]).unwrap();
    assert_eq!(sent.message, "hello");
    let wanted: tl::enums::InputPeer = tl::types::InputPeerUser {
        user_id: 5,
        access_hash: 50,
    }
    .into();
    assert_eq!(sent.peer.to_bytes(), wanted.to_bytes());
}

#[tokio::test]
async fn a_press_the_bot_does_not_answer_is_not_a_failure() {
    let (server, client, bot) = talking().await;
    server.on(PRESS, rpc_error("BOT_RESPONSE_TIMEOUT"));
    assert_eq!(client.press(&bot, 7, b"data").await, Ok(None));

    let (server, client, bot) = talking().await;
    server.hold(PRESS);
    assert_eq!(client.press(&bot, 7, b"data").await, Ok(None));
    assert_eq!(server.count(PRESS), 1);

    let (server, client, bot) = talking().await;
    server.on(PRESS, rpc_error_of(-503, "Timeout"));
    assert_eq!(client.press(&bot, 7, b"data").await, Ok(None));
    assert_eq!(server.count(PRESS), 1);

    let (server, client, bot) = talking().await;
    let shown = tl::types::messages::BotCallbackAnswer {
        alert: true,
        has_url: false,
        native_ui: false,
        message: Some("Wait".into()),
        url: None,
        cache_time: 0,
    };
    server.on(
        PRESS,
        Some(bytes(tl::enums::messages::BotCallbackAnswer::from(shown))),
    );
    assert_eq!(
        client.press(&bot, 7, b"data").await,
        Ok(Some("Wait".into()))
    );
    let sent = f::messages::GetBotCallbackAnswer::from_bytes(&server.sent(PRESS)[4..]).unwrap();
    assert_eq!((sent.msg_id, sent.data), (7, Some(b"data".to_vec())));
}

#[tokio::test]
async fn an_inline_query_the_bot_never_answers_is_not_a_network_failure() {
    let (server, client, bot) = talking().await;
    server.on(INLINE, rpc_error("BOT_RESPONSE_TIMEOUT"));
    assert_eq!(client.ask_inline(&bot, "a", "").await, Ok(None));

    let (server, client, bot) = talking().await;
    server.on(INLINE, rpc_error_of(-503, "Timeout"));
    assert_eq!(client.ask_inline(&bot, "a", "").await, Ok(None));

    let (server, client, bot) = talking().await;
    server.hang_up(INLINE);
    assert_eq!(
        kind(client.ask_inline(&bot, "a", "").await),
        Some(FailureKind::Network)
    );

    let (server, client, bot) = talking().await;
    let found = tl::types::BotInlineResult {
        id: "1".into(),
        r#type: "article".into(),
        title: Some("Title".into()),
        description: None,
        url: None,
        thumb: Some(
            tl::types::WebDocumentNoProxy {
                url: "https://example.com/a.jpg".into(),
                size: 1,
                mime_type: "image/jpeg".into(),
                attributes: Vec::new(),
            }
            .into(),
        ),
        content: None,
        send_message: tl::types::BotInlineMessageText {
            no_webpage: false,
            invert_media: false,
            message: "what it sends".into(),
            entities: None,
            reply_markup: None,
        }
        .into(),
    };
    let results = tl::types::messages::BotResults {
        gallery: false,
        query_id: 1,
        next_offset: Some("20".into()),
        switch_pm: None,
        switch_webview: None,
        results: vec![found.into()],
        cache_time: 0,
        users: Vec::new(),
    };
    server.on(
        INLINE,
        Some(bytes(tl::enums::messages::BotResults::from(results))),
    );
    let page = client.ask_inline(&bot, "a", "").await.unwrap().unwrap();
    assert_eq!(page.next.as_deref(), Some("20"));
    let found = &page.results[0];
    assert_eq!(found.title.as_deref(), Some("Title"));
    assert_eq!(found.text.as_deref(), Some("what it sends"));
    assert_eq!(found.photo.as_deref(), Some("https://example.com/a.jpg"));
}

#[tokio::test]
async fn buttons_keep_their_kind_and_only_callbacks_their_data() {
    use tl::enums::InlineButtonType as T;
    let (server, client, bot) = talking().await;
    let row = vec![
        inline(
            "c",
            T::Callback(tl::types::InlineButtonTypeCallback {
                requires_password: false,
                data: b"d".to_vec(),
            }),
        ),
        inline(
            "u",
            T::Url(tl::types::InlineButtonTypeUrl {
                url: "https://example.com".into(),
            }),
        ),
        inline("b", T::Buy),
        inline(
            "w",
            T::WebView(tl::types::InlineButtonTypeWebView {
                url: "https://example.com".into(),
            }),
        ),
        inline(
            "s",
            T::SwitchInline(tl::types::InlineButtonTypeSwitchInline {
                same_peer: true,
                query: String::new(),
                peer_types: None,
            }),
        ),
        inline("o", T::Game),
    ];
    let mut under = said(1, 5, "");
    under.reply_markup = Some(
        tl::types::ReplyInlineMarkup {
            force_reply: false,
            rows: vec![tl::types::KeyboardInlineButtonRow { buttons: row }.into()],
        }
        .into(),
    );
    let mut below = said(2, 5, "");
    let phone: tl::enums::KeyboardButton = tl::types::KeyboardButton {
        style: None,
        text: "p".into(),
        r#type: tl::enums::ButtonType::RequestPhone,
    }
    .into();
    below.reply_markup = Some(
        tl::types::ReplyKeyboardMarkup {
            resize: false,
            single_use: false,
            selective: false,
            persistent: false,
            force_reply: false,
            rows: vec![tl::types::KeyboardButtonRow {
                buttons: vec![phone],
            }
            .into()],
            placeholder: None,
        }
        .into(),
    );
    server.on(HISTORY, answer(vec![below.into(), under.into()]));
    let found = client.bot_messages(&bot, 1).await.unwrap().0;
    assert_eq!(found[0].buttons[0][0].kind, TgButtonKind::Phone);
    let row = &found[1].buttons[0];
    use TgButtonKind as K;
    assert_eq!(
        row.iter().map(|b| b.kind).collect::<Vec<_>>(),
        [
            K::Callback,
            K::Url,
            K::Buy,
            K::WebApp,
            K::SwitchInline,
            K::Other
        ]
    );
    assert_eq!(row[0].data.as_deref(), Some(&b"d"[..]));
    assert!(row[1..].iter().all(|b| b.data.is_none()));
}

#[tokio::test]
async fn the_chat_is_read_from_a_message_on_with_its_edits() {
    let (server, client, bot) = talking().await;
    let mut file = said(12, 5, "");
    file.media = Some(attached(document("audio/mpeg", Vec::new())));
    let mut mine = said(11, 5, "mine");
    mine.out = true;
    let first = said(10, 5, "searching");
    let mut edited = first.clone();
    edited.message = "done".into();
    edited.edit_date = Some(200);
    // The server is asked for ids above 9; anything else it adds is dropped.
    server.on(
        HISTORY,
        answer(vec![
            file.into(),
            mine.into(),
            first.into(),
            said(9, 5, "old").into(),
            said(13, 6, "another chat").into(),
        ]),
    );
    server.on(HISTORY, answer(vec![edited.into()]));
    let found = client.bot_messages(&bot, 10).await.unwrap().0;
    let ids: Vec<_> = found.iter().map(|m| (m.id, m.from_bot)).collect();
    assert_eq!(ids, [(12, true), (11, false), (10, true)]);
    let file = found[0].file.as_ref().unwrap();
    assert_eq!(file.message, 12);
    assert_eq!(
        file.chat,
        ChatId {
            kind: ChatKind::User,
            id: 5
        }
    );
    assert_eq!((found[2].date, found[2].edit_date), (100, None));
    let sent = f::messages::GetHistory::from_bytes(&server.sent(HISTORY)[4..]).unwrap();
    assert_eq!(sent.min_id, 9);
    let again = client.bot_messages(&bot, 10).await.unwrap().0;
    assert_eq!(
        (again[0].text.as_str(), again[0].edit_date),
        ("done", Some(200))
    );
}

/// 100 messages of the chat, down from `newest`.
fn full_page(newest: i32) -> Option<Vec<u8>> {
    let page = (0..100).map(|at| said(newest - at, 5, "").into());
    answer(page.collect())
}

fn asked(server: &Server) -> f::messages::GetHistory {
    f::messages::GetHistory::from_bytes(&server.sent(HISTORY)[4..]).unwrap()
}

#[tokio::test]
async fn further_pages_are_read_back_to_the_message_asked_for() {
    let (server, client, bot) = talking().await;
    server.on(HISTORY, full_page(300));
    server.on(HISTORY, answer(vec![said(200, 5, "").into()]));
    let (found, cut) = client.bot_messages(&bot, 10).await.unwrap();
    assert_eq!((found.len(), found[100].id, cut), (101, 200, false));
    assert_eq!(server.count(HISTORY), 2);
    assert_eq!((asked(&server).offset_id, asked(&server).min_id), (201, 9));

    // A page that ends on it needs no other.
    let (server, client, bot) = talking().await;
    server.on(HISTORY, full_page(300));
    assert!(!client.bot_messages(&bot, 201).await.unwrap().1);
    assert_eq!(server.count(HISTORY), 1);

    // From no message on, one page is read.
    let (server, client, bot) = talking().await;
    server.on(HISTORY, full_page(300));
    let (found, cut) = client.bot_messages(&bot, 0).await.unwrap();
    assert_eq!((found.len(), cut, server.count(HISTORY)), (100, false, 1));
}

#[tokio::test]
async fn a_read_the_page_cap_cuts_short_says_so() {
    let (server, client, bot) = talking().await;
    for newest in [1000, 900, 800, 700, 600] {
        server.on(HISTORY, full_page(newest));
    }
    let (found, cut) = client.bot_messages(&bot, 10).await.unwrap();
    assert_eq!((found.len(), cut), (500, true));
    assert_eq!(server.count(HISTORY), 5);
}

#[tokio::test]
async fn one_message_is_read_by_id_only_of_the_bot_s_chat() {
    let (server, client, bot) = talking().await;
    server.on(MESSAGES, answer(vec![said(3, 5, "hi").into()]));
    server.on(MESSAGES, answer(vec![said(3, 6, "someone else").into()]));
    server.on(
        MESSAGES,
        answer(vec![tl::enums::Message::Empty(tl::types::MessageEmpty {
            id: 3,
            peer_id: None,
        })]),
    );
    assert_eq!(
        client.bot_message(&bot, 3).await.unwrap().unwrap().text,
        "hi"
    );
    assert_eq!(client.bot_message(&bot, 3).await, Ok(None));
    assert_eq!(client.bot_message(&bot, 3).await, Ok(None));
}

#[tokio::test]
async fn finding_a_bot_opens_no_other_way_into_its_chat_or_anyone_s() {
    let (server, client, _) = talking().await;
    server.on(USERS, Some(bytes(vec![tl::enums::User::User(user(77))])));
    client.me().await.unwrap();
    for id in [5, 6] {
        let chat = ChatId {
            kind: ChatKind::User,
            id,
        };
        assert_eq!(
            kind(client.files_before(chat, 10).await),
            Some(FailureKind::ChatUnknown)
        );
    }
    assert_eq!(server.count(HISTORY), 0);
}
