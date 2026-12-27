//! What a bot does: sign in, find the channels it was added to, read messages
//! and files.

use std::collections::BTreeMap;
use std::fmt;

use grammers_session::Session;
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use crate::connection::{Connection, Limits};
use crate::download::FileSource;
use crate::error::TgError;
use crate::links;
use crate::session::{SessionError, TgSession};
use crate::walk::{Answer, Chat, Song, SongKind};

/// Zeroes a secret before its memory is freed.
pub fn wipe(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

/// Something that signs in on its home datacenter.
#[allow(async_fn_in_trait)]
pub trait Home {
    async fn attempt(&mut self) -> Result<i64, TgError>;
    async fn move_to(&mut self, dc: i32) -> Result<(), TgError>;
}

/// Signs in, moving to the datacenter the server names at most once.
pub async fn follow_home(home: &mut impl Home) -> Result<i64, TgError> {
    match home.attempt().await {
        Err(TgError::Migrate { dc }) => {
            home.move_to(dc).await?;
            home.attempt().await
        }
        result => result,
    }
}

struct BotSignIn<'a, F> {
    open: F,
    connection: Option<Connection>,
    api_id: i32,
    limits: Limits,
    request: &'a f::auth::ImportBotAuthorization,
}

impl<F: FnMut() -> Result<TgSession, SessionError>> Home for BotSignIn<'_, F> {
    async fn attempt(&mut self) -> Result<i64, TgError> {
        let connection = self.connection.as_ref().ok_or(TgError::Closed)?;
        match connection.invoke(None, self.request).await? {
            tl::enums::auth::Authorization::Authorization(done) => Ok(match done.user {
                tl::enums::User::User(user) => user.id,
                tl::enums::User::Empty(user) => user.id,
            }),
            tl::enums::auth::Authorization::SignUpRequired(_) => Err(TgError::Protocol),
        }
    }

    async fn move_to(&mut self, dc: i32) -> Result<(), TgError> {
        // The old pool is gone, and with it the file lock, before the next one.
        if let Some(old) = self.connection.take() {
            old.close().await;
        }
        let session = (self.open)().map_err(|_| TgError::SessionStore)?;
        session
            .set_home_dc_id(dc)
            .await
            .map_err(|_| TgError::SessionStore)?;
        self.connection = Some(Connection::new(session, self.api_id, self.limits));
        Ok(())
    }
}

