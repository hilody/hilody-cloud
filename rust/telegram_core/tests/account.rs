#![allow(clippy::unwrap_used)]

mod common;

use std::any::Any;
use std::time::Duration;

use common::fake::{bytes, channel_peer, found, message, place, song, Fake};
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use telegram_core::account::{marks, page, walk, Cursor, Mark, Tally};
use telegram_core::bot::{answer, Source};
use telegram_core::chats::{Paced, PlaceKind};
use telegram_core::error::TgError;
use telegram_core::walk::Answer;

const PACE: Duration = Duration::from_millis(500);
const LIMITED: TgError = TgError::RateLimited { seconds: 30 };

fn new() -> [Tally; 2] {
    Default::default()
}

fn documents(request: &tl::enums::MessagesFilter) -> bool {
    matches!(
        request,
        tl::enums::MessagesFilter::InputMessagesFilterDocument
    )
}

/// A search over these ids, at most `size` a page, newest first.
fn server(
    music: &'static [i32],
    files: &'static [i32],
    size: usize,
) -> impl FnMut(&dyn Any) -> Result<Vec<u8>, TgError> {
    move |request| {
        let ask = request.downcast_ref::<f::messages::Search>().unwrap();
        let ids = if documents(&ask.filter) { files } else { music };
        let page = ids
            .iter()
            .filter(|&&id| ask.offset_id == 0 || id < ask.offset_id)
            .take(size.min(ask.limit as usize))
            .map(|&id| song(id))
            .collect();
        Ok(found(page, ids.len() as i32, false))
    }
}

#[tokio::test(start_paused = true)]
async fn short_pages_go_on_and_only_an_empty_one_ends() {
    let fake = Fake::new(server(&[9, 8, 7, 6, 5], &[], 2));
    let started = tokio::time::Instant::now();
    let walked = walk(&fake, &place(PlaceKind::Channel, 1), new(), PACE).await;
    assert_eq!(
        walked.songs.iter().map(|s| s.id).collect::<Vec<_>>(),
        [9, 8, 7, 6, 5]
    );
    assert_eq!(walked.tallies[0].pages, [2, 2, 1, 0]);
    assert_eq!(walked.tallies[0].raw, 5);
    assert_eq!(walked.tallies[1].pages, [0]);
    assert!(walked.complete());
    assert_eq!(started.elapsed(), PACE * 4);
}

async fn walked(count: i32, inexact: bool) -> bool {
    let fake = Fake::new(move |request: &dyn Any| {
        let ask = request.downcast_ref::<f::messages::Search>().unwrap();
        Ok(if ask.offset_id == 0 && !documents(&ask.filter) {
            found(vec![song(2)], count, inexact)
        } else {
            found(Vec::new(), 0, false)
        })
    });
    let walked = walk(&fake, &place(PlaceKind::Channel, 1), new(), Duration::ZERO).await;
    walked.complete()
}

#[tokio::test]
async fn a_total_that_differs_or_is_inexact_is_never_complete() {
    assert!(walked(1, false).await);
    assert!(!walked(2, false).await);
    assert!(!walked(1, true).await);
    // Nothing came, but the server says there is something.
    let fake = Fake::new(|_: &dyn Any| Ok(found(Vec::new(), 3, false)));
    assert!(
        !walk(&fake, &place(PlaceKind::Channel, 1), new(), Duration::ZERO)
            .await
            .complete()
    );
}

