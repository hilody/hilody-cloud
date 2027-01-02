//! What a bot reads.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use super::account::id_of;
use super::convert::{self, Facts, Rules};
use super::types::{
    ChatId, ChatKind, TgChanges, TgChat, TgFile, TgIdPage, TgMark, TgUser, TgWriter, TgWriters,
};
use super::{locked, Client, Failure, FailureKind};
use crate::bot::{self, Refused};
use crate::error::TgError;
use crate::links;
use crate::log::{self, State};

/// Ids or channels in one request.
const MOST: usize = 100;
/// Pages of the private box looked through for a `/start`.
const PAGES: usize = 20;

/// A channel a bot can no longer open is gone to it, whatever the hash.
fn gone(error: TgError) -> Failure {
    match error {
        TgError::PeerInvalid => Failure::of(FailureKind::NotFound),
        other => other.into(),
    }
}

/// The messages and ids that left the private box since a mark.
struct Box_ {
    messages: Vec<tl::enums::Message>,
    updates: Vec<tl::enums::Update>,
    chats: Vec<tl::enums::Chat>,
    users: Vec<tl::enums::User>,
    next: TgMark,
    done: bool,
    too_long: bool,
}

/// Prints the name an update request was refused with, which [`Failure`] drops,
/// at the 1st, 2nd, 4th, 8th... time in a row.
// shortcut: stderr, which only a desktop terminal shows; a logger once Android
// must show it too.
fn told<T>(method: &str, result: Result<T, TgError>) -> Result<T, TgError> {
    static REFUSED: Mutex<(String, u32)> = Mutex::new((String::new(), 0));
    let mut last = REFUSED.lock().unwrap_or_else(PoisonError::into_inner);
    match &result {
        Err(TgError::Rpc { name, .. }) => {
            if last.0 != *name {
                *last = (name.clone(), 0);
            }
            last.1 = last.1.saturating_add(1);
            if last.1.is_power_of_two() {
                eprintln!("telegram: {method} refused: {name} ({} in a row)", last.1);
            }
        }
        Err(_) => {}
        Ok(_) => *last = (String::new(), 0),
    }
    result
}

/// Adds who wrote to the bot in a private chat to `found`, each once, in the
/// order of their first message. At `/start <code>` its sender alone is left,
/// and this answers true. Bots, the bot itself and groups are left out.
fn add_writers(
    found: &mut Vec<TgWriter>,
    messages: &[tl::enums::Message],
    users: &[tl::enums::User],
    code: &str,
) -> bool {
    let wanted = format!("/start {code}");
    for message in messages {
        let tl::enums::Message::Message(m) = message else {
            continue;
        };
        let tl::enums::Peer::User(peer) = &m.peer_id else {
            continue;
        };
        if m.out {
            continue;
        }
        let known = users.iter().find_map(|user| match user {
            tl::enums::User::User(user) if user.id == peer.user_id => Some(user),
            _ => None,
        });
        if known.is_some_and(|user| user.bot) {
            continue;
        }
        let code = m.message == wanted;
        let user = match known {
            Some(user) => convert::user(user.clone()),
            // The sender of the code is returned even when unknown; others only with their name.
            None if code => TgUser {
                id: peer.user_id,
                name: String::new(),
                username: None,
            },
            None => continue,
        };
        let writer = TgWriter {
            user,
            message: m.id,
            code,
        };
        if code {
            *found = vec![writer];
            return true;
        }
        match found.iter_mut().find(|w| w.user.id == writer.user.id) {
            Some(earlier) => earlier.message = earlier.message.max(m.id),
            None => found.push(writer),
        }
    }
    false
}

fn mark_of(state: tl::enums::updates::State) -> TgMark {
    let tl::enums::updates::State::State(state) = state;
    TgMark {
        pts: state.pts,
        qts: state.qts,
        date: state.date,
    }
}

