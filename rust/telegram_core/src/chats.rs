//! The chats [`list`] gives to read music from: Saved Messages, channels and
//! groups. Never a private chat or a bot.

use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use grammers_tl_types::{Identifiable, RemoteCall};
use serde::{Deserialize, Serialize};

use crate::bot::{Channel, Source};
use crate::connection::Connection;
use crate::error::TgError;

/// What the account's reads need from a connection.
#[allow(async_fn_in_trait)]
pub trait Api {
    async fn call<R>(&self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable + 'static;
}

impl Api for Connection {
    async fn call<R>(&self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable + 'static,
    {
        self.invoke(None, request).await
    }
}

/// Requests in a row before the gap between two doubles.
const BURST: u32 = 30;

/// One request at a time, `pace` apart, twice that after `BURST` of them. An
/// error, a rate limit too, is returned at once.
pub struct Paced<'a, A> {
    api: &'a A,
    pace: Duration,
    asked: u32,
}

impl<'a, A: Api> Paced<'a, A> {
    pub fn new(api: &'a A, pace: Duration) -> Self {
        Self {
            api,
            pace,
            asked: 0,
        }
    }

    pub async fn call<R>(&mut self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable + 'static,
    {
        if self.asked > 0 {
            let slow = if self.asked < BURST { 1 } else { 2 };
            tokio::time::sleep(self.pace * slow).await;
        }
        self.asked += 1;
        self.api.call(request).await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaceKind {
    Saved,
    Channel,
    Supergroup,
    /// A basic group.
    Group,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub kind: PlaceKind,
    /// Of the account itself for Saved Messages.
    pub id: i64,
    /// Zero where there is none.
    pub access_hash: i64,
    /// Empty for Saved Messages. Kept in memory only.
    #[serde(skip)]
    pub title: String,
    /// A basic group that became a supergroup.
    pub migrated: bool,
    /// The newest message when the list was read, 0 if unknown.
    pub top_message: i32,
}

/// Which chat, its name and the hash that opens it stay out of logs.
impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place")
            .field("kind", &self.kind)
            .field("migrated", &self.migrated)
            .finish_non_exhaustive()
    }
}

impl Place {
    pub fn peer(&self) -> tl::enums::InputPeer {
        match self.kind {
            PlaceKind::Saved => tl::enums::InputPeer::PeerSelf,
            PlaceKind::Group => tl::types::InputPeerChat { chat_id: self.id }.into(),
            PlaceKind::Channel | PlaceKind::Supergroup => tl::types::InputPeerChannel {
                channel_id: self.id,
                access_hash: self.access_hash,
            }
            .into(),
        }
    }