/// `<digits>:<30 or more letters, digits, _ or ->`, as BotFather hands it out.
pub fn is_bot_token(token: &str) -> bool {
    token.split_once(':').is_some_and(|(id, key)| {
        !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_digit())
            && key.len() >= 30
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// Signs a bot in with its token. The token is not kept, the session is.
///
/// shortcut: the serialized request inside the network library is not zeroed;
/// only a library change could do that.
pub async fn sign_in(
    mut open: impl FnMut() -> Result<TgSession, SessionError>,
    api_id: i32,
    mut api_hash: String,
    mut token: String,
    limits: Limits,
) -> Result<(Connection, i64), TgError> {
    if !is_bot_token(&token) {
        wipe(&mut token);
        wipe(&mut api_hash);
        return Err(TgError::BadToken);
    }
    let session = open().map_err(|_| TgError::SessionStore)?;
    let new = session.is_new();
    let mut request = f::auth::ImportBotAuthorization {
        flags: 0,
        api_id,
        api_hash: std::mem::take(&mut api_hash),
        bot_auth_token: std::mem::take(&mut token),
    };
    let mut bot = BotSignIn {
        open,
        connection: Some(Connection::new(session, api_id, limits)),
        api_id,
        limits,
        request: &request,
    };
    let result = follow_home(&mut bot).await;
    let connection = bot.connection.take();
    let mut open = bot.open;
    wipe(&mut request.bot_auth_token);
    wipe(&mut request.api_hash);
    match result {
        Ok(id) => Ok((connection.ok_or(TgError::Closed)?, id)),
        Err(error) => {
            // Returning with the socket still open would let a retry add a second.
            if let Some(connection) = connection {
                connection.close().await;
            }
            // Connecting saved a key already; one that signed in before stays.
            if new {
                if let Ok(session) = open() {
                    session.delete().map_err(|_| TgError::SessionStore)?;
                }
            }
            Err(error)
        }
    }
}

/// The signed in bot: its id and username.
pub async fn me(connection: &Connection) -> Result<(i64, Option<String>), TgError> {
    let request = f::users::GetUsers {
        id: vec![tl::enums::InputUser::UserSelf],
    };
    match connection.invoke(None, &request).await?.into_iter().next() {
        Some(tl::enums::User::User(user)) => Ok((user.id, user.username)),
        _ => Err(TgError::Protocol),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    pub id: i64,
    pub access_hash: i64,
}

/// Which channel, and the hash that opens it, stay out of logs.
impl fmt::Debug for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Channel")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The bot is not a member, even if it could read the channel.
    NotMember,
    /// A basic group: its messages have no ids of their own.
    Group,
    NotAChannel,
}

pub struct Joined {
    pub channel: Channel,
    pub title: String,
    pub group: bool,
    pub forum: bool,
    pub restriction: Option<Vec<tl::enums::RestrictionReason>>,
    /// Names of the admin rights the bot holds.
    pub rights: Vec<&'static str>,
}

impl fmt::Debug for Joined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Joined")
            .field("group", &self.group)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

fn rights(rights: Option<tl::enums::ChatAdminRights>) -> Vec<&'static str> {
    let Some(tl::enums::ChatAdminRights::Rights(r)) = rights else {
        return Vec::new();
    };
    [
        ("manage_chat", r.other),
        ("change_info", r.change_info),
        ("post_messages", r.post_messages),
        ("edit_messages", r.edit_messages),
        ("delete_messages", r.delete_messages),
        ("ban_users", r.ban_users),
        ("invite_users", r.invite_users),
        ("pin_messages", r.pin_messages),
        ("add_admins", r.add_admins),
        ("manage_call", r.manage_call),
    ]
    .into_iter()
    .filter_map(|(name, held)| held.then_some(name))
    .collect()
}

/// Accepts a channel or supergroup the bot belongs to: both answer to the same
/// methods, and people call both a channel.
pub fn accept(chats: Vec<tl::enums::Chat>, id: i64) -> Result<Result<Joined, Refused>, TgError> {
    for chat in chats {
        match chat {
            tl::enums::Chat::Channel(c) if c.id == id => {
                if c.left {
                    return Ok(Err(Refused::NotMember));
                }
                return Ok(Ok(Joined {
                    channel: Channel {
                        id,
                        access_hash: c.access_hash.unwrap_or(0),
                    },
                    title: c.title,
                    group: !c.broadcast,
                    forum: c.forum,
                    restriction: c.restriction_reason,
                    rights: rights(c.admin_rights),
                }));
            }
            tl::enums::Chat::ChannelForbidden(c) if c.id == id => {
                return Ok(Err(Refused::NotMember))
            }
            _ => {}
        }
    }
    Err(TgError::Protocol)
}

/// Asks about a channel the bot knows by id.
pub async fn channel(
    connection: &Connection,
    channel: Channel,
) -> Result<Result<Joined, Refused>, TgError> {
    let request = f::channels::GetChannels {
        id: vec![input(channel)],
    };
    membership(connection.invoke(None, &request).await, channel.id)
}

/// What the answer to `getChannels` says. A bot has no access hash of its own
/// for a private channel, so either refusal of the channel means it was never
/// added there.
pub fn membership(
    answer: Result<tl::enums::messages::Chats, TgError>,
    id: i64,
) -> Result<Result<Joined, Refused>, TgError> {
    match answer {
        Ok(tl::enums::messages::Chats::Chats(found)) => accept(found.chats, id),
        Ok(tl::enums::messages::Chats::Slice(found)) => accept(found.chats, id),
        Err(TgError::NotFound | TgError::PeerInvalid) => Ok(Err(Refused::NotMember)),
        Err(error) => Err(error),
    }
}

/// The channel a link points into.
pub async fn resolve(
    connection: &Connection,
    chat: &links::Chat,
) -> Result<Result<Joined, Refused>, TgError> {
    match chat {
        // Bots use a zero access hash when they have none.
        links::Chat::Id(id) => {
            let known = Channel {
                id: *id,
                access_hash: 0,
            };
            channel(connection, known).await
        }
        links::Chat::Username(name) => {
            let request = f::contacts::ResolveUsername {
                username: name.clone(),
                referer: None,
            };
            let tl::enums::contacts::ResolvedPeer::Peer(found) =
                connection.invoke(None, &request).await?;
            match found.peer {
                tl::enums::Peer::Channel(peer) => accept(found.chats, peer.channel_id),
                tl::enums::Peer::Chat(_) => Ok(Err(Refused::Group)),
                tl::enums::Peer::User(_) => Ok(Err(Refused::NotAChannel)),
            }
        }
    }
}

pub fn input(channel: Channel) -> tl::enums::InputChannel {
    tl::types::InputChannel {
        channel_id: channel.id,
        access_hash: channel.access_hash,
    }
    .into()
}

/// The forum topic every supergroup forum has.
pub const GENERAL_TOPIC: i32 = 1;

/// The forum topic a message is in.
pub fn topic(message: &tl::enums::Message) -> i32 {
    let tl::enums::Message::Message(message) = message else {
        return GENERAL_TOPIC;
    };
    match &message.reply_to {
        Some(tl::enums::MessageReplyHeader::Header(h)) if h.forum_topic => h
            .reply_to_top_id
            .or(h.reply_to_msg_id)
            .unwrap_or(GENERAL_TOPIC),
        _ => GENERAL_TOPIC,
    }
}

/// The titles of the topics the server still knows, by topic id.
pub async fn topic_titles(
    connection: &Connection,
    channel: Channel,
    topics: Vec<i32>,
) -> Result<BTreeMap<i32, String>, TgError> {
    let peer = tl::types::InputPeerChannel {
        channel_id: channel.id,
        access_hash: channel.access_hash,
    };
    let request = f::messages::GetForumTopicsById {
        peer: peer.into(),
        topics,
    };
    let tl::enums::messages::ForumTopics::Topics(found) = connection.invoke(None, &request).await?;
    Ok(found
        .topics
        .into_iter()
        .filter_map(|topic| match topic {
            tl::enums::ForumTopic::Topic(topic) => Some((topic.id, topic.title)),
            tl::enums::ForumTopic::Deleted(_) => None,
        })
        .collect())
}

/// Where messages are read from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Channel(Channel),
    /// The private chat with this user.
    Owner(i64),
    /// A basic group of an account.
    Group(i64),
}

