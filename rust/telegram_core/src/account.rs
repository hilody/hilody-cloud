//! The songs of one chat of an account, and marks that tell when it changed.
//!
//! Songs come from two search filters, music and documents. A short page does
//! not mean the end: only an empty one does.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use serde::{Deserialize, Serialize};

use crate::bot;
use crate::chats::{key, Api, Paced, Place, PlaceKind};
use crate::error::TgError;
use crate::walk::Song;

const LIMIT: i32 = 100;
/// Chats in one request for marks.
const PEERS: usize = 100;
const FILTERS: [tl::enums::MessagesFilter; 2] = [
    tl::enums::MessagesFilter::InputMessagesFilterMusic,
    tl::enums::MessagesFilter::InputMessagesFilterDocument,
];

/// What one filter answered so far: kept, a walk goes on from it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    /// Where the next page starts, 0 for the newest.
    pub offset: i32,
    /// There is nothing older.
    pub done: bool,
    /// Messages received, songs or not.
    pub raw: u32,
    /// The total the first answer gave.
    pub count: Option<i32>,
    pub inexact: bool,
    /// A `messageEmpty` came: it takes the place of a message in `raw`.
    pub empty: bool,
    /// The length of each page.
    pub pages: Vec<u32>,
}

struct Found {
    messages: Vec<tl::enums::Message>,
    count: i32,
    inexact: bool,
}

async fn search<A: Api>(
    api: &mut Paced<'_, A>,
    place: &Place,
    filter: usize,
    offset_id: i32,
    limit: i32,
) -> Result<Found, TgError> {
    let request = f::messages::Search {
        peer: place.peer(),
        q: String::new(),
        from_id: None,
        saved_peer_id: None,
        saved_reaction: None,
        top_msg_id: None,
        filter: FILTERS[filter].clone(),
        min_date: 0,
        max_date: 0,
        offset_id,
        add_offset: 0,
        limit,
        max_id: 0,
        min_id: 0,
        hash: 0,
    };
    use tl::enums::messages::Messages;
    let (messages, count, inexact) = match api.call(&request).await? {
        // The whole result: no total is given because it is all here.
        Messages::Messages(m) => {
            let count = m.messages.len() as i32;
            (m.messages, count, false)
        }
        Messages::Slice(m) => (m.messages, m.count, m.inexact),
        Messages::ChannelMessages(m) => (m.messages, m.count, m.inexact),
        Messages::NotModified(_) => return Err(TgError::Protocol),
    };
    // An answer that does not move down would be asked for again and again.
    if offset_id > 0 && messages.iter().any(|m| id_of(m) >= offset_id) {
        return Err(TgError::Protocol);
    }
    Ok(Found {
        messages,
        count,
        inexact,
    })
}

fn id_of(message: &tl::enums::Message) -> i32 {
    match message {
        tl::enums::Message::Empty(m) => m.id,
        tl::enums::Message::Message(m) => m.id,
        tl::enums::Message::Service(m) => m.id,
    }
}

fn keep(songs: &mut BTreeMap<i32, Song>, messages: &[tl::enums::Message]) {
    for message in messages {
        if let Some((song, _)) = bot::song(message) {
            songs.insert(song.id, song);
        }
    }
}

impl Tally {
    fn add(&mut self, found: &Found) {
        let length = found.messages.len() as u32;
        self.raw += length;
        self.count.get_or_insert(found.count);
        self.inexact |= found.inexact;
        let empty = |m| matches!(m, &tl::enums::Message::Empty(_));
        self.empty |= found.messages.iter().any(empty);
        self.pages.push(length);
    }
}

/// Where the next mixed page starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    offset: i32,
    done: [bool; 2],
}

#[derive(Debug)]
pub struct Mixed {
    /// Newest first.
    pub songs: Vec<Song>,
    /// Of this page only, music then documents.
    pub tallies: [Tally; 2],
    /// `None`: there is nothing older.
    pub next: Option<Cursor>,
}

/// One page for browsing: both filters from the same id, cut where the less
/// deep of them ends, so that nothing newer can turn up later.
/// `api` is the caller's, so that one page is paced after the other.
pub async fn page<A: Api>(
    api: &mut Paced<'_, A>,
    place: &Place,
    mut cursor: Cursor,
) -> Result<Mixed, TgError> {
    let mut songs = BTreeMap::new();
    let mut tallies = <[Tally; 2]>::default();
    let mut mark = None;
    for (filter, tally) in tallies.iter_mut().enumerate() {
        if cursor.done[filter] {
            continue;
        }
        let found = search(api, place, filter, cursor.offset, LIMIT).await?;
        tally.add(&found);
        match found.messages.iter().map(id_of).min() {
            None => cursor.done[filter] = true,
            low => mark = mark.max(low),
        }
        keep(&mut songs, &found.messages);
    }
    let next = mark.map(|offset| Cursor { offset, ..cursor });
    let songs = songs
        .split_off(&mark.unwrap_or(0))
        .into_values()
        .rev()
        .collect();
    Ok(Mixed {
        songs,
        tallies,
        next,
    })
}

#[derive(Debug, Default)]
pub struct Walked {
    /// Newest first; what was read, even if an error cut the walk.
    pub songs: Vec<Song>,
    /// Music, then documents.
    pub tallies: [Tally; 2],
    pub error: Option<TgError>,
}

