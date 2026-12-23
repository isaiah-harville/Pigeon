// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a chat carries besides plain texts: reply quotes, link previews,
//! reactions, screenshot notices, ephemeral chats, and shared relays. Each
//! has the encoding the Pigeon app gives it.

use std::collections::HashSet;

use pigeon_core::{
    wire_proto as proto, ClientCommand, Error as CoreError, GroupId, MAX_DIRECT_RELAY_URLS,
    MAX_STABLE_ID_BYTES,
};

use super::{new_uuid, Client, ClientError, GroupError, Recipient, Relationship};
use crate::attachment::Attachment;
use crate::card;
use crate::event::{ContactRef, EventBody, LinkPreview};

/// The longest quote a chat shows above a reply, in characters.
const MAX_QUOTE_CHARS: usize = 80;

/// What the user wrote, for a contact or a group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// May be empty when there is an attachment.
    pub text: String,
    /// Files a relay already stores (see [`crate::attachment`]).
    pub attachments: Vec<Attachment>,
    /// A preview of an http or https link in `text`, which the host fetched.
    pub link_preview: Option<LinkPreview>,
}

impl Draft {
    pub fn attaching(self, attachments: Vec<Attachment>) -> Self {
        Self {
            attachments,
            ..self
        }
    }
}

impl From<&str> for Draft {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..Self::default()
        }
    }
}

impl Client {
    /// Sets this user's reaction to `message_id` in the chat with them,
    /// or removes it when `reaction` is `None`. Returns the reaction's own id.
    pub fn send_reaction(
        &mut self,
        to: &impl Recipient,
        message_id: &str,
        reaction: Option<&str>,
    ) -> Result<String, ClientError> {
        self.send_application(
            to,
            None,
            proto::direct_application::Body::Reaction(proto::DirectReaction {
                message_id: message_id.to_owned(),
                emoji: reaction
                    .filter(|emoji| !emoji.is_empty())
                    .map(str::to_owned),
            }),
        )
    }

    /// Sets this user's reaction to the group message `message_id`, or
    /// removes it when `reaction` is `None`. The host records its own reaction
    /// itself.
    pub fn send_group_reaction(
        &mut self,
        group_id: &str,
        message_id: &str,
        reaction: Option<&str>,
    ) -> Result<(), ClientError> {
        check_group_message_id(message_id)?;
        let state = self.active_group(group_id)?;
        let group_id = GroupId::from_bytes(
            state
                .group_id
                .try_into()
                .map_err(|_| ClientError::Core(CoreError::Serialization))?,
        );
        self.execute(ClientCommand::send_group_reaction(
            format!("send-group-reaction:{}", new_uuid()),
            group_id,
            message_id,
            reaction,
        )?)
    }

    /// Tells them that this user took a screenshot of the chat. Returns
    /// the notice's id, which is `id`, a UUID, when given. Sending it again
    /// under the same `id` sends nothing twice.
    pub fn send_screenshot_notice(
        &mut self,
        to: &impl Recipient,
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        self.send_application(
            to,
            id,
            proto::direct_application::Body::ScreenshotNotice(proto::DirectScreenshotNotice {}),
        )
    }

    /// Turns the ephemeral chat with them on or off for both sides. Only
    /// the hosts give it meaning: while it is on, neither writes the chat's
    /// messages to storage. Returns the change's own id.
    pub fn set_ephemeral(
        &mut self,
        to: &impl Recipient,
        enabled: bool,
    ) -> Result<String, ClientError> {
        self.send_application(
            to,
            None,
            proto::direct_application::Body::EphemeralState(proto::DirectEphemeralState {
                enabled,
            }),
        )
    }

    /// Suggests relays to someone, who decides whether to use them. Returns
    /// the suggestion's id, as [`Client::send_screenshot_notice`] does.
    pub fn recommend_relays(
        &mut self,
        to: &impl Recipient,
        relay_urls: &[String],
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        if let Some(refused) = relay_urls.iter().find(|url| !is_shareable(url)) {
            return Err(ClientError::InvalidRelayUrl(refused.clone()));
        }
        if relay_urls.is_empty() || relay_urls.len() > MAX_DIRECT_RELAY_URLS {
            return Err(ClientError::NotAllowed("recommend 1 to 8 relays at a time"));
        }
        self.send_application(
            to,
            id,
            proto::direct_application::Body::RelayRecommendation(
                proto::DirectRelayRecommendation {
                    relay_urls: relay_urls.to_vec(),
                },
            ),
        )
    }
}