impl Source {
    /// Set where message ids are shared with other chats: only this one counts.
    pub fn only(self) -> Option<tl::enums::Peer> {
        match self {
            Self::Channel(_) => None,
            Self::Owner(user_id) => Some(tl::types::PeerUser { user_id }.into()),
            Self::Group(chat_id) => Some(tl::types::PeerChat { chat_id }.into()),
        }
    }
}

/// The owner's id stays out of logs.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Channel(_) => "Channel",
            Self::Owner(_) => "Owner",
            Self::Group(_) => "Group",
        })
    }
}

pub async fn messages(
    connection: &Connection,
    source: Source,
    ids: &[i32],
) -> Result<Vec<tl::enums::Message>, TgError> {
    let id = ids
        .iter()
        .map(|&id| tl::types::InputMessageId { id }.into())
        .collect();
    let answer = match source {
        Source::Channel(channel) => {
            let request = f::channels::GetMessages {
                channel: input(channel),
                id,
            };
            connection.invoke(None, &request).await?
        }
        Source::Owner(_) | Source::Group(_) => {
            connection
                .invoke(None, &f::messages::GetMessages { id })
                .await?
        }
    };
    use tl::enums::messages::Messages;
    Ok(match answer {
        Messages::Messages(found) => found.messages,
        Messages::Slice(found) => found.messages,
        Messages::ChannelMessages(found) => found.messages,
        Messages::NotModified(_) => return Err(TgError::Protocol),
    })
}

const FORMATS: [&str; 10] = [
    "mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "aiff", "wma", "ape",
];

/// An extension safe to show: it is cut from the file name, so anything that is
/// not a known format may be part of a title.
pub fn format_label(extension: &str) -> &str {
    if FORMATS.contains(&extension) {
        extension
    } else {
        "other"
    }
}

/// The audio file of a message, if it is one to list: not voice, not self-destructing.
pub fn song(message: &tl::enums::Message) -> Option<(Song, &tl::types::Document)> {
    let tl::enums::Message::Message(message) = message else {
        return None;
    };
    let Some(tl::enums::MessageMedia::Document(media)) = &message.media else {
        return None;
    };
    let Some(tl::enums::Document::Document(document)) = &media.document else {
        return None;
    };
    if media.voice || media.ttl_seconds.is_some() {
        return None;
    }
    let (mut name, mut title, mut music) = ("", "", false);
    for attribute in &document.attributes {
        match attribute {
            tl::enums::DocumentAttribute::Audio(audio) if audio.voice => return None,
            tl::enums::DocumentAttribute::Audio(audio) => {
                music = true;
                title = audio.title.as_deref().unwrap_or_default();
            }
            tl::enums::DocumentAttribute::Filename(file) => name = &file.file_name,
            _ => {}
        }
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .filter(|e| e.len() <= 5 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default();
    let audio_file =
        document.mime_type.starts_with("audio/") || FORMATS.contains(&extension.as_str());
    let kind = if music {
        SongKind::Music
    } else if audio_file {
        SongKind::File
    } else {
        return None;
    };
    let song = Song {
        id: message.id,
        kind,
        size: u64::try_from(document.size).unwrap_or(0),
        extension,
        name: if name.is_empty() { title } else { name }.into(),
    };
    Some((song, document))
}

/// What one message says to a walk. `only` is [`Source::only`].
pub fn answer(message: &tl::enums::Message, only: Option<&tl::enums::Peer>) -> (i32, Answer) {
    use tl::enums::Message;
    let (id, peer) = match message {
        Message::Empty(m) => {
            let with_chat = m.peer_id.is_some();
            return (m.id, Answer::Empty { with_chat });
        }
        Message::Service(m) => (m.id, &m.peer_id),
        Message::Message(m) => (m.id, &m.peer_id),
    };
    let foreign = only.is_some_and(|only| only != peer);
    let answer = if foreign {
        Answer::Foreign
    } else {
        song(message).map_or(Answer::Other, |(song, _)| Answer::Song(song))
    };
    (id, answer)
}

pub struct BotChat<'a> {
    pub connection: &'a Connection,
    pub source: Source,
}

impl Chat for BotChat<'_> {
    async fn ask(&mut self, ids: &[i32]) -> Result<Vec<(i32, Answer)>, TgError> {
        let only = self.source.only();
        let found = messages(self.connection, self.source, ids).await?;
        Ok(found.iter().map(|m| answer(m, only.as_ref())).collect())
    }
}

