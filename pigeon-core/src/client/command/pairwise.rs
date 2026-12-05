use super::ClientCommand;
use crate::Error;
use crate::identity::{MemberId, SigningPublicKey};
use crate::wire::proto;

impl ClientCommand {
    pub fn send_direct_text(
        command_id: impl Into<String>,
        recipient: MemberId,
        text: impl Into<String>,
        reply_snippet: impl Into<String>,
        sender_timestamp_ms: i64,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::Message(
                    proto::DirectMessage {
                        text: text.into(),
                        reply_snippet: reply_snippet.into(),
                        sender_timestamp_ms,
                        attachments: Vec::new(),
                        link_preview: None,
                    },
                )),
            },
            Vec::new(),
        )
    }

    pub fn send_direct_acknowledgement(
        command_id: impl Into<String>,
        recipient: MemberId,
        message_id: impl Into<String>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::Acknowledgement(
                    proto::DirectAcknowledgement {
                        message_id: message_id.into(),
                    },
                )),
            },
            Vec::new(),
        )
    }

    pub fn send_direct_contact_acceptance(
        command_id: impl Into<String>,
        recipient: MemberId,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::ContactAcceptance(
                    proto::DirectContactAcceptance {},
                )),
            },
            Vec::new(),
        )
    }

    /// This client's current card, for a contact to deliver to its new
    /// relays. `issued_at_ms` orders updates on the receiver.
    pub fn send_direct_contact_card_update(
        command_id: impl Into<String>,
        recipient: MemberId,
        contact_card: Vec<u8>,
        issued_at_ms: u64,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::ContactCardUpdate(
                    proto::DirectContactCardUpdate {
                        contact_card,
                        issued_at_ms,
                    },
                )),
            },
            Vec::new(),
        )
    }

    /// The first message to someone who has not added this client yet. It
    /// carries this client's own card, so the recipient can see who is asking.
    pub fn send_direct_message_request(
        command_id: impl Into<String>,
        recipient: MemberId,
        text: impl Into<String>,
        sender_timestamp_ms: i64,
        sender_contact_card: Vec<u8>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::Message(
                    proto::DirectMessage {
                        text: text.into(),
                        reply_snippet: String::new(),
                        sender_timestamp_ms,
                        attachments: Vec::new(),
                        link_preview: None,
                    },
                )),
            },
            sender_contact_card,
        )
    }

    fn send_direct_application(
        command_id: String,
        recipient: MemberId,
        application: proto::DirectApplication,
        sender_contact_card: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id,
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: recipient.as_bytes().to_vec(),
                application: Some(application),
                local_only: false,
                sender_contact_card,
            }),
        )
    }

    /// Adds or refreshes a contact from their encoded card. If no chat with
    /// them exists, this sends them a KeyPackage.
    pub fn register_pairwise_contact(
        command_id: impl Into<String>,
        contact_card: Vec<u8>,
        relay_url: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::register_pairwise_contact_with_relationship(
            command_id,
            contact_card,
            relay_url,
            proto::PairwiseRelationship::Contact,
        )
    }

    pub fn register_pairwise_contact_with_relationship(
        command_id: impl Into<String>,
        contact_card: Vec<u8>,
        relay_url: impl Into<String>,
        relationship: proto::PairwiseRelationship,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RegisterPairwiseContact(proto::RegisterPairwiseContact {
                contact_card,
                relay_url: relay_url.into(),
                relationship: relationship as i32,
                own_relay_urls: Vec::new(),
            }),
        )
    }

    pub fn set_pairwise_relationship(
        command_id: impl Into<String>,
        member: MemberId,
        relationship: proto::PairwiseRelationship,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SetPairwiseRelationship(proto::SetPairwiseRelationship {
                member_id: member.as_bytes().to_vec(),
                relationship: relationship as i32,
            }),
        )
    }

    pub fn remove_pairwise_contact(
        command_id: impl Into<String>,
        member: MemberId,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RemovePairwiseContact(proto::RemovePairwiseContact {
                member_id: member.as_bytes().to_vec(),
                block: false,
            }),
        )
    }

    pub fn block_pairwise_contact(
        command_id: impl Into<String>,
        member: MemberId,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RemovePairwiseContact(proto::RemovePairwiseContact {
                member_id: member.as_bytes().to_vec(),
                block: true,
            }),
        )
    }

    pub fn unblock_pairwise_contact(
        command_id: impl Into<String>,
        member: MemberId,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::UnblockPairwiseContact(proto::UnblockPairwiseContact {
                member_id: member.as_bytes().to_vec(),
            }),
        )
    }

    pub fn send_pairwise_control(
        command_id: impl Into<String>,
        recipient_identity: SigningPublicKey,
        content_kind: proto::OutboundKind,
        payload: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendPairwiseControl(proto::SendPairwiseControl {
                recipient_identity: recipient_identity.to_vec(),
                content_kind: content_kind as i32,
                payload,
            }),
        )
    }
}
