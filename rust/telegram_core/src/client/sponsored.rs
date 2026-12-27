//! The sponsored messages of a channel, and the three reports Telegram's terms
//! ask of an app that shows them.

use std::collections::HashMap;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use super::convert;
use super::types::{
    ChatId, ChatKind, TgAdMedia, TgAdMediaKind, TgFile, TgReportOption, TgReportOutcome,
    TgReportStep, TgSponsored, TgSponsoredPage, TgTextLink,
};
use super::{Client, Failure, FailureKind};
use crate::chats::{Place, PlaceKind};
use crate::error::TgError;
use crate::sponsored::{sponsored, Ad, Media};

/// Telegram leaves the colours below this number to the app.
const FIRST_OF_PALETTE: i32 = 7;
const RGB: i32 = 0xff_ff_ff;

/// The light and the dark accent of each colour of Telegram's palette.
pub(super) type Palette = HashMap<i32, (i32, i32)>;

fn palette(found: tl::enums::help::PeerColors) -> Palette {
    use tl::enums::help::{PeerColorOption, PeerColorSet, PeerColors};
    let PeerColors::Colors(found) = found else {
        return Palette::new();
    };
    let first = |set: Option<PeerColorSet>| match set? {
        PeerColorSet::Set(set) => set.colors.first().map(|color| color & RGB),
        _ => None,
    };
    found
        .colors
        .into_iter()
        .filter_map(|PeerColorOption::Option(option)| {
            let light = first(option.colors)?;
            let dark = first(option.dark_colors).unwrap_or(light);
            Some((option.color_id, (light, dark)))
        })
        .collect()
}

/// A link typed as plain text comes without a scheme.
fn with_scheme(url: String) -> String {
    // A `://` further in belongs to the address, not to a scheme of its own.
    let has = url
        .split_once("://")
        .is_some_and(|(scheme, _)| !scheme.contains(['/', '?', '#']))
        || url.starts_with("tg:")
        || url.starts_with("mailto:");
    if has {
        url
    } else {
        format!("https://{url}")
    }
}

/// Of the entities of a text, those that are links. Offsets count UTF-16 units.
fn links(text: &str, entities: &[tl::enums::MessageEntity]) -> Vec<TgTextLink> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let cut = |offset: i32, length: i32| {
        let from = usize::try_from(offset).ok()?;
        let to = from.checked_add(usize::try_from(length).ok()?)?;
        String::from_utf16(units.get(from..to)?).ok()
    };
    entities
        .iter()
        .filter_map(|entity| {
            use tl::enums::MessageEntity as E;
            let (offset, length, url) = match entity {
                E::Url(e) => (e.offset, e.length, with_scheme(cut(e.offset, e.length)?)),
                E::TextUrl(e) => (e.offset, e.length, with_scheme(e.url.clone())),
                E::Mention(e) => {
                    let name = cut(e.offset, e.length)?;
                    let url = format!("https://t.me/{}", name.strip_prefix('@')?);
                    (e.offset, e.length, url)
                }
                _ => return None,
            };
            Some(TgTextLink {
                offset,
                length,
                url,
            })
        })
        .collect()
}

fn ad(chat: ChatId, ad: Ad) -> TgSponsored {
    let file = |media: Media| -> Option<TgAdMedia> {
        let (kind, file): (TgAdMediaKind, TgFile) = match media {
            Media::Photo(found) => (
                TgAdMediaKind::Photo,
                convert::photo(chat, found.photo.as_ref()?)?,
            ),
            Media::Silent(document) => (TgAdMediaKind::SilentVideo, convert::bare(chat, &document)),
            Media::Video(document) => (TgAdMediaKind::Video, convert::bare(chat, &document)),
            Media::Other => return None,
        };
        Some(TgAdMedia { kind, file })
    };
    let (color, accent, accent_dark) = match ad.color {
        Some(tl::enums::PeerColor::Color(found)) => (found.color, None, None),
        Some(tl::enums::PeerColor::Collectible(found)) => {
            let light = found.accent_color & RGB;
            let dark = found.dark_accent_color.map_or(light, |color| color & RGB);
            (None, Some(light), Some(dark))
        }
        _ => (None, None, None),
    };
    TgSponsored {
        links: links(&ad.message, &ad.entities),
        photo: ad.photo.as_ref().and_then(|p| convert::photo(chat, p)),
        media: ad.media.and_then(file),
        color,
        accent,
        accent_dark,
        random_id: ad.random_id,
        url: ad.url,
        title: ad.title,
        message: ad.message,
        button_text: ad.button_text,
        recommended: ad.recommended,
        can_report: ad.can_report,
        sponsor_info: ad.sponsor_info,
        additional_info: ad.additional_info,
    }
}