/// The user and message id of `/start <code>` sent to the bot, if it is there.
pub fn start_owner(messages: &[tl::enums::Message], code: &str) -> Option<(i64, i32)> {
    let wanted = format!("/start {code}");
    messages.iter().find_map(|message| match message {
        tl::enums::Message::Message(m) if !m.out && m.message == wanted => match &m.peer_id {
            tl::enums::Peer::User(user) => Some((user.user_id, m.id)),
            _ => None,
        },
        _ => None,
    })
}

/// The file of one message, read with `upload.getFile`.
pub struct BotFile<'a> {
    connection: &'a Connection,
    source: Source,
    message: i32,
    document: tl::types::Document,
}

impl<'a> BotFile<'a> {
    pub async fn open(
        connection: &'a Connection,
        source: Source,
        message: i32,
    ) -> Result<(Song, BotFile<'a>), TgError> {
        let (song, document) = read(connection, source, message).await?;
        let file = BotFile {
            connection,
            source,
            message,
            document,
        };
        Ok((song, file))
    }

    /// The file of a message the caller has just read, without reading it again.
    pub fn of(
        connection: &'a Connection,
        source: Source,
        message: &tl::enums::Message,
    ) -> Option<(Song, BotFile<'a>)> {
        let (song, document) = song(message)?;
        let file = BotFile {
            connection,
            source,
            message: song.id,
            document: document.clone(),
        };
        Some((song, file))
    }

    pub fn dc(&self) -> i32 {
        self.document.dc_id
    }

    /// Damages the file reference, so that a probe can watch it being replaced.
    pub fn spoil_reference(&mut self) {
        for byte in &mut self.document.file_reference {
            *byte ^= 0xff;
        }
    }
}

/// A fresh file reference must name the file already partly served.
pub fn same_file(id: i64, fresh: tl::types::Document) -> Result<tl::types::Document, TgError> {
    if fresh.id == id {
        Ok(fresh)
    } else {
        Err(TgError::FileChanged)
    }
}

async fn read(
    connection: &Connection,
    source: Source,
    message: i32,
) -> Result<(Song, tl::types::Document), TgError> {
    let found = messages(connection, source, &[message]).await?;
    let only = source.only();
    found
        .iter()
        .filter(|m| {
            let (id, answer) = answer(m, only.as_ref());
            id == message && matches!(answer, Answer::Song(_))
        })
        .find_map(|m| song(m).map(|(song, document)| (song, document.clone())))
        .ok_or(TgError::NotFound)
}

impl FileSource for BotFile<'_> {
    async fn get(
        &mut self,
        dc: Option<i32>,
        offset: u64,
        limit: u64,
    ) -> Result<tl::enums::upload::File, TgError> {
        let location = tl::types::InputDocumentFileLocation {
            id: self.document.id,
            access_hash: self.document.access_hash,
            file_reference: self.document.file_reference.clone(),
            thumb_size: String::new(),
        };
        let request = f::upload::GetFile {
            precise: true,
            cdn_supported: false,
            location: location.into(),
            offset: i64::try_from(offset).map_err(|_| TgError::Protocol)?,
            limit: i32::try_from(limit).map_err(|_| TgError::Protocol)?,
        };
        self.connection.invoke(dc, &request).await
    }

    async fn refresh(&mut self) -> Result<(), TgError> {
        let (_, fresh) = read(self.connection, self.source, self.message).await?;
        self.document = same_file(self.document.id, fresh)?;
        Ok(())
    }

    async fn authorize(&mut self, dc: i32) -> Result<(), TgError> {
        let export = f::auth::ExportAuthorization { dc_id: dc };
        let tl::enums::auth::ExportedAuthorization::Authorization(exported) =
            self.connection.invoke(None, &export).await?;
        let import = f::auth::ImportAuthorization {
            id: exported.id,
            bytes: exported.bytes,
        };
        self.connection.invoke(Some(dc), &import).await?;
        Ok(())
    }
}