#[tokio::test(start_paused = true)]
async fn a_limit_ends_the_walk_at_once_and_keeps_what_was_read() {
    let mut calls = 0;
    let fake = Fake::new(move |_: &dyn Any| {
        calls += 1;
        match calls {
            1 => Ok(found(vec![song(5)], 2, false)),
            _ => Err(LIMITED),
        }
    });
    let chat = place(PlaceKind::Channel, 1);
    let started = tokio::time::Instant::now();
    let walked = walk(&fake, &chat, new(), PACE).await;
    assert_eq!(walked.error, Some(LIMITED));
    assert_eq!((walked.songs.len(), fake.asked.get()), (1, 2));
    assert!(!walked.complete());
    assert_eq!(started.elapsed(), PACE);

    let answer = page(&mut Paced::new(&fake, PACE), &chat, Cursor::default()).await;
    assert_eq!(answer.map(drop), Err(LIMITED));
    let answer = marks(&fake, std::slice::from_ref(&chat), PACE).await;
    assert_eq!(answer, Err(LIMITED));
    assert_eq!(fake.asked.get(), 4);
}

#[tokio::test]
async fn an_error_spoils_a_walk_whose_totals_already_match() {
    let mut calls = 0;
    let fake = Fake::new(move |_: &dyn Any| {
        calls += 1;
        match calls {
            1 | 3 => Ok(found(vec![song(5)], 1, false)),
            2 => Ok(found(Vec::new(), 1, false)),
            _ => Err(LIMITED),
        }
    });
    let walked = walk(&fake, &place(PlaceKind::Channel, 1), new(), Duration::ZERO).await;
    assert_eq!(walked.error, Some(LIMITED));
    assert!(!walked.complete());
}

async fn browse(music: &'static [i32], files: &'static [i32]) -> Vec<i32> {
    let fake = Fake::new(server(music, files, 3));
    let chat = place(PlaceKind::Channel, 1);
    let mut cursor = Some(Cursor::default());
    let mut ids = Vec::new();
    let mut api = Paced::new(&fake, Duration::ZERO);
    while let Some(at) = cursor {
        let mixed = page(&mut api, &chat, at).await.unwrap();
        ids.extend(mixed.songs.iter().map(|s| s.id));
        cursor = mixed.next;
        assert!(fake.asked.get() < 40);
    }
    ids
}

#[tokio::test]
async fn mixed_pages_keep_order_with_nothing_lost_or_twice() {
    // Interleaved, with one id in both, and the files run out first.
    let ids = browse(&[50, 40, 30, 20, 10, 9, 8, 7, 1], &[45, 44, 43, 42, 40, 15]).await;
    assert_eq!(ids, [50, 45, 44, 43, 42, 40, 30, 20, 15, 10, 9, 8, 7, 1]);
    // And the other way round: the music runs out first.
    assert_eq!(browse(&[90], &[80, 70, 60, 50]).await, [90, 80, 70, 60, 50]);
}

#[tokio::test]
async fn an_answer_that_ignores_the_offset_is_an_error() {
    let fake = Fake::new(|_: &dyn Any| Ok(found(vec![song(5)], 1, false)));
    let walked = walk(&fake, &place(PlaceKind::Channel, 1), new(), Duration::ZERO).await;
    assert_eq!(walked.error, Some(TgError::Protocol));
}

fn peer_dialogs(peers: &[(i64, i32)]) -> Vec<u8> {
    let dialogs = peers
        .iter()
        .map(|&(id, pts)| {
            tl::types::Dialog {
                pinned: false,
                unread_mark: false,
                view_forum_as_messages: false,
                peer: channel_peer(id),
                top_message: 0,
                read_inbox_max_id: 0,
                read_outbox_max_id: 0,
                unread_count: 0,
                unread_mentions_count: 0,
                unread_reactions_count: 0,
                unread_poll_votes_count: 0,
                notify_settings: <tl::types::PeerNotifySettings as tl::Deserializable>::from_bytes(
                    &[0; 4],
                )
                .unwrap()
                .into(),
                pts: Some(pts),
                draft: None,
                folder_id: None,
                ttl_period: None,
            }
            .into()
        })
        .collect();
    let state = tl::types::updates::State {
        pts: 0,
        qts: 0,
        date: 0,
        seq: 0,
        unread_count: 0,
    };
    bytes(tl::enums::messages::PeerDialogs::Dialogs(
        tl::types::messages::PeerDialogs {
            dialogs,
            messages: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
            state: state.into(),
        },
    ))
}

