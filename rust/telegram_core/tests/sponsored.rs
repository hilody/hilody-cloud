#![allow(clippy::unwrap_used)]

mod common;

use std::any::Any;

use common::fake::{attached, bytes, document, place, Fake};
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use telegram_core::chats::PlaceKind;
use telegram_core::error::TgError;
use telegram_core::sponsored::{sponsored, Ads, Media};

fn video(nosound: bool) -> tl::enums::DocumentAttribute {
    tl::types::DocumentAttributeVideo {
        round_message: false,
        supports_streaming: true,
        nosound,
        duration: 1.0,
        w: 1,
        h: 1,
        preload_prefix_size: None,
        video_start_ts: None,
        video_codec: None,
    }
    .into()
}

fn ad(media: Option<tl::enums::MessageMedia>) -> tl::enums::SponsoredMessage {
    tl::types::SponsoredMessage {
        recommended: true,
        can_report: true,
        random_id: vec![1, 2],
        url: "https://t.me/SecretLink".into(),
        title: "Secret title".into(),
        message: "Secret text".into(),
        entities: None,
        photo: Some(tl::types::PhotoEmpty { id: 3 }.into()),
        media,
        color: Some(
            tl::types::PeerColor {
                color: Some(5),
                background_emoji_id: None,
            }
            .into(),
        ),
        button_text: "Secret button".into(),
        sponsor_info: Some("Secret sponsor".into()),
        additional_info: Some("Secret info".into()),
        min_display_duration: None,
        max_display_duration: None,
    }
    .into()
}

#[tokio::test]
async fn every_field_and_kind_of_media_is_read() {
    let media = [
        Some(
            tl::types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: None,
                ttl_seconds: None,
                video: None,
            }
            .into(),
        ),
        Some(attached(document("video/mp4", vec![video(true)]))),
        Some(attached(document(
            "video/mp4",
            vec![video(false), tl::enums::DocumentAttribute::Animated],
        ))),
        Some(attached(document("video/mp4", vec![video(false)]))),
        None,
    ];
    let fake = Fake::new(move |request: &dyn Any| {
        assert!(request
            .downcast_ref::<f::messages::GetSponsoredMessages>()
            .is_some());
        Ok(bytes(tl::enums::messages::SponsoredMessages::Messages(
            tl::types::messages::SponsoredMessages {
                posts_between: Some(10),
                start_delay: Some(20),
                between_delay: Some(30),
                messages: media.iter().cloned().map(ad).collect(),
                chats: Vec::new(),
                users: Vec::new(),
            },
        )))
    });
    let ads = sponsored(&fake, &place(PlaceKind::Channel, 1))
        .await
        .unwrap();
    assert_eq!(
        (ads.posts_between, ads.start_delay, ads.between_delay),
        (Some(10), Some(20), Some(30))
    );
    let kinds: Vec<String> = ads
        .messages
        .iter()
        .map(|ad| format!("{:?}", ad.media))
        .collect();
    assert_eq!(
        kinds,
        [
            "Some(Photo)",
            "Some(Silent)",
            "Some(Silent)",
            "Some(Video)",
            "None"
        ]
    );
    let first = &ads.messages[0];
    assert!(first.recommended && first.can_report);
    assert_eq!(first.random_id, [1, 2]);
    assert_eq!(first.url, "https://t.me/SecretLink");
    assert_eq!(first.title, "Secret title");
    assert_eq!(first.message, "Secret text");
    assert_eq!(first.button_text, "Secret button");
    assert_eq!(first.sponsor_info.as_deref(), Some("Secret sponsor"));
    assert_eq!(first.additional_info.as_deref(), Some("Secret info"));
    assert!(first.photo.is_some() && first.color.is_some());
    assert!(matches!(ads.messages[3].media, Some(Media::Video(_))));
    let debug = format!("{ads:?}");
    assert!(!debug.contains("Secret"), "{debug}");
}

#[tokio::test]
async fn none_is_empty_and_not_an_error() {
    let chat = place(PlaceKind::Channel, 1);
    let fake = Fake::new(|_: &dyn Any| Ok(bytes(tl::enums::messages::SponsoredMessages::Empty)));
    assert_eq!(sponsored(&fake, &chat).await, Ok(Ads::default()));
    let fake = Fake::new(|_: &dyn Any| Err(TgError::PeerInvalid));
    assert_eq!(sponsored(&fake, &chat).await, Err(TgError::PeerInvalid));
}
