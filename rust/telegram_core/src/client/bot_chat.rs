//! An account talking to one bot: reading their chat, asking its inline mode,
//! sending it a text and pressing its buttons, one request a call.
//!
//! Every call names a [`TgBot`], which only [`Client::find_bot`] and
//! [`Client::open_bot`] make, so no other private chat is reached from here.
//!
//! Of a text or a press, only `Refused`, `RateLimited`, `Frozen`,
//! `LoginRequired` and `ChatUnknown` say it was not done. After any other kind
//! it may have been done.

use std::time::{SystemTime, UNIX_EPOCH};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use super::account::{id_of, opened, Messages};
use super::convert::{self, Facts, Rules};
use super::types::{
    TgBot, TgBotMessage, TgButton, TgButtonKind, TgInlinePage, TgInlineResult, TgSent,
};
use super::{locked, Client, Failure, FailureKind};
use crate::error::TgError;
use crate::Kind;

/// Messages in one request of the chat.
const MOST: i32 = 100;
/// Requests in one read of the chat.
const PAGES: usize = 5;

/// A request Telegram turned down did nothing, unlike one whose answer was lost.
fn refusal(error: TgError) -> Failure {
    match error {
        // A stale access hash keeps its own kind: the bot is to be found again.
        TgError::Rpc { code, ref name }
            if (400..500).contains(&code) && name != "PEER_ID_INVALID" =>
        {
            Failure {
                code,
                ..Failure::of(FailureKind::Refused)
            }
        }
        other => other.into(),
    }
}

/// No answer from the bot: Telegram said so, or still holds the request on a
/// connection that answers.
fn silent(error: &TgError) -> bool {
    match error {
        TgError::Unanswered => true,
        TgError::Rpc { code, name } => {
            name == "BOT_RESPONSE_TIMEOUT" || (*code == -503 && name == "Timeout")
        }
        _ => false,
    }
}

fn peer(bot: &TgBot) -> tl::enums::InputPeer {
    tl::types::InputPeerUser {
        user_id: bot.id,
        access_hash: bot.access_hash,
    }
    .into()
}

fn button(text: String, kind: TgButtonKind) -> TgButton {
    TgButton {
        text,
        kind,
        data: None,
    }
}

/// A button under a message.
fn inline_button(found: tl::enums::KeyboardInlineButton) -> TgButton {
    use tl::enums::InlineButtonType as T;
    let tl::enums::KeyboardInlineButton::Button(found) = found;
    let kind = match found.r#type {
        // One that asks for the password cannot be pressed from here.
        T::Callback(callback) if !callback.requires_password => {
            return TgButton {
                data: Some(callback.data),
                ..button(found.text, TgButtonKind::Callback)
            }
        }
        T::Url(_) => TgButtonKind::Url,
        T::Buy => TgButtonKind::Buy,
        T::WebView(_) => TgButtonKind::WebApp,
        T::SwitchInline(_) => TgButtonKind::SwitchInline,
        _ => TgButtonKind::Other,
    };
    button(found.text, kind)
}

/// A button of the keyboard below the chat.
fn reply_button(found: tl::enums::KeyboardButton) -> TgButton {
    use tl::enums::ButtonType as T;
    let tl::enums::KeyboardButton::Button(found) = found;
    let kind = match found.r#type {
        T::RequestPhone => TgButtonKind::Phone,
        T::SimpleWebView(_) => TgButtonKind::WebApp,
        _ => TgButtonKind::Other,
    };
    button(found.text, kind)
}

