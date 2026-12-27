#![allow(clippy::unwrap_used)]

mod common;

use std::any::Any;
use std::time::Duration;

use common::fake::{bytes, channel, channel_peer, group, message, user, Fake};
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use telegram_core::chats::{list, PlaceKind, Skipped};
use telegram_core::error::TgError;

const ME: i64 = 1;

fn dialog(peer: tl::enums::Peer, top_message: i32, pinned: bool) -> tl::enums::Dialog {
    tl::types::Dialog {
        pinned,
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
        notify_settings: <tl::types::PeerNotifySettings as tl::Deserializable>::from_bytes(&[0; 4])
            .unwrap()
            .into(),
        pts: None,
        draft: None,
        folder_id: None,
        ttl_period: None,
    }
    .into()
}

fn slice(dialogs: Vec<tl::enums::Dialog>, messages: Vec<tl::types::Message>) -> Vec<u8> {
    let mut old = group(30);
    old.migrated_to = Some(
        tl::types::InputChannel {
            channel_id: 13,
            access_hash: 130,
        }
        .into(),
    );
    let mut left = channel(15, true);
    left.left = true;
    let mut bot = user(2);
    bot.bot = true;
    // Shares its flag bit with `bot`.
    bot.bot_info_version = Some(1);
    bytes(tl::enums::messages::Dialogs::Slice(
        tl::types::messages::DialogsSlice {
            count: 99,
            dialogs,
            messages: messages.into_iter().map(Into::into).collect(),
            chats: vec![
                channel(10, true).into(),
                channel(11, true).into(),
                channel(12, false).into(),
                channel(13, false).into(),
                channel(14, true).into(),
                left.into(),
                old.into(),
            ],
            users: vec![user(ME).into(), bot.into(), user(3).into()],
        },
    ))
}

fn person(user_id: i64) -> tl::enums::Peer {
    tl::types::PeerUser { user_id }.into()
}

fn me() -> Vec<u8> {
    bytes(vec![tl::enums::User::User(user(ME))])
}

#[tokio::test]
async fn pinned_archived_and_missing_messages_lose_and_repeat_nothing() {
    let mut seen = Vec::new();
    let fake = Fake::new(|request: &dyn Any| {
        let Some(ask) = request.downcast_ref::<f::messages::GetDialogs>() else {
            return Ok(me());
        };
        seen.push(ask.clone());
        let folder = ask.folder_id.unwrap_or(-1);
        Ok(match (folder, ask.offset_id) {
            (0, 0) => slice(
                vec![
                    // Pinned, and older than everything below it.
                    dialog(channel_peer(10), 5, true),
                    dialog(person(2), 8, false),
                    dialog(channel_peer(11), 7, false),
                    // Its last message is not in the page.
                    dialog(channel_peer(12), 6, false),
                    // Pinned last: still no offset.
                    dialog(channel_peer(15), 4, true),
                ],
                vec![
                    message(5, channel_peer(10), 50),
                    message(8, person(2), 800),
                    message(7, channel_peer(11), 700),
                    // Same id as channel 12's top, in another chat.
                    message(6, channel_peer(10), 1),
                    message(4, channel_peer(15), 40),
                ],
            ),
            (0, 7) => slice(
                vec![
                    dialog(channel_peer(11), 7, false),
                    dialog(tl::types::PeerChat { chat_id: 30 }.into(), 3, false),
                    dialog(person(ME), 2, false),
                ],
                vec![message(2, person(ME), 200)],
            ),
            (1, 0) => slice(
                vec![dialog(channel_peer(14), 1, false)],
                vec![message(1, channel_peer(14), 10)],
            ),
            _ => slice(Vec::new(), Vec::new()),
        })
    });
    let places = list(&fake, Duration::ZERO).await.unwrap().places;
    drop(fake);

    let found: Vec<(PlaceKind, i64)> = places.iter().map(|p| (p.kind, p.id)).collect();
    assert_eq!(
        found,
        [
            (PlaceKind::Saved, ME),
            (PlaceKind::Channel, 10),
            (PlaceKind::Channel, 11),
            (PlaceKind::Supergroup, 12),
            (PlaceKind::Group, 30),
            (PlaceKind::Channel, 14),
        ]
    );
    assert_eq!(places[0].top_message, 2);
    assert!(places[4].migrated && !places[1].migrated);
    assert_eq!(places[1].access_hash, 100);

    let second = &seen[1];
    assert!(second.exclude_pinned);
    assert_eq!((second.offset_date, second.offset_id), (700, 7));
    assert!(matches!(
        &second.offset_peer,
        tl::enums::InputPeer::Channel(p) if p.channel_id == 11 && p.access_hash == 110
    ));
    assert_eq!((seen[2].offset_date, seen[2].offset_id), (200, 2));

    let debug = format!("{places:?}");
    assert!(
        !debug.contains("Secret") && !debug.contains("100"),
        "{debug}"
    );
}

#[tokio::test]
async fn a_list_that_does_not_move_is_an_error_not_a_short_list() {
    let fake = Fake::new(|request: &dyn Any| {
        if request.downcast_ref::<f::messages::GetDialogs>().is_none() {
            return Ok(me());
        }
        Ok(slice(
            vec![dialog(channel_peer(11), 7, false)],
            vec![message(7, channel_peer(11), 700)],
        ))
    });
    assert_eq!(list(&fake, Duration::ZERO).await, Err(TgError::Protocol));
    // Who I am, the first page, and the one that came back the same.
    assert_eq!(fake.asked.get(), 3);
}

