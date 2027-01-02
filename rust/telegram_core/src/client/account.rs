//! Reading chats and messages, one request a call.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use serde::{Deserialize, Serialize};

use super::convert::{self, Facts, Rules};
use super::types::{
    ChatId, ChatKind, TgChat, TgChatPage, TgFile, TgFilter, TgFilterPage, TgSearchPage,
};
use super::{locked, Client, Failure, FailureKind};
use crate::chats::{date_of, dialogs, offset_peer, place, Paced, Skipped};
use crate::error::TgError;
use crate::Kind;

/// Chats in one request for marks, and messages in one page.
const MOST: usize = 100;

/// Chat listings remembered at once.
const LISTINGS: usize = 8;

/// What one chat listing has seen, and on which of its pages first.
#[derive(Default)]
pub(super) struct Listed {
    chats: HashMap<(u8, i64), u32>,
    offsets: HashMap<(i32, i32, i32, u8, i64), u32>,
}

/// Whether an earlier page than `page` had `key`. The same page asked for again
/// answers the same.
fn earlier<K: Eq + Hash>(seen: &mut HashMap<K, u32>, key: K, page: u32) -> bool {
    *seen.entry(key).or_insert(page) < page
}

/// Where the next page of the chat list starts.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Cursor {
    /// Which listing, and which page of it.
    listing: u64,
    page: u32,
    /// 0: the main list, 1: the archive.
    folder: i32,
    /// Set after the first page of a folder.
    later: bool,
    /// The first page once more: a chat with a new message moved above the
    /// offsets meanwhile.
    again: bool,
    date: i32,
    id: i32,
    /// Its kind, id and access hash.
    peer: Option<(u8, i64, i64)>,
}

impl Cursor {
    fn next_folder(self) -> Option<Self> {
        (self.folder == 0).then(|| Self {
            folder: 1,
            ..Self::default()
        })
    }

    fn end_of_folder(self) -> Option<Self> {
        if self.later && !self.again {
            Some(Self {
                folder: self.folder,
                again: true,
                ..Self::default()
            })
        } else {
            self.next_folder()
        }
    }

    fn request(&self) -> f::messages::GetDialogs {
        f::messages::GetDialogs {
            // Pinned chats come with the first page and are out of date order.
            exclude_pinned: self.later,
            folder_id: Some(self.folder),
            offset_date: self.date,
            offset_id: self.id,
            offset_peer: input_peer(self.peer),
            limit: MOST as i32,
            hash: 0,
        }
    }
}

fn named(peer: &tl::enums::InputPeer) -> Option<(u8, i64, i64)> {
    match peer {
        tl::enums::InputPeer::User(p) => Some((0, p.user_id, p.access_hash)),
        tl::enums::InputPeer::Chat(p) => Some((1, p.chat_id, 0)),
        tl::enums::InputPeer::Channel(p) => Some((2, p.channel_id, p.access_hash)),
        _ => None,
    }
}

/// Where the next page of a search of every chat starts.
#[derive(Serialize, Deserialize)]
struct Found {
    /// Which search, and which page of it.
    listing: u64,
    page: u32,
    rate: i32,
    id: i32,
    /// Its kind, id and access hash.
    peer: (u8, i64, i64),
}

fn input_peer(peer: Option<(u8, i64, i64)>) -> tl::enums::InputPeer {
    match peer {
        None => tl::enums::InputPeer::Empty,
        Some((0, user_id, access_hash)) => tl::types::InputPeerUser {
            user_id,
            access_hash,
        }
        .into(),
        Some((1, chat_id, _)) => tl::types::InputPeerChat { chat_id }.into(),
        Some((_, channel_id, access_hash)) => tl::types::InputPeerChannel {
            channel_id,
            access_hash,
        }
        .into(),
    }
}

fn filter_of(filter: TgFilter) -> tl::enums::MessagesFilter {
    match filter {
        TgFilter::Music => tl::enums::MessagesFilter::InputMessagesFilterMusic,
        TgFilter::Document => tl::enums::MessagesFilter::InputMessagesFilterDocument,
    }
}

pub(super) struct Messages {
    pub messages: Vec<tl::enums::Message>,
    pub chats: Vec<tl::enums::Chat>,
    pub users: Vec<tl::enums::User>,
    pub count: i32,
    pub inexact: bool,
}