#[tokio::test]
async fn one_spoiled_channel_does_not_spoil_the_batch() {
    let mut batches = Vec::new();
    let fake = Fake::new(|request: &dyn Any| {
        if let Some(ask) = request.downcast_ref::<f::messages::GetPeerDialogs>() {
            let ids: Vec<i64> = ask
                .peers
                .iter()
                .map(|peer| match peer {
                    tl::enums::InputDialogPeer::Peer(p) => match &p.peer {
                        tl::enums::InputPeer::Channel(c) => c.channel_id,
                        _ => panic!("only channels have a pts"),
                    },
                    _ => panic!("a folder"),
                })
                .collect();
            batches.push(ids.clone());
            if ids.contains(&2) {
                return Err(TgError::NotFound);
            }
            let pts: Vec<(i64, i32)> = ids.iter().map(|&id| (id, 100 + id as i32)).collect();
            return Ok(peer_dialogs(&pts));
        }
        let ask = request.downcast_ref::<f::messages::Search>().unwrap();
        assert_eq!(ask.limit, 1);
        Ok(if documents(&ask.filter) {
            found(vec![song(12)], 4, false)
        } else {
            found(vec![song(11)], 3, false)
        })
    });
    let places = [
        place(PlaceKind::Saved, 9),
        place(PlaceKind::Channel, 1),
        place(PlaceKind::Channel, 2),
        place(PlaceKind::Supergroup, 3),
        place(PlaceKind::Group, 4),
    ];
    let answer = marks(&fake, &places, Duration::ZERO).await.unwrap();
    drop(fake);
    let totals = Ok(Mark::Totals {
        top: 12,
        music: 3,
        files: 4,
    });
    assert_eq!(
        answer,
        [
            totals.clone(),
            Ok(Mark::Pts(101)),
            Err(TgError::NotFound),
            Ok(Mark::Pts(103)),
            totals,
        ]
    );
    assert_eq!(
        batches,
        [vec![1, 2, 3], vec![1], vec![2, 3], vec![2], vec![3]]
    );
}

#[test]
fn a_reread_of_a_basic_group_or_saved_messages_takes_only_that_chat() {
    let group: tl::enums::Peer = tl::types::PeerChat { chat_id: 4 }.into();
    let reread = tl::enums::Message::from(message(7, group, 0));
    let read = |source: Source| answer(&reread, source.only().as_ref()).1;
    assert_eq!(read(Source::Group(4)), Answer::Other);
    assert_eq!(read(Source::Group(5)), Answer::Foreign);
    assert_eq!(read(Source::Owner(4)), Answer::Foreign);
    assert_eq!(place(PlaceKind::Group, 4).source(), Source::Group(4));
    assert_eq!(place(PlaceKind::Saved, 9).source(), Source::Owner(9));
}

#[tokio::test]
async fn an_empty_message_or_an_empty_chat_is_never_complete() {
    let fake = Fake::new(|request: &dyn Any| {
        let ask = request.downcast_ref::<f::messages::Search>().unwrap();
        let gone = tl::types::MessageEmpty {
            id: 1,
            peer_id: None,
        };
        Ok(if ask.offset_id == 0 && !documents(&ask.filter) {
            found(vec![song(2), gone.into()], 2, false)
        } else {
            found(Vec::new(), 0, false)
        })
    });
    let chat = place(PlaceKind::Channel, 1);
    assert!(!walk(&fake, &chat, new(), Duration::ZERO).await.complete());

    let fake = Fake::new(server(&[], &[], 2));
    assert!(!walk(&fake, &chat, new(), Duration::ZERO).await.complete());
}