impl Client {
    /// The channel or supergroup of a link, which the bot must belong to: by
    /// username, or by the id of a private one.
    pub async fn chat_of(
        &self,
        username: Option<&str>,
        channel: Option<i64>,
    ) -> Result<TgChat, Failure> {
        self.run(async {
            let chat = match (username, channel) {
                (Some(name), _) => links::Chat::Username(name.to_owned()),
                (None, Some(id)) => links::Chat::Id(id),
                (None, None) => return Err(TgError::NotAllowed.into()),
            };
            let link = self.signed_in()?;
            let found = match bot::resolve(&link.connection, &chat).await {
                Err(TgError::Rpc { name, .. })
                    if name == "USERNAME_NOT_OCCUPIED" || name == "USERNAME_INVALID" =>
                {
                    return Err(Failure::of(FailureKind::NotFound))
                }
                found => found?,
            };
            let joined = found.map_err(|refused| {
                Failure::of(match refused {
                    Refused::NotMember => FailureKind::NotMember,
                    Refused::Group => FailureKind::BasicGroup,
                    Refused::NotAChannel => FailureKind::NotAChannel,
                })
            })?;
            let id = ChatId {
                kind: ChatKind::Channel,
                id: joined.channel.id,
            };
            self.remember([(id, joined.channel.access_hash)]);
            Ok(TgChat {
                id,
                title: joined.title,
                forum: joined.forum,
                access_hash: joined.channel.access_hash,
                restriction: Rules::default().restriction(&joined.restriction),
                supergroup: joined.group,
                bot: false,
            })
        })
        .await
    }