    /// Where `bot::messages` and `bot::BotFile` read this chat.
    pub fn source(&self) -> Source {
        match self.kind {
            PlaceKind::Saved => Source::Owner(self.id),
            PlaceKind::Group => Source::Group(self.id),
            PlaceKind::Channel | PlaceKind::Supergroup => Source::Channel(Channel {
                id: self.id,
                access_hash: self.access_hash,
            }),
        }
    }
}

/// A peer as a map key.
pub(crate) fn key(peer: &tl::enums::Peer) -> (u8, i64) {
    match peer {
        tl::enums::Peer::User(p) => (0, p.user_id),
        tl::enums::Peer::Chat(p) => (1, p.chat_id),
        tl::enums::Peer::Channel(p) => (2, p.channel_id),
    }
}

/// Chats of the dialog list that are not in `places`, by reason.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub left: u32,
    pub forbidden: u32,
    pub no_access_hash: u32,
    /// Seen in part only: the hash that came with it does not open it.
    pub min: u32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub places: Vec<Place>,
    pub skipped: Skipped,
    /// The server's total of dialogs in the main list and in the archive,
    /// private chats included.
    pub counts: [i32; 2],
}

/// The chat behind `peer`, if the account is in it and can open it.
pub(crate) fn place(
    peer: &tl::enums::Peer,
    chats: &[tl::enums::Chat],
    top_message: i32,
    skipped: &mut Skipped,
) -> Option<Place> {
    let (tag, id) = key(peer);
    let found = |kind, access_hash, title: &str, migrated| Place {
        kind,
        id,
        access_hash,
        title: title.to_owned(),
        migrated,
        top_message,
    };
    type Reason = fn(&mut Skipped) -> &mut u32;
    let found_one = |chat: &tl::enums::Chat| -> Option<(Option<Place>, Option<Reason>)> {
        match chat {
            tl::enums::Chat::Chat(c) if tag == 1 && c.id == id => Some(if c.left {
                (None, Some(|s| &mut s.left))
            } else {
                let migrated = c.migrated_to.is_some();
                (Some(found(PlaceKind::Group, 0, &c.title, migrated)), None)
            }),
            // The direct messages of a channel are private chats.
            tl::enums::Chat::Channel(c) if tag == 2 && c.id == id && !c.monoforum => {
                let kind = if c.broadcast {
                    PlaceKind::Channel
                } else {
                    PlaceKind::Supergroup
                };
                Some(match c.access_hash {
                    _ if c.left => (None, Some(|s| &mut s.left)),
                    _ if c.min => (None, Some(|s| &mut s.min)),
                    None => (None, Some(|s| &mut s.no_access_hash)),
                    Some(hash) => (Some(found(kind, hash, &c.title, false)), None),
                })
            }
            tl::enums::Chat::Forbidden(c) if tag == 1 && c.id == id => {
                Some((None, Some(|s| &mut s.forbidden)))
            }
            tl::enums::Chat::ChannelForbidden(c) if tag == 2 && c.id == id => {
                Some((None, Some(|s| &mut s.forbidden)))
            }
            _ => None,
        }
    };
    let (place, reason) = chats.iter().find_map(found_one)?;
    if let Some(of) = reason {
        *of(skipped) += 1;
    }
    place
}

pub(crate) struct Page {
    pub(crate) dialogs: Vec<tl::types::Dialog>,
    pub(crate) messages: Vec<tl::enums::Message>,
    pub(crate) chats: Vec<tl::enums::Chat>,
    pub(crate) users: Vec<tl::enums::User>,
    count: i32,
    /// No dialog is left out of this answer.
    pub(crate) whole: bool,
    pub(crate) empty: bool,
}

pub(crate) async fn dialogs<A: Api>(
    api: &mut Paced<'_, A>,
    request: &f::messages::GetDialogs,
) -> Result<Page, TgError> {
    use tl::enums::messages::Dialogs;
    let (dialogs, messages, chats, users, count) = match api.call(request).await? {
        Dialogs::Dialogs(d) => (d.dialogs, d.messages, d.chats, d.users, None),
        Dialogs::Slice(d) => (d.dialogs, d.messages, d.chats, d.users, Some(d.count)),
        Dialogs::NotModified(_) => return Err(TgError::Protocol),
    };
    Ok(Page {
        whole: count.is_none(),
        count: count.unwrap_or(dialogs.len() as i32),
        empty: dialogs.is_empty(),
        dialogs: dialogs
            .into_iter()
            .filter_map(|dialog| match dialog {
                tl::enums::Dialog::Dialog(d) => Some(d),
                _ => None,
            })
            .collect(),
        messages,
        chats,
        users,
    })
}

impl Listing {
    /// Adds the chats of `page` not seen before; whether there was one.
    fn take(&mut self, page: &Page, seen: &mut HashSet<(u8, i64)>, me: i64) -> bool {
        let mut new = false;
        for dialog in &page.dialogs {
            if !seen.insert(key(&dialog.peer)) {
                continue;
            }
            new = true;
            if key(&dialog.peer) == (0, me) {
                self.places[0].top_message = dialog.top_message;
            } else {
                let skipped = &mut self.skipped;
                self.places.extend(place(
                    &dialog.peer,
                    &page.chats,
                    dialog.top_message,
                    skipped,
                ));
            }
        }
        new
    }
}

/// How a dialog is named as the start of the next page.
pub(crate) fn offset_peer(
    peer: &tl::enums::Peer,
    chats: &[tl::enums::Chat],
    users: &[tl::enums::User],
) -> Option<tl::enums::InputPeer> {
    let (tag, id) = key(peer);
    if tag == 0 {
        return users.iter().find_map(|user| match user {
            tl::enums::User::User(u) if u.id == id => Some(
                tl::types::InputPeerUser {
                    user_id: id,
                    access_hash: u.access_hash?,
                }
                .into(),
            ),
            _ => None,
        });
    }
    chats.iter().find_map(|chat| match chat {
        tl::enums::Chat::Chat(c) if tag == 1 && c.id == id => {
            Some(tl::types::InputPeerChat { chat_id: id }.into())
        }
        tl::enums::Chat::Forbidden(c) if tag == 1 && c.id == id => {
            Some(tl::types::InputPeerChat { chat_id: id }.into())
        }
        tl::enums::Chat::Channel(c) if tag == 2 && c.id == id && !c.min => Some(
            tl::types::InputPeerChannel {
                channel_id: id,
                access_hash: c.access_hash?,
            }
            .into(),
        ),
        tl::enums::Chat::ChannelForbidden(c) if tag == 2 && c.id == id => Some(
            tl::types::InputPeerChannel {
                channel_id: id,
                access_hash: c.access_hash,
            }
            .into(),
        ),
        _ => None,
    })
}

/// The date of message `id` of `peer`, if the page holds it.
pub(crate) fn date_of(
    messages: &[tl::enums::Message],
    peer: &tl::enums::Peer,
    id: i32,
) -> Option<i32> {
    messages.iter().find_map(|message| match message {
        tl::enums::Message::Message(m) if m.id == id && m.peer_id == *peer => Some(m.date),
        tl::enums::Message::Service(m) if m.id == id && m.peer_id == *peer => Some(m.date),
        _ => None,
    })
}

/// Saved Messages first, then every channel and group, the archived ones too.
pub async fn list<A: Api>(api: &A, pace: Duration) -> Result<Listing, TgError> {
    let mut api = Paced::new(api, pace);
    let me = f::users::GetUsers {
        id: vec![tl::enums::InputUser::UserSelf],
    };
    let Some(tl::enums::User::User(me)) = api.call(&me).await?.into_iter().next() else {
        return Err(TgError::Protocol);
    };
    let mut listing = Listing {
        places: vec![Place {
            kind: PlaceKind::Saved,
            id: me.id,
            access_hash: 0,
            title: String::new(),
            migrated: false,
            top_message: 0,
        }],
        ..Listing::default()
    };
    let mut seen = HashSet::new();
    // 0: the main list, 1: the archive.
    for folder in [0, 1] {
        let first = f::messages::GetDialogs {
            exclude_pinned: false,
            folder_id: Some(folder),
            offset_date: 0,
            offset_id: 0,
            offset_peer: tl::enums::InputPeer::Empty,
            limit: 100,
            hash: 0,
        };
        let mut request = first.clone();
        // Offsets already asked from: the next one is older, or a new one of the
        // same second.
        let mut used = HashSet::new();
        loop {
            let page = dialogs(&mut api, &request).await?;
            if request == first {
                listing.counts[folder as usize] = page.count;
            }
            if page.empty {
                break;
            }
            let new = listing.take(&page, &mut seen, me.id);
            if page.whole {
                break;
            }
            // Pinned chats came with the first page and are out of date order:
            // they are never an offset.
            request.exclude_pinned = true;
            let next = page
                .dialogs
                .iter()
                .rev()
                .filter(|d| !d.pinned)
                .find_map(|d| {
                    let date = date_of(&page.messages, &d.peer, d.top_message)?;
                    let peer = offset_peer(&d.peer, &page.chats, &page.users)?;
                    Some((date, d.top_message, key(&d.peer), peer))
                });
            let Some((date, id, chat, peer)) = next else {
                // A chat without a message has no date. Nothing new with it is
                // the end.
                if new {
                    continue;
                }
                break;
            };
            // Going on would go round for ever, and stopping here would pass a
            // cut list off as a whole one.
            let newer = request.offset_date != 0 && date > request.offset_date;
            if newer || !used.insert((date, id, chat)) {
                return Err(TgError::Protocol);
            }
            request.offset_date = date;
            request.offset_id = id;
            request.offset_peer = peer;
        }
        // A chat with a new message has moved above the offsets meanwhile.
        if request != first {
            let page = dialogs(&mut api, &first).await?;
            listing.take(&page, &mut seen, me.id);
        }
    }
    Ok(listing)
}