fn rows(markup: Option<tl::enums::ReplyMarkup>) -> Vec<Vec<TgButton>> {
    use tl::enums::ReplyMarkup as M;
    match markup {
        Some(M::ReplyInlineMarkup(markup)) => markup
            .rows
            .into_iter()
            .map(|row| {
                let tl::enums::KeyboardInlineButtonRow::Row(row) = row;
                row.buttons.into_iter().map(inline_button).collect()
            })
            .collect(),
        Some(M::ReplyKeyboardMarkup(markup)) => markup
            .rows
            .into_iter()
            .map(|row| {
                let tl::enums::KeyboardButtonRow::Row(row) = row;
                row.buttons.into_iter().map(reply_button).collect()
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Of the chat with `bot`; `None` for a service message, an empty one and one
/// of another chat.
fn message(rules: &Rules, bot: &TgBot, found: tl::enums::Message) -> Option<TgBotMessage> {
    let file = convert::file(rules, &Facts::default(), &found);
    let tl::enums::Message::Message(m) = found else {
        return None;
    };
    if !matches!(&m.peer_id, tl::enums::Peer::User(p) if p.user_id == bot.id) {
        return None;
    }
    Some(TgBotMessage {
        id: m.id,
        from_bot: !m.out,
        text: m.message,
        date: m.date,
        edit_date: m.edit_date,
        file,
        buttons: rows(m.reply_markup),
    })
}

/// The text a result puts in the chat, where it is one.
fn sent_text(message: tl::enums::BotInlineMessage) -> Option<String> {
    use tl::enums::BotInlineMessage as M;
    match message {
        M::Text(m) => Some(m.message),
        M::MediaAuto(m) => Some(m.message),
        M::MediaWebPage(m) => Some(m.message),
        _ => None,
    }
    .filter(|text| !text.is_empty())
}

fn inline_result(found: tl::enums::BotInlineResult) -> TgInlineResult {
    use tl::enums::BotInlineResult as R;
    match found {
        R::Result(r) => TgInlineResult {
            id: r.id,
            title: r.title,
            description: r.description,
            text: sent_text(r.send_message),
            photo: r.thumb.map(|thumb| match thumb {
                tl::enums::WebDocument::Document(d) => d.url,
                tl::enums::WebDocument::NoProxy(d) => d.url,
            }),
        },
        // Its picture is a file of Telegram's, not a link.
        R::BotInlineMediaResult(r) => TgInlineResult {
            id: r.id,
            title: r.title,
            description: r.description,
            text: sent_text(r.send_message),
            photo: None,
        },
    }
}

/// The id and date of the message sent under `random_id`.
fn sent(answer: tl::enums::Updates, random_id: i64) -> Option<TgSent> {
    use tl::enums::Updates as U;
    let (updates, date) = match answer {
        U::UpdateShortSentMessage(m) => {
            return Some(TgSent {
                message: m.id,
                date: m.date,
            })
        }
        U::Updates(u) => (u.updates, u.date),
        U::Combined(u) => (u.updates, u.date),
        _ => return None,
    };
    updates.into_iter().find_map(|update| match update {
        tl::enums::Update::MessageId(u) if u.random_id == random_id => Some(TgSent {
            message: u.id,
            date,
        }),
        _ => None,
    })
}

impl Client {
    /// A bot session talks to no bot.
    fn account_only(&self) -> Result<(), Failure> {
        if self.signed_in()?.connection.kind() != Kind::Account {
            return Err(TgError::NotAllowed.into());
        }
        Ok(())
    }

    /// A bot found on this connection, by its id; `ChatUnknown` before
    /// [`find_bot`](Self::find_bot) or [`open_bot`](Self::open_bot).
    pub fn bot(&self, id: i64) -> Result<TgBot, Failure> {
        locked(&self.bots)
            .get(&id)
            .cloned()
            .ok_or(Failure::of(FailureKind::ChatUnknown))
    }

    /// `NotFound` unless `username` is that of a bot, and for one Telegram marks
    /// as support.
    pub async fn find_bot(&self, username: &str) -> Result<TgBot, Failure> {
        self.run(async {
            self.account_only()?;
            let not_found = || Failure::of(FailureKind::NotFound);
            if username.is_empty() {
                return Err(not_found());
            }
            let request = f::contacts::ResolveUsername {
                username: username.to_owned(),
                referer: None,
            };
            let tl::enums::contacts::ResolvedPeer::Peer(found) = match self.invoke(&request).await {
                Err(TgError::Rpc { name, .. })
                    if name == "USERNAME_NOT_OCCUPIED" || name == "USERNAME_INVALID" =>
                {
                    return Err(not_found())
                }
                answer => answer.map_err(|error| Failure::from(error).shared())?,
            };
            let tl::enums::Peer::User(peer) = found.peer else {
                return Err(not_found());
            };
            let user = found
                .users
                .into_iter()
                .find_map(|user| match user {
                    tl::enums::User::User(user) if user.id == peer.user_id => Some(user),
                    _ => None,
                })
                .ok_or(TgError::Protocol)?;
            self.confirm(user).await
        })
        .await
    }

    /// A bot kept from an earlier connection, by its id and
    /// [`access_hash`](TgBot::access_hash), without asking for its username.
    /// `ChatUnknown` when Telegram no longer takes the hash: find it by name
    /// again. `NotFound` unless it is a bot, as `find_bot`.
    pub async fn open_bot(&self, id: i64, access_hash: i64) -> Result<TgBot, Failure> {
        self.run(async {
            self.account_only()?;
            let stale = || Failure::of(FailureKind::ChatUnknown);
            let request = f::users::GetUsers {
                id: vec![tl::types::InputUser {
                    user_id: id,
                    access_hash,
                }
                .into()],
            };
            let users = match self.invoke(&request).await {
                Err(TgError::Rpc { code: 400, .. }) => return Err(stale()),
                answer => answer.map_err(|error| Failure::from(error).shared())?,
            };
            let mut user = users
                .into_iter()
                .find_map(|user| match user {
                    tl::enums::User::User(user) if user.id == id => Some(user),
                    _ => None,
                })
                .ok_or_else(stale)?;
            // The one Telegram has just taken.
            user.access_hash = Some(access_hash);
            self.confirm(user).await
        })
        .await
    }

    /// Takes `user` as a bot that may be talked to on this connection.
    async fn confirm(&self, user: tl::types::User) -> Result<TgBot, Failure> {
        let not_found = || Failure::of(FailureKind::NotFound);
        // Telegram's support staff are not to be automated.
        if !user.bot || user.support {
            return Err(not_found());
        }
        let rules = self.rules(user.restriction_reason.is_some()).await?;
        if rules.restriction(&user.restriction_reason).is_some() {
            return Err(not_found());
        }
        let access_hash = user.access_hash.ok_or(TgError::Protocol)?;
        let user = convert::user(user);
        let bot = TgBot {
            id: user.id,
            access_hash,
            name: user.name,
            username: user.username,
        };
        locked(&self.bots).insert(bot.id, bot.clone());
        Ok(bot)
    }

    async fn bot_page(
        &self,
        bot: &TgBot,
        found: Messages,
    ) -> Result<impl Iterator<Item = TgBotMessage>, Failure> {
        let rules = self
            .rules(convert::has_restriction(&[], &found.messages))
            .await?;
        let bot = bot.clone();
        Ok(found
            .messages
            .into_iter()
            .filter_map(move |m| message(&rules, &bot, m)))
    }

    /// The messages of the chat from `after` on, itself included, newest
    /// first, as they are now: an edited one has its `edit_date`. Reads back as
    /// far as `after`, 100 a request and 5 requests at most: true says that cut
    /// the answer short of it. An `after` of 0 reads the newest 100 only.
    pub async fn bot_messages(
        &self,
        bot: &TgBot,
        after: i32,
    ) -> Result<(Vec<TgBotMessage>, bool), Failure> {
        self.run(async {
            self.account_only()?;
            let mut messages = Vec::new();
            let mut offset_id = 0;
            for _ in 0..PAGES {
                let request = f::messages::GetHistory {
                    peer: peer(bot),
                    offset_id,
                    offset_date: 0,
                    add_offset: 0,
                    limit: MOST,
                    max_id: 0,
                    // Only newer ids than this one.
                    min_id: after.saturating_sub(1).max(0),
                    hash: 0,
                };
                let found = opened(self.invoke(&request).await?)?;
                // Telegram cuts to `limit` before it applies `min_id`, and a
                // message left out here still takes its place in the page.
                let full = found.messages.len() >= MOST as usize;
                offset_id = found.messages.iter().map(id_of).min().unwrap_or(0);
                let page = self.bot_page(bot, found).await?;
                messages.extend(page.filter(|m| m.id >= after));
                if after <= 0 || !full || offset_id <= after {
                    return Ok((messages, false));
                }
            }
            Ok((messages, true))
        })
        .await
    }

    /// `None` when the message is gone, or is not one of this bot's chat.
    pub async fn bot_message(&self, bot: &TgBot, id: i32) -> Result<Option<TgBotMessage>, Failure> {
        self.run(async {
            self.account_only()?;
            let request = f::messages::GetMessages {
                id: vec![tl::types::InputMessageId { id }.into()],
            };
            let found = opened(self.invoke(&request).await?)?;
            // An answer that leaves the message out does not say it is gone.
            if !found.messages.iter().any(|m| id_of(m) == id) {
                return Err(TgError::Protocol.into());
            }
            let mut page = self.bot_page(bot, found).await?;
            Ok(page.find(|m| m.id == id))
        })
        .await
    }

    /// One page of the bot's inline results, `offset` empty for the first.
    /// `None` when the bot did not answer.
    pub async fn ask_inline(
        &self,
        bot: &TgBot,
        text: &str,
        offset: &str,
    ) -> Result<Option<TgInlinePage>, Failure> {
        self.run(async {
            self.account_only()?;
            let request = f::messages::GetInlineBotResults {
                bot: tl::types::InputUser {
                    user_id: bot.id,
                    access_hash: bot.access_hash,
                }
                .into(),
                peer: peer(bot),
                geo_point: None,
                query: text.to_owned(),
                offset: offset.to_owned(),
            };
            let tl::enums::messages::BotResults::Results(found) = match self.invoke(&request).await
            {
                Err(error) if silent(&error) => return Ok(None),
                answer => answer.map_err(refusal)?,
            };
            Ok(Some(TgInlinePage {
                results: found.results.into_iter().map(inline_result).collect(),
                next: found.next_offset.filter(|next| !next.is_empty()),
            }))
        })
        .await
    }

    /// Sends `text` to the bot, once.
    pub async fn send_text(&self, bot: &TgBot, text: &str) -> Result<TgSent, Failure> {
        self.run(async {
            self.account_only()?;
            // Tells this message from others: the clock is enough for one account.
            let random_id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as i64);
            let request = f::messages::SendMessage {
                no_webpage: false,
                silent: false,
                background: false,
                clear_draft: false,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                allow_paid_floodskip: false,
                peer: peer(bot),
                reply_to: None,
                message: text.to_owned(),
                random_id,
                reply_markup: None,
                entities: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_stars: None,
                suggested_post: None,
                rich_message: None,
            };
            let answer = self.invoke(&request).await.map_err(refusal)?;
            Ok(sent(answer, random_id).ok_or(TgError::Protocol)?)
        })
        .await
    }

    /// Presses the callback button with `data` under `message`, once, and
    /// returns what the bot shows for it. `None` when it shows nothing, or did
    /// not answer: it often acts all the same.
    pub async fn press(
        &self,
        bot: &TgBot,
        message: i32,
        data: &[u8],
    ) -> Result<Option<String>, Failure> {
        self.run(async {
            self.account_only()?;
            let request = f::messages::GetBotCallbackAnswer {
                game: false,
                peer: peer(bot),
                msg_id: message,
                data: Some(data.to_vec()),
                password: None,
            };
            let tl::enums::messages::BotCallbackAnswer::Answer(found) =
                match self.invoke(&request).await {
                    Err(error) if silent(&error) => return Ok(None),
                    answer => answer.map_err(refusal)?,
                };
            Ok(found.message.filter(|text| !text.is_empty()))
        })
        .await
    }
}