/// Answers one page per request, in turn, and empty ones after them.
fn pages(pages: Vec<Vec<u8>>) -> impl FnMut(&dyn Any) -> Result<Vec<u8>, TgError> {
    let mut pages = pages.into_iter();
    move |request| {
        Ok(match request.downcast_ref::<f::messages::GetDialogs>() {
            None => me(),
            Some(_) => pages
                .next()
                .unwrap_or_else(|| slice(Vec::new(), Vec::new())),
        })
    }
}

/// One channel with its last message.
fn dated(id: i64, date: i32) -> Vec<u8> {
    slice(
        vec![dialog(channel_peer(id), 7, false)],
        vec![message(7, channel_peer(id), date)],
    )
}

#[tokio::test]
async fn a_chat_without_a_message_at_the_end_ends_the_list() {
    let first = slice(
        vec![
            dialog(channel_peer(11), 7, false),
            dialog(channel_peer(12), 0, false),
        ],
        vec![message(7, channel_peer(11), 700)],
    );
    let undated = || slice(vec![dialog(channel_peer(14), 0, false)], Vec::new());
    let fake = Fake::new(pages(vec![first, undated(), undated()]));
    let places = list(&fake, Duration::ZERO).await.unwrap().places;
    assert!(places.iter().any(|p| p.id == 14));
}

#[tokio::test]
async fn offsets_that_come_back_do_not_hang_the_list() {
    // Two pages in turn, of one date and of two.
    for other in [700, 600] {
        let turns = (0..20)
            .map(|n| match n % 2 {
                0 => dated(11, 700),
                _ => dated(12, other),
            })
            .collect();
        let fake = Fake::new(pages(turns));
        assert_eq!(list(&fake, Duration::ZERO).await, Err(TgError::Protocol));
        assert_eq!(fake.asked.get(), 4);
    }
}

/// A page with these chats, all in it.
fn whole(chats: Vec<tl::enums::Chat>, peers: &[tl::enums::Peer]) -> Vec<u8> {
    bytes(tl::enums::messages::Dialogs::Dialogs(
        tl::types::messages::Dialogs {
            dialogs: peers.iter().map(|p| dialog(p.clone(), 1, false)).collect(),
            messages: Vec::new(),
            chats,
            users: Vec::new(),
        },
    ))
}

#[tokio::test]
async fn chats_left_out_are_counted_by_reason() {
    let mut left = channel(21, true);
    left.left = true;
    let mut no_hash = channel(22, true);
    no_hash.access_hash = None;
    let mut min = channel(23, true);
    min.min = true;
    let forbidden = tl::types::ChatForbidden {
        id: 24,
        title: String::new(),
    };
    let page = whole(
        vec![left.into(), no_hash.into(), min.into(), forbidden.into()],
        &[
            channel_peer(21),
            channel_peer(22),
            channel_peer(23),
            tl::types::PeerChat { chat_id: 24 }.into(),
        ],
    );
    let fake = Fake::new(pages(vec![page]));
    let listing = list(&fake, Duration::ZERO).await.unwrap();
    assert_eq!(listing.places.len(), 1);
    assert_eq!(
        listing.skipped,
        Skipped {
            left: 1,
            forbidden: 1,
            no_access_hash: 1,
            min: 1,
        }
    );
    // The archive is the empty slice that follows, with its total.
    assert_eq!(listing.counts, [4, 99]);
}

#[tokio::test]
async fn a_chat_that_jumps_up_between_two_pages_is_picked_up() {
    let mut firsts = 0;
    let fake = Fake::new(move |request: &dyn Any| {
        let Some(ask) = request.downcast_ref::<f::messages::GetDialogs>() else {
            return Ok(me());
        };
        Ok(match (ask.folder_id, ask.offset_id) {
            (Some(0), 0) => {
                firsts += 1;
                // Asked again, channel 14 is on top.
                dated(if firsts == 1 { 11 } else { 14 }, 700)
            }
            _ => slice(Vec::new(), Vec::new()),
        })
    });
    let places = list(&fake, Duration::ZERO).await.unwrap().places;
    assert_eq!(
        places.iter().map(|p| p.id).collect::<Vec<_>>(),
        [ME, 11, 14]
    );
}

#[tokio::test]
async fn the_direct_messages_of_a_channel_are_not_listed() {
    let mut direct = channel(25, false);
    direct.monoforum = true;
    let fake = Fake::new(pages(vec![whole(vec![direct.into()], &[channel_peer(25)])]));
    let listing = list(&fake, Duration::ZERO).await.unwrap();
    assert_eq!(listing.places.len(), 1);
}

#[tokio::test]
async fn a_min_channel_is_no_offset() {
    let mut min = channel(11, true);
    min.min = true;
    let page = bytes(tl::enums::messages::Dialogs::Slice(
        tl::types::messages::DialogsSlice {
            count: 2,
            dialogs: vec![
                dialog(channel_peer(10), 7, false),
                dialog(channel_peer(11), 6, false),
            ],
            messages: vec![
                message(7, channel_peer(10), 700).into(),
                message(6, channel_peer(11), 600).into(),
            ],
            chats: vec![channel(10, true).into(), min.into()],
            users: Vec::new(),
        },
    ));
    let mut offsets = Vec::new();
    let mut answers = pages(vec![page]);
    let fake = Fake::new(|request: &dyn Any| {
        if let Some(ask) = request.downcast_ref::<f::messages::GetDialogs>() {
            offsets.push(ask.offset_id);
        }
        answers(request)
    });
    list(&fake, Duration::ZERO).await.unwrap();
    drop(fake);
    assert_eq!(offsets[1], 7);
}