pub(super) fn opened(answer: tl::enums::messages::Messages) -> Result<Messages, TgError> {
    use tl::enums::messages::Messages as M;
    Ok(match answer {
        // The whole result: no total is given because it is all here.
        M::Messages(m) => Messages {
            count: m.messages.len() as i32,
            inexact: false,
            messages: m.messages,
            chats: m.chats,
            users: m.users,
        },
        M::Slice(m) => Messages {
            count: m.count,
            inexact: m.inexact,
            messages: m.messages,
            chats: m.chats,
            users: m.users,
        },
        M::ChannelMessages(m) => Messages {
            count: m.count,
            inexact: m.inexact,
            messages: m.messages,
            chats: m.chats,
            users: m.users,
        },
        M::NotModified(_) => return Err(TgError::Protocol),
    })
}

/// The chat, id and date of a message that is still there.
fn head(message: &tl::enums::Message) -> Option<(&tl::enums::Peer, i32, i32)> {
    match message {
        tl::enums::Message::Message(m) => Some((&m.peer_id, m.id, m.date)),
        tl::enums::Message::Service(m) => Some((&m.peer_id, m.id, m.date)),
        tl::enums::Message::Empty(_) => None,
    }
}

pub(super) fn id_of(message: &tl::enums::Message) -> i32 {
    match message {
        tl::enums::Message::Empty(m) => m.id,
        tl::enums::Message::Message(m) => m.id,
        tl::enums::Message::Service(m) => m.id,
    }
}

fn restricted(users: &[tl::enums::User]) -> bool {
    users
        .iter()
        .any(|u| matches!(u, tl::enums::User::User(u) if u.restriction_reason.is_some()))
}

/// [`convert::facts`], and the restriction of a person or bot, which only the
/// users of an answer tell of. Our own closes nothing of Saved Messages.
fn facts_of(
    rules: &Rules,
    chats: &[tl::enums::Chat],
    users: &[tl::enums::User],
    chat: ChatId,
) -> Facts {
    let mut facts = convert::facts(rules, chats, chat);
    if chat.kind == ChatKind::User {
        facts.restriction = users.iter().find_map(|user| match user {
            tl::enums::User::User(u) if u.id == chat.id && !u.is_self => {
                rules.restriction(&u.restriction_reason)
            }
            _ => None,
        });
    }
    facts
}

