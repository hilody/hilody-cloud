#![allow(clippy::unwrap_used)]

use grammers_session::Session;
use grammers_tl_types as tl;
use grammers_tl_types::Serializable;
use telegram_core::bot::{
    accept, answer, follow_home, membership, same_file, song, start_owner, BotFile, Channel, Home,
    Refused, Source,
};
use telegram_core::connection::{Connection, Limits};
use telegram_core::download::FileSource;
use telegram_core::error::TgError;
use telegram_core::log::{page, State};
use telegram_core::session::TgSession;
use telegram_core::walk::{Answer, SongKind};
use telegram_core::Env;

mod common;
use common::server::{serve, Act};

/// A plain message from `user` in the private chat with the bot, built from its
/// wire form so that new fields of the layer do not have to be named here.
fn message(id: i32, user: i64, text: &str) -> tl::types::Message {
    use tl::Deserializable;
    let mut bytes = Vec::new();
    // flags, flags2, id
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(id.to_le_bytes());
    // peerUser
    bytes.extend(0x5951_1722u32.to_le_bytes());
    bytes.extend(user.to_le_bytes());
    // date
    bytes.extend(0i32.to_le_bytes());
    bytes.push(text.len() as u8);
    bytes.extend(text.as_bytes());
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    tl::types::Message::from_bytes(&bytes).unwrap()
}

fn with_document(attributes: Vec<tl::enums::DocumentAttribute>, mime: &str) -> tl::enums::Message {
    let document = tl::types::Document {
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
    };
    let mut message = message(7, 100, "");
    message.media = Some(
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
        .into(),
    );
    message.into()
}

fn audio(voice: bool) -> tl::enums::DocumentAttribute {
    tl::types::DocumentAttributeAudio {
        voice,
        duration: 1,
        title: None,
        performer: None,
        waveform: None,
    }
    .into()
}

fn named(name: &str) -> tl::enums::DocumentAttribute {
    tl::types::DocumentAttributeFilename {
        file_name: name.into(),
    }
    .into()
}

#[test]
fn music_and_audio_files_are_told_apart() {
    let kind = |message: &tl::enums::Message| song(message).map(|(song, _)| song.kind);
    let music = with_document(vec![audio(false)], "audio/mpeg");
    assert_eq!(kind(&music), Some(SongKind::Music));
    let file = with_document(vec![named("a.FLAC")], "application/octet-stream");
    assert_eq!(kind(&file), Some(SongKind::File));
    assert_eq!(kind(&with_document(vec![audio(true)], "audio/ogg")), None);
    assert_eq!(
        kind(&with_document(vec![named("a.pdf")], "application/pdf")),
        None
    );
}

#[test]
fn a_stranger_s_message_is_not_the_owner_s() {
    let music = with_document(vec![audio(false)], "audio/mpeg");
    assert!(matches!(
        answer(&music, Source::Owner(100).only().as_ref()).1,
        Answer::Song(_)
    ));
    assert_eq!(
        answer(&music, Source::Owner(101).only().as_ref()),
        (7, Answer::Foreign)
    );
}

#[test]
fn only_the_current_start_code_names_the_owner() {
    let stale = [
        message(1, 5, "/start old").into(),
        message(2, 6, "/start").into(),
        message(3, 7, "/start newer").into(),
    ];
    assert_eq!(start_owner(&stale, "new"), None);
    let mut mine = message(4, 8, "/start new");
    mine.out = true;
    assert_eq!(start_owner(&[mine.clone().into()], "new"), None);
    mine.out = false;
    assert_eq!(start_owner(&[mine.into()], "new"), Some((8, 4)));
}

struct Fake {
    answers: Vec<Result<i64, TgError>>,
    moved: Vec<i32>,
}

impl Home for Fake {
    async fn attempt(&mut self) -> Result<i64, TgError> {
        self.answers.remove(0)
    }

    async fn move_to(&mut self, dc: i32) -> Result<(), TgError> {
        self.moved.push(dc);
        Ok(())
    }
}

