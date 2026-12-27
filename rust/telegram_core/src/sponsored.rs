//! The sponsored messages of a channel, read only: reporting a view, a click or
//! a complaint is the app's part.

use std::fmt;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use crate::chats::{Api, Place};
use crate::error::TgError;

#[derive(Clone, PartialEq)]
pub enum Media {
    Photo(tl::types::MessageMediaPhoto),
    /// A video without sound: a tap opens the link.
    Silent(tl::types::Document),
    /// A video with sound: a tap opens it full screen.
    Video(tl::types::Document),
    Other,
}

/// The kind only.
impl fmt::Debug for Media {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Photo(_) => "Photo",
            Self::Silent(_) => "Silent",
            Self::Video(_) => "Video",
            Self::Other => "Other",
        })
    }
}

#[derive(Clone, PartialEq)]
pub struct Ad {
    /// Labelled "recommended" rather than "sponsored".
    pub recommended: bool,
    pub can_report: bool,
    /// Names this message when a view or a click is reported.
    pub random_id: Vec<u8>,
    pub url: String,
    pub title: String,
    pub message: String,
    pub entities: Vec<tl::enums::MessageEntity>,
    /// The small picture.
    pub photo: Option<tl::enums::Photo>,
    pub media: Option<Media>,
    /// The accent of the card.
    pub color: Option<tl::enums::PeerColor>,
    pub button_text: String,
    pub sponsor_info: Option<String>,
    pub additional_info: Option<String>,
}

/// Text and links stay out of logs.
impl fmt::Debug for Ad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ad")
            .field("recommended", &self.recommended)
            .field("can_report", &self.can_report)
            .field("media", &self.media)
            .finish_non_exhaustive()
    }
}

/// Empty where the channel has none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ads {
    /// Posts between two of them; without it only the first is shown.
    pub posts_between: Option<i32>,
    pub start_delay: Option<i32>,
    pub between_delay: Option<i32>,
    pub messages: Vec<Ad>,
}

fn media(media: tl::enums::MessageMedia) -> Media {
    use tl::enums::{DocumentAttribute, MessageMedia};
    match media {
        MessageMedia::Photo(photo) => Media::Photo(photo),
        MessageMedia::Document(found) => {
            let Some(tl::enums::Document::Document(document)) = found.document else {
                return Media::Other;
            };
            let mut silent = None;
            let mut animated = false;
            for attribute in &document.attributes {
                match attribute {
                    DocumentAttribute::Video(video) => silent = Some(video.nosound),
                    DocumentAttribute::Animated => animated = true,
                    _ => {}
                }
            }
            match silent {
                _ if animated => Media::Silent(document),
                Some(true) => Media::Silent(document),
                Some(false) => Media::Video(document),
                None => Media::Other,
            }
        }
        _ => Media::Other,
    }
}

pub async fn sponsored<A: Api>(api: &A, place: &Place) -> Result<Ads, TgError> {
    let request = f::messages::GetSponsoredMessages {
        peer: place.peer(),
        msg_id: None,
    };
    use tl::enums::messages::SponsoredMessages;
    let found = match api.call(&request).await? {
        SponsoredMessages::Messages(found) => found,
        SponsoredMessages::Empty => return Ok(Ads::default()),
    };
    let messages = found
        .messages
        .into_iter()
        .map(|message| {
            let tl::enums::SponsoredMessage::Message(m) = message;
            Ad {
                recommended: m.recommended,
                can_report: m.can_report,
                random_id: m.random_id,
                url: m.url,
                title: m.title,
                message: m.message,
                entities: m.entities.unwrap_or_default(),
                photo: m.photo,
                media: m.media.map(media),
                color: m.color,
                button_text: m.button_text,
                sponsor_info: m.sponsor_info,
                additional_info: m.additional_info,
            }
        })
        .collect();
    Ok(Ads {
        posts_between: found.posts_between,
        start_delay: found.start_delay,
        between_delay: found.between_delay,
        messages,
    })
}