    /// Those of `chats` the bot still sees. One request for those with a hash,
    /// unless a channel it left spoils the batch: then the batch is halved until
    /// that one is alone. The server refuses a batch with zeros for hashes, so
    /// each channel without one is asked alone.
    pub async fn channels(&self, chats: &[ChatId]) -> Result<Vec<TgChat>, Failure> {
        self.run(async {
            let mut asked = Vec::new();
            for &chat in chats {
                asked.push(self.channel(chat)?);
            }
            let (hashed, unmet): (Vec<_>, Vec<_>) =
                asked.into_iter().partition(|c| c.access_hash != 0);
            let mut batches: VecDeque<Vec<bot::Channel>> = hashed
                .chunks(MOST)
                .chain(unmet.chunks(1))
                .map(<[_]>::to_vec)
                .collect();
            let mut seen = Vec::new();
            while let Some(mut batch) = batches.pop_front() {
                let request = f::channels::GetChannels {
                    id: batch.iter().copied().map(bot::input).collect(),
                };
                let found = match self.invoke(&request).await {
                    Ok(tl::enums::messages::Chats::Chats(found)) => found.chats,
                    Ok(tl::enums::messages::Chats::Slice(found)) => found.chats,
                    Err(TgError::NotFound | TgError::PeerInvalid) => {
                        if batch.len() > 1 {
                            let rest = batch.split_off(batch.len() / 2);
                            batches.push_front(rest);
                            batches.push_front(batch);
                        }
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                let from = seen.len();
                seen.extend(found.iter().filter_map(|chat| match chat {
                    tl::enums::Chat::Channel(c) if !c.left => {
                        Some(convert::channel(&Rules::default(), c))
                    }
                    _ => None,
                }));
                // At once: a later request of this call may fail.
                self.remember(seen[from..].iter().map(|chat| (chat.id, chat.access_hash)));
            }
            Ok(seen)
        })
        .await
    }

    /// A new connection has no hash of a channel, and only `getChannels` is
    /// known to take zero: a bot asks it before any other request naming one.
    ///
    /// An account asks who it is before it names a private chat without a hash:
    /// its Saved Messages are named alike.
    pub(super) async fn meet(&self, chat: ChatId) -> Result<(), Failure> {
        if self.is_account() {
            if chat.kind == ChatKind::User
                && self.hash(chat).is_none()
                && locked(&self.me).is_none()
            {
                self.me().await?;
            }
            return Ok(());
        }
        if chat.kind != ChatKind::Channel || self.hash(chat).is_some() {
            return Ok(());
        }
        // shortcut: one lock for every channel, and a refusal is not kept, so
        // each caller that waited asks again. Per chat if that costs waits.
        let _one = self.meeting.lock().await;
        if self.hash(chat).is_none() && self.channels(&[chat]).await?.is_empty() {
            return Err(Failure::of(FailureKind::NotFound));
        }
        Ok(())
    }

    /// At most 100 ids. In the private chat of a user only its messages are
    /// files, while every message counts for the `top` of the page.
    pub async fn messages_by_id(&self, chat: ChatId, ids: &[i32]) -> Result<TgIdPage, Failure> {
        self.run(async {
            if ids.len() > MOST {
                return Err(TgError::NotAllowed.into());
            }
            let found = self.by_ids(chat, ids).await?;
            let facts = convert::facts(&Rules::default(), &found.chats, chat);
            let mut wanted = ids.to_vec();
            let mut page = TgIdPage {
                files: Vec::new(),
                answered: 0,
                top: 0,
            };
            for message in &found.messages {
                let id = id_of(message);
                let Some(at) = wanted.iter().position(|&w| w == id) else {
                    continue;
                };
                wanted.swap_remove(at);
                page.answered += 1;
                if !matches!(message, tl::enums::Message::Empty(_)) {
                    page.top = page.top.max(id);
                }
                page.files.extend(
                    convert::file(&Rules::default(), &facts, message)
                        .filter(|file| file.chat == chat),
                );
            }
            Ok(page)
        })
        .await
    }

    /// Where the change log of `channel` stands now; without one, the box of the
    /// private chats.
    pub async fn mark(&self, channel: Option<ChatId>) -> Result<TgMark, Failure> {
        self.run(async {
            let link = self.signed_in()?;
            let Some(chat) = channel else {
                let request = f::updates::GetState {};
                let state = link.connection.invoke(None, &request).await;
                return Ok(mark_of(told("updates.getState", state)?));
            };
            self.meet(chat).await?;
            let request = f::channels::GetFullChannel {
                channel: bot::input(self.channel(chat)?),
            };
            let tl::enums::messages::ChatFull::Full(found) =
                link.connection.invoke(None, &request).await.map_err(gone)?;
            let facts = convert::facts(&Rules::default(), &found.chats, chat);
            if facts.gone || facts.left {
                return Err(Failure::of(FailureKind::NotFound));
            }
            let tl::enums::ChatFull::ChannelFull(full) = found.full_chat else {
                return Err(TgError::Protocol.into());
            };
            Ok(TgMark {
                pts: full.pts,
                ..TgMark::default()
            })
        })
        .await
    }

    /// The next part of the change log of a channel. A private chat has none of
    /// its own: the box holds the messages of every person.
    pub async fn changes(&self, chat: ChatId, since: TgMark) -> Result<TgChanges, Failure> {
        self.run(async {
            if chat.kind == ChatKind::User {
                return self.box_changes(since).await;
            }
            self.meet(chat).await?;
            let link = self.signed_in()?;
            let page = log::read_page(&link.connection, self.channel(chat)?, since.pts, false)
                .await
                .map_err(gone)?;
            let facts = convert::facts(&Rules::default(), &page.chats, chat);
            Ok(TgChanges {
                files: files_in(&facts, page.added.iter().chain(&page.edited), |id| {
                    id == chat
                }),
                next: TgMark {
                    pts: page.pts,
                    ..TgMark::default()
                },
                done: page.state == State::End,
                too_long: page.state == State::Lost,
                deleted: page.deleted,
            })
        })
        .await
    }

    async fn box_page(&self, since: TgMark) -> Result<Box_, Failure> {
        use tl::enums::updates::Difference;
        let link = self.signed_in()?;
        let request = f::updates::GetDifference {
            pts: since.pts,
            pts_limit: None,
            pts_total_limit: None,
            // Zero is refused as `DATE_EMPTY`; the place is told by `pts`.
            date: since.date.max(1),
            qts: since.qts,
            qts_limit: None,
        };
        let empty = |next, done, too_long| Box_ {
            messages: Vec::new(),
            updates: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
            next,
            done,
            too_long,
        };
        let difference = link.connection.invoke(None, &request).await;
        Ok(match told("updates.getDifference", difference)? {
            Difference::Empty(e) => empty(
                TgMark {
                    date: e.date,
                    ..since
                },
                true,
                false,
            ),
            Difference::Difference(d) => Box_ {
                messages: d.new_messages,
                updates: d.other_updates,
                chats: d.chats,
                users: d.users,
                next: mark_of(d.state),
                done: true,
                too_long: false,
            },
            Difference::Slice(d) => {
                let next = mark_of(d.intermediate_state);
                if next == since {
                    return Err(TgError::Protocol.into());
                }
                Box_ {
                    messages: d.new_messages,
                    updates: d.other_updates,
                    chats: d.chats,
                    users: d.users,
                    next,
                    done: false,
                    too_long: false,
                }
            }
            Difference::TooLong(d) => empty(
                TgMark {
                    pts: d.pts,
                    ..since
                },
                false,
                true,
            ),
        })
    }

    async fn box_changes(&self, since: TgMark) -> Result<TgChanges, Failure> {
        let page = self.box_page(since).await?;
        let mut edited = Vec::new();
        let mut deleted = Vec::new();
        for update in page.updates {
            match update {
                tl::enums::Update::EditMessage(u) => edited.push(u.message),
                tl::enums::Update::DeleteMessages(u) => deleted.extend(u.messages),
                _ => {}
            }
        }
        let facts = convert::facts(
            &Rules::default(),
            &page.chats,
            ChatId {
                kind: ChatKind::User,
                id: 0,
            },
        );
        Ok(TgChanges {
            files: files_in(&facts, page.messages.iter().chain(&edited), |chat| {
                chat.kind == ChatKind::User
            }),
            deleted,
            next: page.next,
            done: page.done,
            too_long: page.too_long,
        })
    }

    /// Who wrote to the bot after `since`: only the sender of `/start <code>`
    /// once it is there. Past a part of the box that is gone, `next` is a newer
    /// mark. Asking from the old one is refused again, and skips what came in
    /// between.
    pub async fn started_by(&self, code: &str, since: TgMark) -> Result<TgWriters, Failure> {
        self.run(async {
            let mut at = since;
            let mut next = since;
            let mut writers = Vec::new();
            for _ in 0..PAGES {
                let page = self.box_page(at).await?;
                if page.too_long {
                    next = page.next;
                }
                if add_writers(&mut writers, &page.messages, &page.users, code) || page.done {
                    break;
                }
                at = page.next;
            }
            Ok(TgWriters { writers, next })
        })
        .await
    }

    /// The titles of the forum topics the server still knows.
    pub async fn topic_titles(
        &self,
        chat: ChatId,
        topics: Vec<i32>,
    ) -> Result<BTreeMap<i32, String>, Failure> {
        self.run(async {
            self.meet(chat).await?;
            let link = self.signed_in()?;
            bot::topic_titles(&link.connection, self.channel(chat)?, topics)
                .await
                .map_err(gone)
        })
        .await
    }
}

fn files_in<'a>(
    facts: &Facts,
    messages: impl Iterator<Item = &'a tl::enums::Message>,
    wanted: impl Fn(ChatId) -> bool,
) -> Vec<TgFile> {
    messages
        .filter_map(|message| convert::file(&Rules::default(), facts, message))
        .filter(|file| wanted(file.chat))
        .collect()
}