/// The host event for a received reaction, screenshot notice, ephemeral
/// change, or shared relay. `None` for one with nothing to show.
pub(super) fn received_content(
    from: ContactRef,
    relationship: Relationship,
    id: &str,
    body: proto::direct_application::Body,
) -> Option<EventBody> {
    use proto::direct_application::Body;
    Some(match body {
        Body::Reaction(reaction) => EventBody::Reaction {
            from,
            message_id: reaction.message_id,
            reaction: reaction.emoji.and_then(|emoji| shown_reaction(&emoji)),
        },
        Body::ScreenshotNotice(_) => EventBody::ScreenshotNotice {
            from,
            message_id: id.to_owned(),
        },
        Body::EphemeralState(state) if relationship == Relationship::Contact => {
            EventBody::EphemeralChanged {
                by: from,
                enabled: state.enabled,
            }
        }
        Body::RelayRecommendation(recommendation) => EventBody::RelayRecommendation {
            from,
            message_id: id.to_owned(),
            relay_urls: shareable_relays(recommendation.relay_urls)?,
        },
        _ => return None,
    })
}

/// The relays of a recommendation worth showing, each once. `None` when no
/// relay is left.
pub(super) fn shareable_relays(mut relay_urls: Vec<String>) -> Option<Vec<String>> {
    let mut seen = HashSet::new();
    relay_urls.retain(|url| is_shareable(url) && seen.insert(url.clone()));
    (!relay_urls.is_empty()).then_some(relay_urls)
}

pub(super) fn shown_reaction(reaction: &str) -> Option<String> {
    Some(card::sanitize_message(reaction)).filter(|shown| !shown.is_empty())
}

/// A quote as every client shows it: one line, bounded, nothing that rewrites
/// the display. `None` when nothing is left.
pub(super) fn quote(text: &str) -> Option<String> {
    let line = card::sanitize_message(text).replace(['\n', '\t'], " ");
    let mut quote = String::new();
    for character in line.trim().chars().take(MAX_QUOTE_CHARS) {
        if quote.len() + character.len_utf8() > MAX_STABLE_ID_BYTES {
            break;
        }
        quote.push(character);
    }
    Some(quote).filter(|quote| !quote.is_empty())
}

/// The core refuses a preview whose link the text does not show with the
/// same error as any malformed message, so it is named here.
pub(super) fn explain_preview(error: ClientError, draft: &Draft) -> ClientError {
    match error {
        ClientError::Core(CoreError::MalformedBundle) if draft.link_preview.is_some() => {
            ClientError::NotAllowed(
                "a link preview needs the http or https URL of a link the text shows",
            )
        }
        error => error,
    }
}

pub(super) fn check_group_message_id(id: &str) -> Result<(), ClientError> {
    let canonical = id.len() == 32
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if canonical {
        Ok(())
    } else {
        Err(GroupError::InvalidMessageId(id.to_owned()).into())
    }
}

/// Whether a relay may be passed on to someone else: TLS only, as the core
/// requires.
fn is_shareable(url: &str) -> bool {
    card::is_valid_relay_url(url)
        && url
            .get(..6)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("wss://"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_is_one_bounded_line() {
        assert_eq!(quote("see\nyou\tat 5").as_deref(), Some("see you at 5"));
        assert_eq!(quote(" \n "), None);
        assert_eq!(quote(&"a".repeat(200)).unwrap().len(), MAX_QUOTE_CHARS);
        let doves = quote(&"🕊".repeat(200)).unwrap();
        assert_eq!(doves.len(), MAX_STABLE_ID_BYTES);
    }

    #[test]
    fn a_recommendation_names_each_relay_once_in_order() {
        let from = ContactRef {
            member_id: "ab".into(),
            name: "Ada".into(),
            conversation_id: "ab".into(),
        };
        let [a, b, plain] = [
            "wss://a.example/ws",
            "wss://b.example/ws",
            "ws://c.example/ws",
        ];
        let body = proto::direct_application::Body::RelayRecommendation(
            proto::DirectRelayRecommendation {
                relay_urls: [a, plain, b, a].map(str::to_owned).into(),
            },
        );
        let event = received_content(from.clone(), Relationship::Contact, "id", body);
        assert_eq!(
            event,
            Some(EventBody::RelayRecommendation {
                from,
                message_id: "id".into(),
                relay_urls: vec![a.into(), b.into()],
            })
        );
    }

    #[test]
    fn a_reaction_keeps_every_scalar_of_its_emoji() {
        for emoji in ["👍🏽", "👩‍❤️‍💋‍👨", "🏴󠁧󠁢󠁥󠁮󠁧󠁿"] {
            assert_eq!(shown_reaction(emoji).as_deref(), Some(emoji));
        }
        assert_eq!(shown_reaction("\u{202E}"), None);
    }
}