#[tokio::test(start_paused = true)]
async fn a_walk_cut_by_a_limit_goes_on_where_it_stopped() {
    let chat = place(PlaceKind::Channel, 1);
    let mut answer = server(&[9, 8, 7, 6], &[5, 4], 2);
    let mut calls = 0;
    let fake = Fake::new(move |request: &dyn Any| {
        calls += 1;
        match calls {
            2 => Err(LIMITED),
            _ => answer(request),
        }
    });
    let first = walk(&fake, &chat, new(), PACE).await;
    assert!(!first.complete());
    // As it is kept between two runs.
    let kept = serde_json::to_vec(&first.tallies).unwrap();
    let from = serde_json::from_slice(&kept).unwrap();
    let second = walk(&fake, &chat, from, PACE).await;
    assert!(second.complete());
    let ids: Vec<i32> = [first.songs, second.songs]
        .concat()
        .iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, [9, 8, 7, 6, 5, 4]);
    // One page before the limit, one refused, four after it.
    assert_eq!(fake.asked.get(), 6);
}

#[tokio::test(start_paused = true)]
async fn the_pace_doubles_after_thirty_requests() {
    let ids: &[i32] = &[
        40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18,
        17, 16, 15, 14, 13, 12, 11, 10, 9, 8,
    ];
    let fake = Fake::new(server(ids, &[], 1));
    let started = tokio::time::Instant::now();
    walk(&fake, &place(PlaceKind::Channel, 1), new(), PACE).await;
    // 33 pages, the empty one and the empty documents: 35 requests.
    assert_eq!(fake.asked.get(), 35);
    assert_eq!(started.elapsed(), PACE * 29 + PACE * 2 * 5);
}

#[tokio::test(start_paused = true)]
async fn two_pages_in_a_row_are_paced() {
    let fake = Fake::new(server(&[9, 8], &[], 1));
    let chat = place(PlaceKind::Channel, 1);
    let mut api = Paced::new(&fake, PACE);
    let started = tokio::time::Instant::now();
    let first = page(&mut api, &chat, Cursor::default()).await.unwrap();
    page(&mut api, &chat, first.next.unwrap()).await.unwrap();
    assert_eq!(started.elapsed(), PACE * (fake.asked.get() - 1));
}

/// Channels 1 to 100.
fn hundred() -> Vec<telegram_core::chats::Place> {
    (1..=100).map(|id| place(PlaceKind::Channel, id)).collect()
}

#[tokio::test]
async fn one_bad_channel_in_a_hundred_costs_few_requests() {
    let fake = Fake::new(|request: &dyn Any| {
        let ask = request
            .downcast_ref::<f::messages::GetPeerDialogs>()
            .unwrap();
        let ids: Vec<(i64, i32)> = ask
            .peers
            .iter()
            .map(|peer| match peer {
                tl::enums::InputDialogPeer::Peer(p) => match &p.peer {
                    tl::enums::InputPeer::Channel(c) => (c.channel_id, 1),
                    _ => panic!("only channels have a pts"),
                },
                _ => panic!("a folder"),
            })
            .collect();
        if ids.iter().any(|&(id, _)| id == 63) {
            return Err(TgError::PeerInvalid);
        }
        Ok(peer_dialogs(&ids))
    });
    let answer = marks(&fake, &hundred(), Duration::ZERO).await.unwrap();
    assert_eq!(answer.iter().filter(|mark| mark.is_ok()).count(), 99);
    assert_eq!(answer[62], Err(TgError::PeerInvalid));
    assert!(fake.asked.get() < 20, "{}", fake.asked.get());
}

#[tokio::test]
async fn an_error_of_no_known_chat_stops_after_one_request() {
    let unknown = TgError::Rpc {
        code: 400,
        name: "LIMIT_INVALID".into(),
    };
    for error in [TgError::Frozen, unknown] {
        let fake = Fake::new(|_: &dyn Any| Err(error.clone()));
        let answer = marks(&fake, &hundred(), Duration::ZERO).await;
        assert_eq!(answer, Err(error.clone()));
        assert_eq!(fake.asked.get(), 1);
    }
}
