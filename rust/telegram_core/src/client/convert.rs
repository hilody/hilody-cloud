//! From the network library's types to the client's.

use grammers_tl_types as tl;

use super::types::{ChatId, ChatKind, Handle, TgChat, TgFile, TgUser, Thumb};

pub fn user(user: tl::types::User) -> TgUser {
    let name = [user.first_name, user.last_name]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    TgUser {
        id: user.id,
        name,
        username: user.username,
    }
}

pub fn chat_id(peer: &tl::enums::Peer) -> ChatId {
    let (kind, id) = match peer {
        tl::enums::Peer::User(p) => (ChatKind::User, p.user_id),
        tl::enums::Peer::Chat(p) => (ChatKind::Group, p.chat_id),
        tl::enums::Peer::Channel(p) => (ChatKind::Channel, p.channel_id),
    };
    ChatId { kind, id }
}

/// What of a restriction applies here.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// Platforms named by the server's configuration, on top of our own.
    pub platforms: Vec<String>,
    pub ignored: Vec<String>,
}

const PLATFORM: &str = if cfg!(target_os = "android") {
    "android"
} else if cfg!(target_os = "ios") {
    "ios"
} else {
    "all"
};

impl Rules {
    /// The text of the first restriction that applies.
    pub fn restriction(
        &self,
        reasons: &Option<Vec<tl::enums::RestrictionReason>>,
    ) -> Option<String> {
        reasons.iter().flatten().find_map(|reason| {
            let tl::enums::RestrictionReason::Reason(r) = reason;
            let here = r.platform.split('-').any(|platform| {
                platform == "all"
                    || platform == PLATFORM
                    || self.platforms.iter().any(|p| p == platform)
            });
            (here && !self.ignored.contains(&r.reason)).then(|| r.text.clone())
        })
    }
}

/// What the chats of an answer say about one of them.
#[derive(Debug, Default)]
pub struct Facts {
    pub restriction: Option<String>,
    pub no_forwards: bool,
    /// Forbidden to us, or a basic group we are no longer in.
    pub gone: bool,
    /// A channel we are not a member of.
    pub left: bool,
}

pub fn facts(rules: &Rules, chats: &[tl::enums::Chat], wanted: ChatId) -> Facts {
    use tl::enums::Chat;
    let mut facts = Facts::default();
    for chat in chats {
        match (chat, wanted.kind) {
            (Chat::Channel(c), ChatKind::Channel) if c.id == wanted.id => {
                facts.restriction = rules.restriction(&c.restriction_reason);
                facts.no_forwards = c.noforwards;
                facts.left = c.left;
            }
            (Chat::Chat(c), ChatKind::Group) if c.id == wanted.id => {
                facts.no_forwards = c.noforwards;
                facts.gone = c.left;
            }
            (Chat::ChannelForbidden(c), ChatKind::Channel) if c.id == wanted.id => {
                facts.gone = true;
            }
            (Chat::Forbidden(c), ChatKind::Group) if c.id == wanted.id => facts.gone = true,
            _ => {}
        }
    }
    facts
}

pub fn has_restriction(chats: &[tl::enums::Chat], messages: &[tl::enums::Message]) -> bool {
    chats.iter().any(|chat| {
        matches!(chat, tl::enums::Chat::Channel(c) if c.restriction_reason.is_some())
    }) || messages.iter().any(|message| {
        matches!(message, tl::enums::Message::Message(m) if m.restriction_reason.is_some())
    })
}

/// A channel or supergroup we can see.
pub fn channel(rules: &Rules, c: &tl::types::Channel) -> TgChat {
    TgChat {
        id: ChatId {
            kind: ChatKind::Channel,
            id: c.id,
        },
        title: c.title.clone(),
        forum: c.forum,
        access_hash: c.access_hash.unwrap_or(0),
        restriction: rules.restriction(&c.restriction_reason),
        supergroup: !c.broadcast,
        bot: false,
    }
}