impl Walked {
    /// Every message the server counts is here, so a song that is not was
    /// deleted. Never true of a chat with nothing under either filter: the
    /// server may answer so for a while, and that would delete every song.
    pub fn complete(&self) -> bool {
        self.error.is_none()
            && self.tallies.iter().any(|t| t.raw > 0)
            && self
                .tallies
                .iter()
                .all(|t| !t.inexact && !t.empty && t.count.map(i64::from) == Some(i64::from(t.raw)))
    }
}

/// Reads both filters to their end, for a scan. `from` is empty for a new walk,
/// or the tallies of one an error cut: the totals are then those of all its
/// runs, and `songs` those of this one.
pub async fn walk<A: Api>(api: &A, place: &Place, from: [Tally; 2], pace: Duration) -> Walked {
    let mut api = Paced::new(api, pace);
    let mut songs = BTreeMap::new();
    let mut walked = Walked {
        tallies: from,
        ..Walked::default()
    };
    'filters: for (filter, tally) in walked.tallies.iter_mut().enumerate() {
        while !tally.done {
            let found = match search(&mut api, place, filter, tally.offset, LIMIT).await {
                Ok(found) => found,
                Err(error) => {
                    walked.error = Some(error);
                    break 'filters;
                }
            };
            tally.add(&found);
            keep(&mut songs, &found.messages);
            match found.messages.iter().map(id_of).min() {
                Some(low) => tally.offset = low,
                None => tally.done = true,
            }
            // Ids start at 1, and an offset of 0 would start over.
            tally.done |= tally.offset == 1;
        }
    }
    walked.songs = songs.into_values().rev().collect();
    walked
}

/// Changes when the chat does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Grows on every new, edited and deleted message of a channel.
    Pts(i32),
    /// Where there is no `pts`: the newest song or file, and both totals.
    Totals { top: i32, music: i32, files: i32 },
}

/// Names that speak of one chat. Anything not here may be the account's, and
/// asking on would only repeat it.
const ONE_CHAT: [&str; 5] = [
    "CHANNEL_PUBLIC_GROUP_NA",
    "CHAT_ADMIN_REQUIRED",
    "CHAT_FORBIDDEN",
    "CHAT_ID_INVALID",
    "PEER_ID_INVALID",
];

/// The fault of one chat, not of the connection or the account.
fn of_one_chat(error: &TgError) -> bool {
    match error {
        TgError::NotFound | TgError::PeerInvalid => true,
        TgError::Rpc { name, .. } => ONE_CHAT.contains(&name.as_str()),
        _ => false,
    }
}

/// The `pts` of every chat of `peers` the server has a dialog for.
async fn ask_pts<A: Api>(
    api: &mut Paced<'_, A>,
    peers: &[&Place],
) -> Result<HashMap<i64, i32>, TgError> {
    let request = f::messages::GetPeerDialogs {
        peers: peers
            .iter()
            .map(|place| tl::types::InputDialogPeer { peer: place.peer() }.into())
            .collect(),
    };
    let tl::enums::messages::PeerDialogs::Dialogs(found) = api.call(&request).await?;
    Ok(found
        .dialogs
        .into_iter()
        .filter_map(|dialog| match dialog {
            tl::enums::Dialog::Dialog(d) if key(&d.peer).0 == 2 => Some((key(&d.peer).1, d.pts?)),
            _ => None,
        })
        .collect())
}

async fn totals<A: Api>(api: &mut Paced<'_, A>, place: &Place) -> Result<Mark, TgError> {
    let music = search(api, place, 0, 0, 1).await?;
    let files = search(api, place, 1, 0, 1).await?;
    let top = music
        .messages
        .iter()
        .chain(&files.messages)
        .map(id_of)
        .max();
    Ok(Mark::Totals {
        top: top.unwrap_or(0),
        music: music.count,
        files: files.count,
    })
}

/// One answer per chat, in order. Channels and supergroups share requests; an
/// error that is not one chat's ends it all.
pub async fn marks<A: Api>(
    api: &A,
    places: &[Place],
    pace: Duration,
) -> Result<Vec<Result<Mark, TgError>>, TgError> {
    let mut api = Paced::new(api, pace);
    let channels: Vec<&Place> = places
        .iter()
        .filter(|p| matches!(p.kind, PlaceKind::Channel | PlaceKind::Supergroup))
        .collect();
    let mut pts = HashMap::new();
    let mut spoiled = HashMap::new();
    // The next batch is last. A spoiled one is halved until the chat is alone.
    let mut batches: Vec<&[&Place]> = channels.chunks(PEERS).rev().collect();
    while let Some(batch) = batches.pop() {
        match ask_pts(&mut api, batch).await {
            Ok(found) => pts.extend(found),
            Err(error) if of_one_chat(&error) => {
                if let [place] = batch {
                    spoiled.insert(place.id, error);
                } else {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    batches.extend([second, first]);
                }
            }
            Err(error) => return Err(error),
        }
    }
    let mut marks = Vec::new();
    for place in places {
        let channel = matches!(place.kind, PlaceKind::Channel | PlaceKind::Supergroup);
        let mark = if let Some(error) = spoiled.get(&place.id).filter(|_| channel) {
            Err(error.clone())
        } else if let Some(&pts) = pts.get(&place.id).filter(|_| channel) {
            Ok(Mark::Pts(pts))
        } else {
            match totals(&mut api, place).await {
                Err(error) if !of_one_chat(&error) => return Err(error),
                mark => mark,
            }
        };
        marks.push(mark);
    }
    Ok(marks)
}