impl Client {
    /// A number no other listing has, one of an earlier connection included.
    fn new_listing(&self) -> u64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_micros() as u64);
        let mut listed = locked(&self.listed);
        let next = listed.keys().next_back().map_or(0, |last| last + 1);
        let listing = next.max(now);
        listed.insert(listing, Listed::default());
        if listed.len() > LISTINGS {
            listed.pop_first();
        }
        listing
    }

    fn seen<T>(&self, listing: u64, look: impl FnOnce(&mut Listed) -> T) -> T {
        look(locked(&self.listed).entry(listing).or_default())
    }

    pub(super) fn is_account(&self) -> bool {
        locked(&self.link)
            .as_ref()
            .is_some_and(|link| link.connection.kind() == Kind::Account)
    }

    /// The rules of restrictions, read from the server only once one turns up.
    pub(super) async fn rules(&self, needed: bool) -> Result<Rules, Failure> {
        // A bot may not ask: our own platform is all it goes by.
        if !needed || !self.is_account() {
            return Ok(Rules::default());
        }
        let rules = self
            .rules
            .get_or_try_init(|| async {
                let request = f::help::GetAppConfig { hash: 0 };
                Ok::<_, TgError>(convert::rules(self.invoke(&request).await?))
            })
            .await
            .map_err(|error| Failure::from(error).shared())?;
        Ok(rules.clone())
    }

    /// What names `chat` in a request. An account needs the hash of a channel
    /// and of anyone but itself; `meet` first, which asks who it is.
    pub(super) fn peer(&self, chat: ChatId) -> Result<tl::enums::InputPeer, Failure> {
        let account = self.is_account();
        if account && locked(&self.forbidden).contains(&chat) {
            return Err(Failure::of(FailureKind::NotFound));
        }
        Ok(match chat.kind {
            ChatKind::User => match (*locked(&self.me), self.hash(chat)) {
                // The chat with a bot has its own way, in `bot_chat`.
                _ if !account => tl::enums::InputPeer::PeerSelf,
                (Some(me), _) if me == chat.id => tl::enums::InputPeer::PeerSelf,
                (_, Some(access_hash)) => tl::types::InputPeerUser {
                    user_id: chat.id,
                    access_hash,
                }
                .into(),
                _ => return Err(Failure::of(FailureKind::ChatUnknown)),
            },
            ChatKind::Group => tl::types::InputPeerChat { chat_id: chat.id }.into(),
            ChatKind::Channel => tl::types::InputPeerChannel {
                channel_id: chat.id,
                access_hash: match self.hash(chat) {
                    Some(hash) => hash,
                    None if !account => 0,
                    None => return Err(Failure::of(FailureKind::ChatUnknown)),
                },
            }
            .into(),
        })
    }

    /// An account is told nothing of a chat it may not see here.
    fn check(&self, chat: ChatId, facts: &Facts) -> Result<(), Failure> {
        if !self.is_account() {
            return Ok(());
        }
        if facts.restriction.is_some() {
            locked(&self.forbidden).insert(chat);
        } else if !facts.gone {
            return Ok(());
        }
        Err(Failure::of(FailureKind::NotFound))
    }

    /// One page of the chats of the account, private chats with people and bots
    /// included (`ChatKind::User`): the caller picks what it shows. Saved
    /// Messages is not among them.
    pub async fn chats(&self, token: Option<&str>) -> Result<TgChatPage, Failure> {
        self.run(async {
            let cursor = match token {
                None => Cursor {
                    listing: self.new_listing(),
                    ..Cursor::default()
                },
                Some(token) => serde_json::from_str(token).map_err(|_| TgError::Protocol)?,
            };
            let request = cursor.request();
            let page = dialogs(&mut Paced::new(self, Duration::ZERO), &request).await?;
            let rules = self
                .rules(restricted(&page.users) || convert::has_restriction(&page.chats, &[]))
                .await?;
            // A group we were put out of answers a question about it alone with
            // an error, so only the list tells of it. One we are back in is
            // listed normally again, and cleared below.
            {
                let mut forbidden = locked(&self.forbidden);
                for chat in &page.chats {
                    let (kind, id) = match chat {
                        tl::enums::Chat::Forbidden(c) => (ChatKind::Group, c.id),
                        tl::enums::Chat::ChannelForbidden(c) => (ChatKind::Channel, c.id),
                        _ => continue,
                    };
                    forbidden.insert(ChatId { kind, id });
                }
            }
            let mut chats = Vec::new();
            let mut new = false;
            for dialog in &page.dialogs {
                let key = crate::chats::key(&dialog.peer);
                if self.seen(cursor.listing, |l| earlier(&mut l.chats, key, cursor.page)) {
                    continue;
                }
                new = true;
                let id = convert::chat_id(&dialog.peer);
                if id.kind == ChatKind::User {
                    let own = |u: &tl::enums::User| matches!(u, tl::enums::User::User(u) if u.id == id.id && u.is_self);
                    if page.users.iter().any(own) {
                        continue;
                    }
                } else {
                    let found = place(
                        &dialog.peer,
                        &page.chats,
                        dialog.top_message,
                        &mut Skipped::default(),
                    );
                    // A basic group that moved on would show twice.
                    if !found.is_some_and(|found| !found.migrated) {
                        continue;
                    }
                }
                let found = self.found_chat(&rules, id, &page.chats, &page.users);
                // Nothing opens a person without a hash.
                let Some(chat) = found.filter(|c| id.kind != ChatKind::User || c.access_hash != 0)
                else {
                    continue;
                };
                let mut forbidden = locked(&self.forbidden);
                if chat.restriction.is_some() {
                    forbidden.insert(id);
                } else {
                    forbidden.remove(&id);
                }
                chats.push(chat);
            }
            let next = if cursor.again {
                cursor.next_folder()
            } else if page.empty || page.whole {
                cursor.end_of_folder()
            } else {
                let offset = page
                    .dialogs
                    .iter()
                    .rev()
                    .filter(|d| !d.pinned)
                    .find_map(|d| {
                        let date = date_of(&page.messages, &d.peer, d.top_message)?;
                        let peer = offset_peer(&d.peer, &page.chats, &page.users)?;
                        Some((date, d.top_message, named(&peer)?))
                    });
                match offset {
                    Some((date, id, peer)) => {
                        // Going on would go round for ever, and stopping would
                        // pass a cut list off as a whole one.
                        let newer = cursor.date != 0 && date > cursor.date;
                        let offset = (cursor.folder, date, id, peer.0, peer.1);
                        let round = self.seen(cursor.listing, |l| {
                            earlier(&mut l.offsets, offset, cursor.page)
                        });
                        if newer || round {
                            return Err(TgError::Protocol.into());
                        }
                        Some(Cursor {
                            later: true,
                            date,
                            id,
                            peer: Some(peer),
                            ..cursor
                        })
                    }
                    // Chats without a message have no date.
                    None if new => Some(Cursor {
                        later: true,
                        ..cursor
                    }),
                    None => cursor.end_of_folder(),
                }
            };
            let next = match next {
                Some(next) => {
                    let next = Cursor {
                        listing: cursor.listing,
                        page: cursor.page + 1,
                        ..next
                    };
                    Some(serde_json::to_string(&next).map_err(|_| TgError::Protocol)?)
                }
                None => None,
            };
            Ok(TgChatPage { chats, next })
        })
        .await
        .map_err(Failure::shared)
    }

    /// A number that moves when a chat changes: the `pts` of a channel, the
    /// newest message of the rest. One request for at most 100 chats; one
    /// without a dialog is left out.
    pub async fn marks(&self, chats: &[ChatId]) -> Result<HashMap<ChatId, i32>, Failure> {
        self.run(async {
            if chats.is_empty() {
                return Ok(HashMap::new());
            }
            if chats.len() > MOST {
                return Err(TgError::NotAllowed.into());
            }
            let mut peers = Vec::new();
            for &chat in chats {
                self.meet(chat).await?;
                let peer = self.peer(chat)?;
                peers.push(tl::types::InputDialogPeer { peer }.into());
            }
            let request = f::messages::GetPeerDialogs { peers };
            let tl::enums::messages::PeerDialogs::Dialogs(found) = self.invoke(&request).await?;
            let rules = self
                .rules(restricted(&found.users) || convert::has_restriction(&found.chats, &[]))
                .await?;
            for &chat in chats {
                self.check(chat, &facts_of(&rules, &found.chats, &found.users, chat))?;
            }
            Ok(found
                .dialogs
                .into_iter()
                .filter_map(|dialog| {
                    let tl::enums::Dialog::Dialog(d) = dialog else {
                        return None;
                    };
                    let chat = convert::chat_id(&d.peer);
                    let mark = match chat.kind {
                        ChatKind::Channel => d.pts?,
                        ChatKind::User | ChatKind::Group => d.top_message,
                    };
                    chats.contains(&chat).then_some((chat, mark))
                })
                .collect())
        })
        .await
    }

    /// One `messages.search`, newest first, of the messages older than `before`.
    /// `query`: only those Telegram finds by this text; empty takes all.
    pub async fn files(
        &self,
        chat: ChatId,
        filter: TgFilter,
        before: Option<i32>,
        limit: i32,
        query: &str,
    ) -> Result<TgFilterPage, Failure> {
        self.run(async {
            self.meet(chat).await?;
            let request = f::messages::Search {
                peer: self.peer(chat)?,
                q: query.to_owned(),
                from_id: None,
                saved_peer_id: None,
                saved_reaction: None,
                top_msg_id: None,
                filter: filter_of(filter),
                min_date: 0,
                max_date: 0,
                offset_id: before.unwrap_or(0),
                add_offset: 0,
                limit: limit.clamp(1, MOST as i32),
                max_id: 0,
                min_id: 0,
                hash: 0,
            };
            let found = opened(self.invoke(&request).await?)?;
            // A page that does not move down would be asked for again and again.
            if before.is_some_and(|before| found.messages.iter().any(|m| id_of(m) >= before)) {
                return Err(TgError::Protocol.into());
            }
            let rules = self
                .rules(
                    restricted(&found.users)
                        || convert::has_restriction(&found.chats, &found.messages),
                )
                .await?;
            let facts = facts_of(&rules, &found.chats, &found.users, chat);
            self.check(chat, &facts)?;
            Ok(TgFilterPage {
                ids: found.messages.iter().map(id_of).collect(),
                files: found
                    .messages
                    .iter()
                    .filter_map(|m| convert::file(&rules, &facts, m))
                    .collect(),
                count: found.count,
                inexact: found.inexact,
                empty: found
                    .messages
                    .iter()
                    .any(|m| matches!(m, tl::enums::Message::Empty(_))),
            })
        })
        .await
    }

    /// One `messages.searchGlobal`: the files of every chat of the account that
    /// Telegram finds by `query`, private chats included. A chat forbidden on
    /// this platform is left out, with its files, as is a group we left or that
    /// moved on, and the direct messages of a channel.
    pub async fn search_all(
        &self,
        query: &str,
        filter: TgFilter,
        token: Option<&str>,
        limit: i32,
    ) -> Result<TgSearchPage, Failure> {
        use tl::enums::messages::Messages as M;
        self.run(async {
            if query.trim().is_empty() {
                return Err(TgError::NotAllowed.into());
            }
            let cursor: Option<Found> = token
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| TgError::Protocol)?;
            let request = f::messages::SearchGlobal {
                broadcasts_only: false,
                groups_only: false,
                users_only: false,
                folder_id: None,
                community: None,
                q: query.to_owned(),
                filter: filter_of(filter),
                min_date: 0,
                max_date: 0,
                offset_rate: cursor.as_ref().map_or(0, |c| c.rate),
                offset_peer: input_peer(cursor.as_ref().map(|c| c.peer)),
                offset_id: cursor.as_ref().map_or(0, |c| c.id),
                limit: limit.clamp(1, MOST as i32),
            };
            let (messages, chats, users, whole, rate) = match self.invoke(&request).await? {
                M::Messages(m) => (m.messages, m.chats, m.users, true, None),
                M::Slice(m) => (m.messages, m.chats, m.users, false, m.next_rate),
                M::ChannelMessages(_) | M::NotModified(_) => return Err(TgError::Protocol.into()),
            };
            let rules = self
                .rules(restricted(&users) || convert::has_restriction(&chats, &messages))
                .await?;

            // Each chat of the results once; `None`: nothing of it is told.
            let mut seen: HashMap<ChatId, Option<Facts>> = HashMap::new();
            let mut told = Vec::new();
            let mut files = Vec::new();
            for message in &messages {
                let tl::enums::Message::Message(m) = message else {
                    continue;
                };
                let id = convert::chat_id(&m.peer_id);
                let facts = seen.entry(id).or_insert_with(|| {
                    if id.kind != ChatKind::User {
                        let mut skipped = Skipped::default();
                        let found = place(&m.peer_id, &chats, 0, &mut skipped);
                        // A `min` channel is one we are in.
                        if !found.map_or(skipped.min > 0, |found| !found.migrated) {
                            return None;
                        }
                    }
                    let chat = self.found_chat(&rules, id, &chats, &users)?;
                    let facts = facts_of(&rules, &chats, &users, id);
                    if self.check(id, &facts).is_err() || locked(&self.forbidden).contains(&id) {
                        return None;
                    }
                    told.push(chat);
                    Some(facts)
                });
                if let Some(facts) = facts {
                    files.extend(convert::file(&rules, facts, message));
                }
            }

            // Of every message, those that gave nothing too.
            let oldest = messages
                .iter()
                .filter_map(head)
                .map(|(_, _, date)| date)
                .min();
            let next = if whole || messages.is_empty() {
                None
            } else {
                let last = messages.iter().rev().find_map(head);
                let (peer, id, date) = last.ok_or(TgError::Protocol)?;
                let chat = convert::chat_id(peer);
                // A hash kept from before goes first: a `min` one opens nothing.
                let peer = self
                    .hash(chat)
                    .map(|hash| (crate::chats::key(peer).0, chat.id, hash))
                    .or_else(|| offset_peer(peer, &chats, &users).as_ref().and_then(named))
                    .ok_or(TgError::Protocol)?;
                let rate = rate.unwrap_or(date);
                let (listing, page) = match &cursor {
                    Some(c) => (c.listing, c.page),
                    None => (self.new_listing(), 0),
                };
                // An offset given before would go round for ever.
                let offset = (-1, rate, id, peer.0, peer.1);
                if self.seen(listing, |l| earlier(&mut l.offsets, offset, page)) {
                    return Err(TgError::Protocol.into());
                }
                let next = Found {
                    listing,
                    page: page + 1,
                    rate,
                    id,
                    peer,
                };
                Some(serde_json::to_string(&next).map_err(|_| TgError::Protocol)?)
            };
            Ok(TgSearchPage {
                files,
                chats: told,
                oldest,
                next,
            })
        })
        .await
        .map_err(Failure::shared)
    }

    /// The chat of a result as the answer tells of it, its hash remembered. The
    /// hash of a `min` one opens nothing: the one kept from before stays.
    fn found_chat(
        &self,
        rules: &Rules,
        id: ChatId,
        chats: &[tl::enums::Chat],
        users: &[tl::enums::User],
    ) -> Option<TgChat> {
        let plain = |title: String, access_hash, restriction| TgChat {
            id,
            title,
            forum: false,
            access_hash,
            restriction,
            supergroup: false,
        };
        match id.kind {
            ChatKind::User => users.iter().find_map(|user| match user {
                tl::enums::User::User(u) if u.id == id.id => {
                    if let Some(hash) = u.access_hash.filter(|_| !u.min) {
                        self.remember([(id, hash)]);
                    }
                    Some(plain(
                        convert::user(u.clone()).name,
                        self.hash(id).unwrap_or(0),
                        rules.restriction(&u.restriction_reason),
                    ))
                }
                _ => None,
            }),
            ChatKind::Group => chats.iter().find_map(|chat| match chat {
                tl::enums::Chat::Chat(c) if c.id == id.id => Some(plain(c.title.clone(), 0, None)),
                _ => None,
            }),
            ChatKind::Channel => chats.iter().find_map(|chat| match chat {
                tl::enums::Chat::Channel(c) if c.id == id.id => {
                    if let Some(hash) = c.access_hash.filter(|_| !c.min) {
                        self.remember([(id, hash)]);
                    }
                    Some(TgChat {
                        access_hash: self.hash(id).unwrap_or(0),
                        ..convert::channel(rules, c)
                    })
                }
                _ => None,
            }),
        }
    }

    /// The documents among the newest 100 messages of `chat` up to `message`.
    pub async fn files_before(&self, chat: ChatId, message: i32) -> Result<Vec<TgFile>, Failure> {
        self.run(async {
            self.meet(chat).await?;
            let request = f::messages::GetHistory {
                peer: self.peer(chat)?,
                // Messages older than this one.
                offset_id: message.saturating_add(1),
                offset_date: 0,
                add_offset: 0,
                limit: MOST as i32,
                max_id: 0,
                min_id: 0,
                hash: 0,
            };
            let found = opened(self.invoke(&request).await?)?;
            let rules = self
                .rules(
                    restricted(&found.users)
                        || convert::has_restriction(&found.chats, &found.messages),
                )
                .await?;
            let facts = facts_of(&rules, &found.chats, &found.users, chat);
            self.check(chat, &facts)?;
            Ok(found
                .messages
                .iter()
                .filter(|m| id_of(m) <= message)
                .filter_map(|m| convert::file(&rules, &facts, m))
                .collect())
        })
        .await
    }

    /// The messages with these ids, as the chat's kind asks for them.
    pub(super) async fn by_ids(&self, chat: ChatId, ids: &[i32]) -> Result<Messages, Failure> {
        let id = ids
            .iter()
            .map(|&id| tl::types::InputMessageId { id }.into())
            .collect();
        self.meet(chat).await?;
        let answer = match self.peer(chat)? {
            tl::enums::InputPeer::Channel(c) => {
                let channel = tl::types::InputChannel {
                    channel_id: c.channel_id,
                    access_hash: c.access_hash,
                };
                let request = f::channels::GetMessages {
                    channel: channel.into(),
                    id,
                };
                self.invoke(&request).await
            }
            _ => self.invoke(&f::messages::GetMessages { id }).await,
        };
        // A bot has no hash of its own: the channel is gone to it.
        let answer = answer.map_err(|error| match error {
            TgError::PeerInvalid if !self.is_account() => TgError::NotFound,
            other => other,
        })?;
        Ok(opened(answer)?)
    }

    /// The file of a message; `None` when the message is gone.
    pub async fn file(&self, chat: ChatId, message: i32) -> Result<Option<TgFile>, Failure> {
        self.run(async {
            let found = self.by_ids(chat, &[message]).await?;
            let rules = self
                .rules(
                    restricted(&found.users)
                        || convert::has_restriction(&found.chats, &found.messages),
                )
                .await?;
            let facts = facts_of(&rules, &found.chats, &found.users, chat);
            self.check(chat, &facts)?;
            // An answer that leaves the message out does not say it is gone.
            let answer = found.messages.iter().find(|m| id_of(m) == message);
            Ok(
                convert::file(&rules, &facts, answer.ok_or(TgError::Protocol)?)
                    // Private chats and basic groups share one row of ids.
                    .filter(|file| file.chat == chat),
            )
        })
        .await
    }
}