/// The size of a photo or preview that the server can be asked for.
fn stored(size: &tl::enums::PhotoSize) -> Option<(&str, u64)> {
    use tl::enums::PhotoSize;
    match size {
        PhotoSize::Size(s) => Some((&s.r#type, u64::try_from(s.size).ok()?)),
        PhotoSize::Progressive(s) => Some((&s.r#type, u64::try_from(*s.sizes.last()?).ok()?)),
        _ => None,
    }
}

/// The largest one.
fn preview(sizes: &[tl::enums::PhotoSize]) -> Option<Thumb> {
    sizes
        .iter()
        .filter_map(stored)
        .max_by_key(|&(_, size)| size)
        .map(|(size_type, size)| Thumb::Stored {
            size_type: size_type.to_owned(),
            size,
        })
        .or_else(|| {
            sizes.iter().find_map(|size| match size {
                tl::enums::PhotoSize::PhotoCachedSize(s) => Some(Thumb::Bytes(s.bytes.clone())),
                _ => None,
            })
        })
}

/// A file with nothing but what reads its bytes.
pub fn bare(chat: ChatId, document: &tl::types::Document) -> TgFile {
    TgFile {
        chat,
        message: 0,
        document_id: document.id,
        size: document.size,
        mime_type: document.mime_type.clone(),
        restricted: false,
        no_forwards: false,
        ttl_period: false,
        ttl_seconds: false,
        name: None,
        title: None,
        performer: None,
        duration: None,
        date: None,
        music: false,
        voice: false,
        topic: crate::bot::GENERAL_TOPIC,
        handle: Handle {
            dc: document.dc_id,
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
            photo: false,
            size_type: String::new(),
            thumb: document.thumbs.as_deref().and_then(preview),
        },
    }
}

pub fn photo(chat: ChatId, photo: &tl::enums::Photo) -> Option<TgFile> {
    let tl::enums::Photo::Photo(photo) = photo else {
        return None;
    };
    let Some(Thumb::Stored { size_type, size }) = preview(&photo.sizes) else {
        return None;
    };
    Some(TgFile {
        chat,
        message: 0,
        document_id: photo.id,
        size: i64::try_from(size).ok()?,
        mime_type: "image/jpeg".into(),
        restricted: false,
        no_forwards: false,
        ttl_period: false,
        ttl_seconds: false,
        name: None,
        title: None,
        performer: None,
        duration: None,
        date: None,
        music: false,
        voice: false,
        topic: crate::bot::GENERAL_TOPIC,
        handle: Handle {
            dc: photo.dc_id,
            id: photo.id,
            access_hash: photo.access_hash,
            file_reference: photo.file_reference.clone(),
            photo: true,
            size_type: size_type.clone(),
            thumb: Some(Thumb::Stored { size_type, size }),
        },
    })
}

/// The document of a message, whatever it is.
pub fn file(rules: &Rules, facts: &Facts, message: &tl::enums::Message) -> Option<TgFile> {
    use tl::enums::{DocumentAttribute, MessageMedia};
    let tl::enums::Message::Message(m) = message else {
        return None;
    };
    let Some(MessageMedia::Document(media)) = &m.media else {
        return None;
    };
    let Some(tl::enums::Document::Document(document)) = &media.document else {
        return None;
    };
    let mut file = TgFile {
        message: m.id,
        restricted: facts.restriction.is_some()
            || rules.restriction(&m.restriction_reason).is_some(),
        no_forwards: facts.no_forwards || m.noforwards,
        ttl_period: m.ttl_period.is_some(),
        ttl_seconds: media.ttl_seconds.is_some(),
        date: Some(m.date),
        voice: media.voice,
        topic: crate::bot::topic(message),
        ..bare(chat_id(&m.peer_id), document)
    };
    for attribute in &document.attributes {
        match attribute {
            DocumentAttribute::Audio(audio) => {
                file.voice |= audio.voice;
                file.music = !audio.voice;
                file.title = audio.title.clone();
                file.performer = audio.performer.clone();
                file.duration = Some(audio.duration);
            }
            DocumentAttribute::Filename(name) => file.name = Some(name.file_name.clone()),
            _ => {}
        }
    }
    file.music &= !file.voice;
    Some(file)
}

/// `help.appConfig`'s two lists about restrictions.
pub fn rules(config: tl::enums::help::AppConfig) -> Rules {
    let tl::enums::help::AppConfig::Config(config) = config else {
        return Rules::default();
    };
    let tl::enums::Jsonvalue::JsonObject(object) = config.config else {
        return Rules::default();
    };
    let mut rules = Rules::default();
    for entry in object.value {
        let tl::enums::JsonobjectValue::JsonObjectValue(entry) = entry;
        let list = match entry.key.as_str() {
            "ignore_restriction_reasons" => &mut rules.ignored,
            "restriction_add_platforms" => &mut rules.platforms,
            _ => continue,
        };
        if let tl::enums::Jsonvalue::JsonArray(array) = entry.value {
            list.extend(array.value.into_iter().filter_map(|value| match value {
                tl::enums::Jsonvalue::JsonString(text) => Some(text.value),
                _ => None,
            }));
        }
    }
    rules
}
