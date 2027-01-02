//! What goes in and out, as Dart sees it. Nothing here is printed: no type
//! derives `Debug`.

use telegram_core::client::types as core;
use telegram_core::client::{Failure, FailureKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FailureKindDto {
    LoginRequired,
    RateLimited,
    Timeout,
    Network,
    NotFound,
    ChatUnknown,
    NotMember,
    BasicGroup,
    NotAChannel,
    FileReferenceExpired,
    Protocol,
    Closed,
    BadToken,
    TokenExpired,
    PhoneInvalid,
    PhoneBanned,
    NoAccount,
    CodeInvalid,
    CodeExpired,
    PasswordInvalid,
    TryAgain,
    UnknownPasswordAlgorithm,
    TooManyAttempts,
    AppOutdated,
    Frozen,
    PaymentRequired,
    EmailRequired,
    OtherAccount,
    NotKept,
    Busy,
    Refused,
}

impl From<FailureKind> for FailureKindDto {
    fn from(value: FailureKind) -> Self {
        match value {
            FailureKind::LoginRequired => Self::LoginRequired,
            FailureKind::RateLimited => Self::RateLimited,
            FailureKind::Timeout => Self::Timeout,
            FailureKind::Network => Self::Network,
            FailureKind::NotFound => Self::NotFound,
            FailureKind::ChatUnknown => Self::ChatUnknown,
            FailureKind::NotMember => Self::NotMember,
            FailureKind::BasicGroup => Self::BasicGroup,
            FailureKind::NotAChannel => Self::NotAChannel,
            FailureKind::FileReferenceExpired => Self::FileReferenceExpired,
            FailureKind::Protocol => Self::Protocol,
            FailureKind::Closed => Self::Closed,
            FailureKind::BadToken => Self::BadToken,
            FailureKind::TokenExpired => Self::TokenExpired,
            FailureKind::PhoneInvalid => Self::PhoneInvalid,
            FailureKind::PhoneBanned => Self::PhoneBanned,
            FailureKind::NoAccount => Self::NoAccount,
            FailureKind::CodeInvalid => Self::CodeInvalid,
            FailureKind::CodeExpired => Self::CodeExpired,
            FailureKind::PasswordInvalid => Self::PasswordInvalid,
            FailureKind::TryAgain => Self::TryAgain,
            FailureKind::UnknownPasswordAlgorithm => Self::UnknownPasswordAlgorithm,
            FailureKind::TooManyAttempts => Self::TooManyAttempts,
            FailureKind::AppOutdated => Self::AppOutdated,
            FailureKind::Frozen => Self::Frozen,
            FailureKind::PaymentRequired => Self::PaymentRequired,
            FailureKind::EmailRequired => Self::EmailRequired,
            FailureKind::OtherAccount => Self::OtherAccount,
            FailureKind::NotKept => Self::NotKept,
            FailureKind::Busy => Self::Busy,
            FailureKind::Refused => Self::Refused,
        }
    }
}

#[derive(Clone, Copy)]
pub enum ChatKindDto {
    User,
    Group,
    Channel,
}

impl From<core::ChatKind> for ChatKindDto {
    fn from(value: core::ChatKind) -> Self {
        match value {
            core::ChatKind::User => Self::User,
            core::ChatKind::Group => Self::Group,
            core::ChatKind::Channel => Self::Channel,
        }
    }
}

impl From<ChatKindDto> for core::ChatKind {
    fn from(value: ChatKindDto) -> Self {
        match value {
            ChatKindDto::User => Self::User,
            ChatKindDto::Group => Self::Group,
            ChatKindDto::Channel => Self::Channel,
        }
    }
}

pub enum CodeViaDto {
    App,
    Sms,
    Call,
    Email,
    Fragment,
}

impl From<core::CodeVia> for CodeViaDto {
    fn from(value: core::CodeVia) -> Self {
        match value {
            core::CodeVia::App => Self::App,
            core::CodeVia::Sms => Self::Sms,
            core::CodeVia::Call => Self::Call,
            core::CodeVia::Email => Self::Email,
            core::CodeVia::Fragment => Self::Fragment,
        }
    }
}

pub enum CodeKindDto {
    Digits,
    Word,
    Phrase,
    Unknown,
}

impl From<core::CodeKind> for CodeKindDto {
    fn from(value: core::CodeKind) -> Self {
        match value {
            core::CodeKind::Digits => Self::Digits,
            core::CodeKind::Word => Self::Word,
            core::CodeKind::Phrase => Self::Phrase,
            core::CodeKind::Unknown => Self::Unknown,
        }
    }
}

pub enum AdMediaKindDto {
    Photo,
    SilentVideo,
    Video,
}

impl From<core::TgAdMediaKind> for AdMediaKindDto {
    fn from(value: core::TgAdMediaKind) -> Self {
        match value {
            core::TgAdMediaKind::Photo => Self::Photo,
            core::TgAdMediaKind::SilentVideo => Self::SilentVideo,
            core::TgAdMediaKind::Video => Self::Video,
        }
    }
}

pub enum ReportOutcomeDto {
    Reported,
    AdsHidden,
    Expired,
    NeedsPremium,
}

impl From<core::TgReportOutcome> for ReportOutcomeDto {
    fn from(value: core::TgReportOutcome) -> Self {
        match value {
            core::TgReportOutcome::Reported => Self::Reported,
            core::TgReportOutcome::AdsHidden => Self::AdsHidden,
            core::TgReportOutcome::Expired => Self::Expired,
            core::TgReportOutcome::NeedsPremium => Self::NeedsPremium,
        }
    }
}

pub enum FilterDto {
    Music,
    Document,
}

impl From<FilterDto> for core::TgFilter {
    fn from(value: FilterDto) -> Self {
        match value {
            FilterDto::Music => Self::Music,
            FilterDto::Document => Self::Document,
        }
    }
}

/// The one error of every call. Carries no text of the server.
pub struct FailureDto {
    pub kind: FailureKindDto,
    pub seconds: u32,
    pub code: i32,
}

impl From<Failure> for FailureDto {
    fn from(value: Failure) -> Self {
        Self {
            kind: value.kind.into(),
            seconds: value.seconds,
            code: value.code,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ChatIdDto {
    pub kind: ChatKindDto,
    pub id: i64,
}

impl From<core::ChatId> for ChatIdDto {
    fn from(value: core::ChatId) -> Self {
        Self {
            kind: value.kind.into(),
            id: value.id,
        }
    }
}

impl From<ChatIdDto> for core::ChatId {
    fn from(value: ChatIdDto) -> Self {
        Self {
            kind: value.kind.into(),
            id: value.id,
        }
    }
}

pub struct UserDto {
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
}

impl From<core::TgUser> for UserDto {
    fn from(value: core::TgUser) -> Self {
        Self {
            id: value.id,
            name: value.name,
            username: value.username,
        }
    }
}

pub struct CodeStepDto {
    pub via: CodeViaDto,
    pub kind: CodeKindDto,
    pub length: Option<i32>,
    pub wait: Option<u32>,
    pub can_resend: bool,
    pub target: Option<String>,
}

pub struct PasswordStepDto {
    pub hint: Option<String>,
}

/// Exactly one field is set. An enum with data would need `freezed` in Dart.
#[derive(Default)]
pub struct SignInStepDto {
    pub code: Option<CodeStepDto>,
    pub password: Option<PasswordStepDto>,
    pub qr_link: Option<String>,
    /// With `qr_link`: seconds until the next one.
    pub qr_left: Option<u32>,
    pub done: Option<UserDto>,
}

impl From<core::SignInStep> for SignInStepDto {
    fn from(value: core::SignInStep) -> Self {
        let mut step = Self::default();
        match value {
            core::SignInStep::Code {
                via,
                kind,
                length,
                wait,
                can_resend,
                target,
            } => {
                step.code = Some(CodeStepDto {
                    via: via.into(),
                    kind: kind.into(),
                    length,
                    wait,
                    can_resend,
                    target,
                });
            }
            core::SignInStep::Password { hint } => step.password = Some(PasswordStepDto { hint }),
            core::SignInStep::Qr { link, left } => {
                step.qr_link = Some(link);
                step.qr_left = Some(left);
            }
            core::SignInStep::Done { user } => step.done = Some(user.into()),
        }
        step
    }
}

pub struct ChatDto {
    pub id: ChatIdDto,
    pub title: String,
    pub forum: bool,
    pub access_hash: i64,
    pub restriction: Option<String>,
    pub supergroup: bool,
    pub bot: bool,
}

impl From<core::TgChat> for ChatDto {
    fn from(value: core::TgChat) -> Self {
        Self {
            id: value.id.into(),
            title: value.title,
            forum: value.forum,
            access_hash: value.access_hash,
            restriction: value.restriction,
            supergroup: value.supergroup,
            bot: value.bot,
        }
    }
}

pub struct ChatPageDto {
    pub chats: Vec<ChatDto>,
    pub next: Option<String>,
}

impl From<core::TgChatPage> for ChatPageDto {
    fn from(value: core::TgChatPage) -> Self {
        Self {
            chats: all(value.chats),
            next: value.next,
        }
    }
}

pub(super) fn all<T, U: From<T>>(values: Vec<T>) -> Vec<U> {
    values.into_iter().map(U::from).collect()
}

pub struct ThumbDto {
    /// Came with the message; else `size_type` and `size` name the stored one.
    pub bytes: Option<Vec<u8>>,
    pub size_type: String,
    pub size: u64,
}

/// Where the bytes of a file are. Dart only hands it back.
pub struct HandleDto {
    pub dc: i32,
    pub id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub photo: bool,
    pub size_type: String,
    pub thumb: Option<ThumbDto>,
}

impl From<core::Handle> for HandleDto {
    fn from(value: core::Handle) -> Self {
        Self {
            dc: value.dc,
            id: value.id,
            access_hash: value.access_hash,
            file_reference: value.file_reference,
            photo: value.photo,
            size_type: value.size_type,
            thumb: value.thumb.map(|thumb| match thumb {
                core::Thumb::Bytes(bytes) => ThumbDto {
                    bytes: Some(bytes),
                    size_type: String::new(),
                    size: 0,
                },
                core::Thumb::Stored { size_type, size } => ThumbDto {
                    bytes: None,
                    size_type,
                    size,
                },
            }),
        }
    }
}

/// The file the core reads bytes by: it looks at the handle alone.
pub(super) fn file_of(value: HandleDto) -> core::TgFile {
    core::TgFile {
        chat: core::ChatId {
            kind: core::ChatKind::User,
            id: 0,
        },
        message: 0,
        document_id: 0,
        size: 0,
        mime_type: String::new(),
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
        topic: 0,
        handle: core::Handle {
            dc: value.dc,
            id: value.id,
            access_hash: value.access_hash,
            file_reference: value.file_reference,
            photo: value.photo,
            size_type: value.size_type,
            thumb: value.thumb.map(|thumb| match thumb.bytes {
                Some(bytes) => core::Thumb::Bytes(bytes),
                None => core::Thumb::Stored {
                    size_type: thumb.size_type,
                    size: thumb.size,
                },
            }),
        },
    }
}

pub struct FileDto {
    pub chat: ChatIdDto,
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
    pub duration: Option<i32>,
    pub date: Option<i32>,
    pub music: bool,
    pub voice: bool,
    pub topic: i32,
    pub handle: HandleDto,
}

impl From<core::TgFile> for FileDto {
    fn from(value: core::TgFile) -> Self {
        Self {
            chat: value.chat.into(),
            message: value.message,
            document_id: value.document_id,
            size: value.size,
            mime_type: value.mime_type,
            restricted: value.restricted,
            no_forwards: value.no_forwards,
            ttl_period: value.ttl_period,
            ttl_seconds: value.ttl_seconds,
            name: value.name,
            title: value.title,
            performer: value.performer,
            duration: value.duration,
            date: value.date,
            music: value.music,
            voice: value.voice,
            topic: value.topic,
            handle: value.handle.into(),
        }
    }
}

pub struct SearchPageDto {
    pub files: Vec<FileDto>,
    pub chats: Vec<ChatDto>,
    pub oldest: Option<i32>,
    pub next: Option<String>,
}

impl From<core::TgSearchPage> for SearchPageDto {
    fn from(value: core::TgSearchPage) -> Self {
        Self {
            files: all(value.files),
            chats: all(value.chats),
            oldest: value.oldest,
            next: value.next,
        }
    }
}

pub struct FilterPageDto {
    pub ids: Vec<i32>,
    pub files: Vec<FileDto>,
    pub count: i32,
    pub inexact: bool,
    pub empty: bool,
}

impl From<core::TgFilterPage> for FilterPageDto {
    fn from(value: core::TgFilterPage) -> Self {
        Self {
            ids: value.ids,
            files: all(value.files),
            count: value.count,
            inexact: value.inexact,
            empty: value.empty,
        }
    }
}

#[derive(Clone, Copy)]
pub struct MarkDto {
    pub pts: i32,
    pub qts: i32,
    pub date: i32,
}

impl From<core::TgMark> for MarkDto {
    fn from(value: core::TgMark) -> Self {
        Self {
            pts: value.pts,
            qts: value.qts,
            date: value.date,
        }
    }
}

impl From<MarkDto> for core::TgMark {
    fn from(value: MarkDto) -> Self {
        Self {
            pts: value.pts,
            qts: value.qts,
            date: value.date,
        }
    }
}

pub struct IdPageDto {
    pub files: Vec<FileDto>,
    pub answered: u32,
    pub top: i32,
}

impl From<core::TgIdPage> for IdPageDto {
    fn from(value: core::TgIdPage) -> Self {
        Self {
            files: all(value.files),
            // At most the 100 ids asked.
            answered: u32::try_from(value.answered).unwrap_or(u32::MAX),
            top: value.top,
        }
    }
}

pub struct ChangesDto {
    pub files: Vec<FileDto>,
    pub deleted: Vec<i32>,
    pub next: MarkDto,
    pub done: bool,
    pub too_long: bool,
}

impl From<core::TgChanges> for ChangesDto {
    fn from(value: core::TgChanges) -> Self {
        Self {
            files: all(value.files),
            deleted: value.deleted,
            next: value.next.into(),
            done: value.done,
            too_long: value.too_long,
        }
    }
}

pub struct WriterDto {
    pub user: UserDto,
    pub message: i32,
    pub code: bool,
}

impl From<core::TgWriter> for WriterDto {
    fn from(value: core::TgWriter) -> Self {
        Self {
            user: value.user.into(),
            message: value.message,
            code: value.code,
        }
    }
}

pub struct WritersDto {
    pub writers: Vec<WriterDto>,
    pub next: MarkDto,
}

impl From<core::TgWriters> for WritersDto {
    fn from(value: core::TgWriters) -> Self {
        Self {
            writers: value.writers.into_iter().map(WriterDto::from).collect(),
            next: value.next.into(),
        }
    }
}

pub struct TextLinkDto {
    pub offset: i32,
    pub length: i32,
    pub url: String,
}

impl From<core::TgTextLink> for TextLinkDto {
    fn from(value: core::TgTextLink) -> Self {
        Self {
            offset: value.offset,
            length: value.length,
            url: value.url,
        }
    }
}

pub struct AdMediaDto {
    pub kind: AdMediaKindDto,
    pub file: FileDto,
}

pub struct SponsoredDto {
    pub random_id: Vec<u8>,
    pub url: String,
    pub title: String,
    pub message: String,
    pub button_text: String,
    pub links: Vec<TextLinkDto>,
    pub photo: Option<FileDto>,
    pub media: Option<AdMediaDto>,
    pub color: Option<i32>,
    pub accent: Option<i32>,
    pub accent_dark: Option<i32>,
    pub recommended: bool,
    pub can_report: bool,
    pub sponsor_info: Option<String>,
    pub additional_info: Option<String>,
}

impl From<core::TgSponsored> for SponsoredDto {
    fn from(value: core::TgSponsored) -> Self {
        Self {
            random_id: value.random_id,
            url: value.url,
            title: value.title,
            message: value.message,
            button_text: value.button_text,
            links: all(value.links),
            photo: value.photo.map(FileDto::from),
            media: value.media.map(|media| AdMediaDto {
                kind: media.kind.into(),
                file: media.file.into(),
            }),
            color: value.color,
            accent: value.accent,
            accent_dark: value.accent_dark,
            recommended: value.recommended,
            can_report: value.can_report,
            sponsor_info: value.sponsor_info,
            additional_info: value.additional_info,
        }
    }
}

pub struct SponsoredPageDto {
    pub ads: Vec<SponsoredDto>,
    pub posts_between: Option<i32>,
    pub first_after_posts: Option<i32>,
}

impl From<core::TgSponsoredPage> for SponsoredPageDto {
    fn from(value: core::TgSponsoredPage) -> Self {
        Self {
            ads: all(value.ads),
            posts_between: value.posts_between,
            first_after_posts: value.first_after_posts,
        }
    }
}

pub struct ReportOptionDto {
    pub text: String,
    pub option: Vec<u8>,
}

/// Done when `done` is set; else the user picks one of `options` under `title`.
pub struct ReportStepDto {
    pub done: Option<ReportOutcomeDto>,
    pub title: String,
    pub options: Vec<ReportOptionDto>,
}

impl From<core::TgReportStep> for ReportStepDto {
    fn from(value: core::TgReportStep) -> Self {
        match value {
            core::TgReportStep::Done(outcome) => Self {
                done: Some(outcome.into()),
                title: String::new(),
                options: Vec::new(),
            },
            core::TgReportStep::Choose { title, options } => Self {
                done: None,
                title,
                options: options
                    .into_iter()
                    .map(|option| ReportOptionDto {
                        text: option.text,
                        option: option.option,
                    })
                    .collect(),
            },
        }
    }
}

pub struct BotDto {
    pub id: i64,
    pub access_hash: i64,
    pub name: String,
    pub username: Option<String>,
}

impl From<core::TgBot> for BotDto {
    fn from(value: core::TgBot) -> Self {
        Self {
            access_hash: value.access_hash(),
            id: value.id,
            name: value.name,
            username: value.username,
        }
    }
}

pub enum ButtonKindDto {
    Callback,
    Url,
    Buy,
    Phone,
    WebApp,
    SwitchInline,
    Other,
}

impl From<core::TgButtonKind> for ButtonKindDto {
    fn from(value: core::TgButtonKind) -> Self {
        match value {
            core::TgButtonKind::Callback => Self::Callback,
            core::TgButtonKind::Url => Self::Url,
            core::TgButtonKind::Buy => Self::Buy,
            core::TgButtonKind::Phone => Self::Phone,
            core::TgButtonKind::WebApp => Self::WebApp,
            core::TgButtonKind::SwitchInline => Self::SwitchInline,
            core::TgButtonKind::Other => Self::Other,
        }
    }
}

pub struct ButtonDto {
    pub text: String,
    pub kind: ButtonKindDto,
    pub data: Option<Vec<u8>>,
}

impl From<core::TgButton> for ButtonDto {
    fn from(value: core::TgButton) -> Self {
        Self {
            text: value.text,
            kind: value.kind.into(),
            data: value.data,
        }
    }
}

pub struct BotMessageDto {
    pub id: i32,
    pub from_bot: bool,
    pub text: String,
    pub date: i32,
    pub edit_date: Option<i32>,
    pub file: Option<FileDto>,
    pub buttons: Vec<Vec<ButtonDto>>,
}

impl From<core::TgBotMessage> for BotMessageDto {
    fn from(value: core::TgBotMessage) -> Self {
        Self {
            id: value.id,
            from_bot: value.from_bot,
            text: value.text,
            date: value.date,
            edit_date: value.edit_date,
            file: value.file.map(FileDto::from),
            buttons: value.buttons.into_iter().map(all).collect(),
        }
    }
}

pub struct InlineResultDto {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub text: Option<String>,
    pub photo: Option<String>,
}

impl From<core::TgInlineResult> for InlineResultDto {
    fn from(value: core::TgInlineResult) -> Self {
        Self {
            id: value.id,
            title: value.title,
            description: value.description,
            text: value.text,
            photo: value.photo,
        }
    }
}

pub struct InlinePageDto {
    pub results: Vec<InlineResultDto>,
    pub next: Option<String>,
}

impl From<core::TgInlinePage> for InlinePageDto {
    fn from(value: core::TgInlinePage) -> Self {
        Self {
            results: all(value.results),
            next: value.next,
        }
    }
}

pub struct SentDto {
    pub message: i32,
    pub date: i32,
}

impl From<core::TgSent> for SentDto {
    fn from(value: core::TgSent) -> Self {
        Self {
            message: value.message,
            date: value.date,
        }
    }
}
