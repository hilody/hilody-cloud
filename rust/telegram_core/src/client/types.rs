//! What goes in and out of the client: plain types, none of the network
//! library's. Nothing secret or private is printed.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatKind {
    User,
    Group,
    Channel,
}

/// Each kind numbers its chats on its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChatId {
    pub kind: ChatKind,
    pub id: i64,
}

/// Prints the name of the type and nothing of what it holds.
macro_rules! hidden {
    ($($type:ident),*) => {$(
        impl fmt::Debug for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(stringify!($type))
            }
        }
    )*};
}
hidden!(
    ChatId,
    TgUser,
    TgChat,
    TgFile,
    Handle,
    SignInStep,
    TgChatPage,
    TgSearchPage,
    TgSponsored,
    TgWriter,
    TgWriters,
    TgBot,
    TgBotMessage,
    TgButton,
    TgInlineResult,
    TgInlinePage
);

#[derive(Clone, PartialEq, Eq)]
pub struct TgUser {
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeVia {
    App,
    Sms,
    Call,
    Email,
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeKind {
    Digits,
    Word,
    Phrase,
    Unknown,
}

#[derive(Clone, PartialEq, Eq)]
pub enum SignInStep {
    Code {
        via: CodeVia,
        kind: CodeKind,
        length: Option<i32>,
        wait: Option<u32>,
        can_resend: bool,
        /// The masked address of an email, or the link of Fragment.
        target: Option<String>,
    },
    Password {
        hint: Option<String>,
    },
    Qr {
        link: String,
        /// Seconds until the next link is asked for.
        left: u32,
    },
    Done {
        user: TgUser,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgChat {
    pub id: ChatId,
    pub title: String,
    pub forum: bool,
    pub access_hash: i64,
    /// What Telegram says of a chat it forbids on this platform.
    pub restriction: Option<String>,
    pub supergroup: bool,
    /// A private chat with a bot.
    pub bot: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgChatPage {
    pub chats: Vec<TgChat>,
    /// `None` on the last page.
    pub next: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgSearchPage {
    pub files: Vec<TgFile>,
    /// The chat of every file, private chats included.
    pub chats: Vec<TgChat>,
    /// Unix time of the oldest message of the page, one that gave no file too.
    /// `None` on an empty page.
    pub oldest: Option<i32>,
    /// `None` on the last page.
    pub next: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TgFilter {
    Music,
    Document,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgFilterPage {
    pub ids: Vec<i32>,
    pub files: Vec<TgFile>,
    pub count: i32,
    pub inexact: bool,
    pub empty: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TgMark {
    pub pts: i32,
    pub qts: i32,
    pub date: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgIdPage {
    pub files: Vec<TgFile>,
    pub answered: usize,
    pub top: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgChanges {
    pub files: Vec<TgFile>,
    pub deleted: Vec<i32>,
    pub next: TgMark,
    pub done: bool,
    pub too_long: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgWriter {
    pub user: TgUser,
    /// The newest of their messages; with `code`, the one that holds it.
    pub message: i32,
    /// Sent the code of the link.
    pub code: bool,
}

/// Who wrote to the bot, and where the next ask starts.
#[derive(Clone, PartialEq, Eq)]
pub struct TgWriters {
    pub writers: Vec<TgWriter>,
    pub next: TgMark,
}

/// Where the bytes of a file are: what `part` and `thumbnail` read it by.
#[derive(Clone, PartialEq, Eq)]
pub struct Handle {
    pub dc: i32,
    pub id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    /// A photo, not a document.
    pub photo: bool,
    /// Which size of a photo the file is; empty for a document.
    pub size_type: String,
    pub thumb: Option<Thumb>,
}

/// The preview of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Thumb {
    /// Came with the message.
    Bytes(Vec<u8>),
    Stored {
        size_type: String,
        size: u64,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgFile {
    pub chat: ChatId,
    pub message: i32,
    pub document_id: i64,
    pub size: i64,
    pub mime_type: String,
    pub restricted: bool,
    pub no_forwards: bool,
    pub ttl_period: bool,
    pub ttl_seconds: bool,
    pub name: Option<String>,
    pub title: Option<String>,
    pub performer: Option<String>,
    /// Seconds.
    pub duration: Option<i32>,
    /// Unix time.
    pub date: Option<i32>,
    pub music: bool,
    pub voice: bool,
    pub topic: i32,
    pub handle: Handle,
}

/// `offset` and `length` count UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgTextLink {
    pub offset: i32,
    pub length: i32,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TgAdMediaKind {
    Photo,
    SilentVideo,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgAdMedia {
    pub kind: TgAdMediaKind,
    pub file: TgFile,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgSponsored {
    pub random_id: Vec<u8>,
    pub url: String,
    pub title: String,
    pub message: String,
    pub button_text: String,
    pub links: Vec<TgTextLink>,
    pub photo: Option<TgFile>,
    pub media: Option<TgAdMedia>,
    /// The number of a colour of Telegram's palette.
    pub color: Option<i32>,
    /// The accent as 24 bit RGB, in a light theme and in a dark one. None for
    /// the colours 0 to 6, which each app picks itself.
    pub accent: Option<i32>,
    pub accent_dark: Option<i32>,
    pub recommended: bool,
    pub can_report: bool,
    pub sponsor_info: Option<String>,
    pub additional_info: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TgSponsoredPage {
    pub ads: Vec<TgSponsored>,
    pub posts_between: Option<i32>,
    pub first_after_posts: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TgReportOption {
    pub text: String,
    pub option: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TgReportOutcome {
    Reported,
    AdsHidden,
    Expired,
    NeedsPremium,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TgReportStep {
    Choose {
        title: String,
        options: Vec<TgReportOption>,
    },
    Done(TgReportOutcome),
}

/// A user Telegram says is a bot. Only `find_bot` and `open_bot` make one.
#[derive(Clone, PartialEq, Eq)]
pub struct TgBot {
    pub id: i64,
    pub(super) access_hash: i64,
    pub name: String,
    pub username: Option<String>,
}

impl TgBot {
    /// What `open_bot` takes on a later connection. A secret of the account.
    pub fn access_hash(&self) -> i64 {
        self.access_hash
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgBotMessage {
    pub id: i32,
    /// Sent by the bot, not by the account.
    pub from_bot: bool,
    pub text: String,
    /// Unix time, as `edit_date`.
    pub date: i32,
    pub edit_date: Option<i32>,
    pub file: Option<TgFile>,
    /// Row by row.
    pub buttons: Vec<Vec<TgButton>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TgButtonKind {
    Callback,
    Url,
    Buy,
    Phone,
    WebApp,
    SwitchInline,
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgButton {
    pub text: String,
    pub kind: TgButtonKind,
    /// What `press` sends; of a callback button only.
    pub data: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgInlineResult {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// What choosing it would send.
    pub text: Option<String>,
    /// The link of its picture.
    pub photo: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TgInlinePage {
    pub results: Vec<TgInlineResult>,
    /// The `offset` of the next page; `None` on the last one.
    pub next: Option<String>,
}

/// The message a text became.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TgSent {
    pub message: i32,
    /// Unix time.
    pub date: i32,
}