impl Client {
    /// Empty where the channel has none.
    pub async fn sponsored(&self, chat: ChatId) -> Result<TgSponsoredPage, Failure> {
        let asked = self.run(async {
            if chat.kind != ChatKind::Channel {
                return Ok(TgSponsoredPage::default());
            }
            // Fails for a forbidden channel, and one without a hash.
            self.peer(chat)?;
            let place = Place {
                kind: PlaceKind::Channel,
                id: chat.id,
                access_hash: self.hash(chat).unwrap_or(0),
                title: String::new(),
                migrated: false,
                top_message: 0,
            };
            let found = sponsored(self, &place).await?;
            Ok(TgSponsoredPage {
                ads: found.messages.into_iter().map(|m| ad(chat, m)).collect(),
                posts_between: found.posts_between,
                // Not in the layer of the network library yet.
                first_after_posts: None,
            })
        });
        let mut page = asked.await?;
        // Outside the deadline of the call above: a palette that does not answer
        // costs the colours, never the messages.
        self.paint(&mut page.ads).await?;
        Ok(page)
    }

    /// The accents of the colours that have a number in the palette, which is
    /// asked for once on a connection, whatever the answer.
    async fn paint(&self, ads: &mut [TgSponsored]) -> Result<(), Failure> {
        let numbered = |ad: &TgSponsored| ad.color.filter(|color| *color >= FIRST_OF_PALETTE);
        if !ads.iter().any(|ad| numbered(ad).is_some()) {
            return Ok(());
        }
        let asked = self.palette.get_or_init(|| async {
            let request = f::help::GetPeerColors { hash: 0 };
            let within = self.config.limits.request;
            match tokio::time::timeout(within, self.invoke(&request)).await {
                Ok(Ok(found)) => palette(found),
                _ => Palette::new(),
            }
        });
        let found = tokio::select! {
            biased;
            () = self.until_closed() => return Err(Failure::of(FailureKind::Closed)),
            found = asked => found,
        };
        for ad in ads {
            if let Some(&(light, dark)) = numbered(ad).and_then(|color| found.get(&color)) {
                ad.accent = Some(light);
                ad.accent_dark = Some(dark);
            }
        }
        Ok(())
    }

    pub async fn sponsored_viewed(&self, random_id: &[u8]) -> Result<(), Failure> {
        self.run(async {
            let request = f::messages::ViewSponsoredMessage {
                random_id: random_id.to_vec(),
            };
            self.invoke(&request).await?;
            Ok(())
        })
        .await
    }

    /// `media`: the media was tapped. `fullscreen`: in the full screen video.
    pub async fn sponsored_clicked(
        &self,
        random_id: &[u8],
        media: bool,
        fullscreen: bool,
    ) -> Result<(), Failure> {
        self.run(async {
            let request = f::messages::ClickSponsoredMessage {
                media,
                fullscreen,
                random_id: random_id.to_vec(),
            };
            self.invoke(&request).await?;
            Ok(())
        })
        .await
    }

    /// An empty `option` starts.
    pub async fn report_sponsored(
        &self,
        random_id: &[u8],
        option: &[u8],
    ) -> Result<TgReportStep, Failure> {
        use tl::enums::channels::SponsoredMessageReportResult as R;
        self.run(async {
            let request = f::messages::ReportSponsoredMessage {
                random_id: random_id.to_vec(),
                option: option.to_vec(),
            };
            let outcome = match self.invoke(&request).await {
                Ok(R::ChooseOption(choose)) => {
                    return Ok(TgReportStep::Choose {
                        title: choose.title,
                        options: choose
                            .options
                            .into_iter()
                            .map(|found| {
                                let tl::enums::SponsoredMessageReportOption::Option(found) = found;
                                TgReportOption {
                                    text: found.text,
                                    option: found.option,
                                }
                            })
                            .collect(),
                    })
                }
                Ok(R::AdsHidden) => TgReportOutcome::AdsHidden,
                Ok(R::Reported) => TgReportOutcome::Reported,
                Err(TgError::Rpc { name, .. }) if name == "AD_EXPIRED" => TgReportOutcome::Expired,
                Err(TgError::Rpc { name, .. }) if name == "PREMIUM_ACCOUNT_REQUIRED" => {
                    TgReportOutcome::NeedsPremium
                }
                Err(error) => return Err(error.into()),
            };
            Ok(TgReportStep::Done(outcome))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::with_scheme;

    #[test]
    fn only_a_link_without_a_scheme_gets_one() {
        for (typed, opened) in [
            ("example.com/a", "https://example.com/a"),
            ("t.me/x?u=https://a.b", "https://t.me/x?u=https://a.b"),
            ("http://a.b", "http://a.b"),
            ("tg://join?invite=x", "tg://join?invite=x"),
            ("mailto:a@b.c", "mailto:a@b.c"),
        ] {
            assert_eq!(with_scheme(typed.into()), opened);
        }
    }
}
