//! An account's answers without a connection, built from the real TL types.

use std::any::Any;
use std::cell::{Cell, RefCell};

use grammers_tl_types::{self as tl, Deserializable, Identifiable, RemoteCall, Serializable};
use telegram_core::chats::{Api, Place, PlaceKind};
use telegram_core::error::TgError;

type Reply<'a> = dyn FnMut(&dyn Any) -> Result<Vec<u8>, TgError> + 'a;

pub struct Fake<'a> {
    reply: RefCell<Box<Reply<'a>>>,
    pub asked: Cell<u32>,
}

impl<'a> Fake<'a> {
    pub fn new(reply: impl FnMut(&dyn Any) -> Result<Vec<u8>, TgError> + 'a) -> Self {
        Self {
            reply: RefCell::new(Box::new(reply)),
            asked: Cell::new(0),
        }
    }
}

impl Api for Fake<'_> {
    async fn call<R>(&self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable + 'static,
    {
        self.asked.set(self.asked.get() + 1);
        let answer = (self.reply.borrow_mut())(request)?;
        R::Return::from_bytes(&answer).map_err(|_| TgError::Protocol)
    }
}

pub fn bytes(answer: impl Serializable) -> Vec<u8> {
    answer.to_bytes()
}

pub fn place(kind: PlaceKind, id: i64) -> Place {
    Place {
        kind,
        id,
        access_hash: 8_642_097_531,
        title: "Secret chat name".into(),
        migrated: false,
        top_message: 0,
    }
}

/// Everything optional is left out: flag words and required fields only.
fn blank<T: Deserializable>(parts: &[&[u8]]) -> T {
    T::from_bytes(&parts.concat()).unwrap()
}

/// `chatPhotoEmpty`.
const NO_PHOTO: [u8; 4] = 0x37c1_011c_u32.to_le_bytes();

fn text(value: &str) -> Vec<u8> {
    value.to_owned().to_bytes()
}

pub fn channel(id: i64, broadcast: bool) -> tl::types::Channel {
    let mut channel: tl::types::Channel = blank(&[
        &[0; 8],
        &id.to_le_bytes(),
        &text("Secret chat name"),
        &NO_PHOTO,
        &[0; 4],
    ]);
    channel.broadcast = broadcast;
    channel.access_hash = Some(id * 10);
    channel
}

pub fn group(id: i64) -> tl::types::Chat {
    blank(&[
        &[0; 4],
        &id.to_le_bytes(),
        &text("Secret group"),
        &NO_PHOTO,
        &[0; 12],
    ])
}

pub fn user(id: i64) -> tl::types::User {
    let mut user: tl::types::User = blank(&[&[0; 8], &id.to_le_bytes()]);
    user.access_hash = Some(id * 10);
    user
}

pub fn channel_peer(channel_id: i64) -> tl::enums::Peer {
    tl::types::PeerChannel { channel_id }.into()
}

pub fn message(id: i32, peer: tl::enums::Peer, date: i32) -> tl::types::Message {
    let mut message: tl::types::Message = blank(&[
        &[0; 8],
        &id.to_le_bytes(),
        // peerUser, replaced below.
        &0x5951_1722_u32.to_le_bytes(),
        &[0; 12],
        &text(""),
    ]);
    message.peer_id = peer;
    message.date = date;
    message
}

pub fn document(mime: &str, attributes: Vec<tl::enums::DocumentAttribute>) -> tl::types::Document {
    tl::types::Document {
        id: 1,
        access_hash: 2,
        file_reference: Vec::new(),
        date: 0,
        mime_type: mime.into(),
        size: 10,
        thumbs: None,
        video_thumbs: None,
        dc_id: 4,
        attributes,
    }
}

pub fn attached(document: tl::types::Document) -> tl::enums::MessageMedia {
    tl::types::MessageMediaDocument {
        nopremium: false,
        spoiler: false,
        video: false,
        round: false,
        voice: false,
        document: Some(document.into()),
        alt_documents: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    }
    .into()
}

/// A message of channel 1 with a song.
pub fn song(id: i32) -> tl::enums::Message {
    let mut message = message(id, channel_peer(1), 0);
    message.media = Some(attached(document("audio/mpeg", Vec::new())));
    message.into()
}

pub fn found(messages: Vec<tl::enums::Message>, count: i32, inexact: bool) -> Vec<u8> {
    bytes(tl::enums::messages::Messages::ChannelMessages(
        tl::types::messages::ChannelMessages {
            inexact,
            pts: 1,
            count,
            offset_id_offset: None,
            messages,
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ))
}