#[tokio::test]
async fn sign_in_moves_datacenter_only_once() {
    let migrate = |dc| Err(TgError::Migrate { dc });
    let mut home = Fake {
        answers: vec![migrate(4), Ok(9)],
        moved: Vec::new(),
    };
    assert_eq!(follow_home(&mut home).await, Ok(9));
    assert_eq!(home.moved, [4]);
    let mut home = Fake {
        answers: vec![migrate(4), migrate(5), Ok(9)],
        moved: Vec::new(),
    };
    assert_eq!(follow_home(&mut home).await, migrate(5));
    assert_eq!(home.moved, [4]);
}

/// A channel with these flags and nothing optional.
fn channel(flags: u32) -> tl::enums::Chat {
    use tl::Deserializable;
    let mut bytes = Vec::new();
    bytes.extend(flags.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(7i64.to_le_bytes());
    bytes.extend([1, b't', 0, 0]);
    // chatPhotoEmpty, date
    bytes.extend(0x37c1_011cu32.to_le_bytes());
    bytes.extend(0i32.to_le_bytes());
    tl::enums::Chat::Channel(tl::types::Channel::from_bytes(&bytes).unwrap())
}

#[test]
fn channels_and_supergroups_need_membership() {
    const LEFT: u32 = 1 << 2;
    const BROADCAST: u32 = 1 << 5;
    const MEGAGROUP: u32 = 1 << 8;
    let check = |flags| accept(vec![channel(flags)], 7).unwrap().map(|j| j.group);
    assert_eq!(check(BROADCAST), Ok(false));
    assert_eq!(check(MEGAGROUP), Ok(true));
    assert_eq!(check(BROADCAST | LEFT), Err(Refused::NotMember));
    assert_eq!(check(MEGAGROUP | LEFT), Err(Refused::NotMember));
}

#[test]
fn a_replaced_file_is_not_stitched_onto_the_old_one() {
    let message = with_document(vec![audio(false)], "audio/mpeg");
    let fresh = song(&message).unwrap().1.clone();
    assert!(same_file(fresh.id, fresh.clone()).is_ok());
    let other = same_file(fresh.id + 1, fresh);
    assert_eq!(other.map(drop), Err(TgError::FileChanged));
}

fn difference(last: bool, pts: i32) -> tl::enums::updates::ChannelDifference {
    tl::types::updates::ChannelDifference {
        r#final: last,
        pts,
        timeout: None,
        new_messages: vec![message(1, 5, "a").into()],
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into()
}

#[test]
fn only_a_log_read_to_its_end_is_whole() {
    let state = |last, pts| page(difference(last, pts), 10).state;
    assert_eq!(state(true, 20), State::End);
    assert_eq!(state(false, 20), State::More);
    assert_eq!(state(false, 10), State::Lost);
    let dialog = tl::types::DialogFolder {
        pinned: false,
        folder: tl::types::Folder {
            autofill_new_broadcasts: false,
            autofill_public_groups: false,
            autofill_new_correspondents: false,
            id: 0,
            title: String::new(),
            photo: None,
        }
        .into(),
        peer: tl::types::PeerUser { user_id: 1 }.into(),
        top_message: 0,
        unread_muted_peers_count: 0,
        unread_unmuted_peers_count: 0,
        unread_muted_messages_count: 0,
        unread_unmuted_messages_count: 0,
    };
    let too_long = tl::types::updates::ChannelDifferenceTooLong {
        r#final: true,
        timeout: None,
        dialog: dialog.into(),
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    };
    assert_eq!(page(too_long.into(), 10).state, State::Lost);
}

#[test]
fn later_pages_edit_and_delete_earlier_ones() {
    let mut table = std::collections::BTreeMap::new();
    let mut first = page(difference(false, 2), 1);
    first.added.push(message(2, 5, "b").into());
    first.apply(&mut table);
    let mut answer = difference(true, 3);
    if let tl::enums::updates::ChannelDifference::Difference(d) = &mut answer {
        d.new_messages.clear();
        d.other_updates = vec![
            tl::types::UpdateEditChannelMessage {
                message: message(1, 5, "new").into(),
                pts: 3,
                pts_count: 1,
            }
            .into(),
            tl::types::UpdateDeleteChannelMessages {
                channel_id: 7,
                messages: vec![2],
                pts: 3,
                pts_count: 1,
            }
            .into(),
        ];
    }
    page(answer, 2).apply(&mut table);
    let texts: Vec<_> = table
        .values()
        .map(|m| match m {
            tl::enums::Message::Message(m) => m.message.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(texts, ["new"]);
}

/// The message of user 100 that holds file `id`.
fn holding(id: i64) -> Vec<u8> {
    let mut message = with_document(vec![audio(false)], "audio/mpeg");
    if let tl::enums::Message::Message(m) = &mut message {
        if let Some(tl::enums::MessageMedia::Document(media)) = &mut m.media {
            if let Some(tl::enums::Document::Document(document)) = &mut media.document {
                document.id = id;
            }
        }
    }
    let found: tl::enums::messages::Messages = tl::types::messages::Messages {
        messages: vec![message],
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into();
    found.to_bytes()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_read_again_must_still_hold_the_same_file() {
    let reads = std::sync::atomic::AtomicI64::new(0);
    let address = serve([2; 256], move |_, _| {
        // The same file twice, then another.
        let read = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Act::Answer(holding(if read < 2 { 1 } else { 9 }))
    });
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    let mut dc = session.dc_option(2).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([2; 256]);
    session.set_dc_option(&dc).await.unwrap();
    let connection = Connection::new(session, 1, Limits::default());
    let (_, mut file) = BotFile::open(&connection, Source::Owner(100), 7)
        .await
        .unwrap();
    assert_eq!(file.refresh().await, Ok(()));
    assert_eq!(file.refresh().await, Err(TgError::FileChanged));
}

#[test]
fn debug_output_names_no_chat_and_no_file() {
    let channel = Channel {
        id: 1357924680,
        access_hash: 8642097531,
    };
    let joined = accept(vec![self::channel(0)], 7).unwrap().unwrap();
    let link = telegram_core::links::parse("t.me/secretchannel/5").unwrap();
    let private = telegram_core::links::parse("t.me/c/1357924680/5").unwrap();
    let file = with_document(vec![named("secretname.flac")], "audio/flac");
    let song = song(&file).unwrap().0;
    let owner = Source::Owner(1357924680);
    let text = format!("{channel:?} {owner:?} {joined:?} {link:?} {private:?} {song:?}");
    for secret in ["1357924680", "8642097531", "secret", "flac", "\"t\""] {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
}

#[test]
fn a_channel_the_bot_cannot_open_is_one_it_is_not_in() {
    for error in [TgError::NotFound, TgError::PeerInvalid] {
        let answer = membership(Err(error), 7).unwrap();
        assert_eq!(answer.map(drop), Err(Refused::NotMember));
    }
    let failed = membership(Err(TgError::Timeout), 7);
    assert_eq!(failed.map(drop), Err(TgError::Timeout));
}

#[test]
fn voice_and_self_destructing_files_are_skipped() {
    let change = |edit: fn(&mut tl::types::MessageMediaDocument)| {
        let mut message = with_document(vec![audio(false)], "audio/mpeg");
        if let tl::enums::Message::Message(m) = &mut message {
            if let Some(tl::enums::MessageMedia::Document(media)) = &mut m.media {
                edit(media);
            }
        }
        song(&message).is_some()
    };
    assert!(change(|_| {}));
    assert!(!change(|media| media.ttl_seconds = Some(5)));
    assert!(!change(|media| media.voice = true));
}

#[test]
fn a_forbidden_channel_is_one_the_bot_is_not_in() {
    let forbidden = tl::types::ChannelForbidden {
        broadcast: true,
        megagroup: false,
        monoforum: false,
        id: 7,
        access_hash: 1,
        title: String::new(),
        until_date: None,
    };
    let answer = accept(vec![forbidden.into()], 7).unwrap();
    assert_eq!(answer.map(drop), Err(Refused::NotMember));
}
