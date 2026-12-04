use super::ClientCommand;
use crate::Error;
use crate::identity::SigningPublicKey;
use crate::wire::{self, PROTOCOL_VERSION, proto};

impl ClientCommand {
    pub fn send_direct_text(
        command_id: impl Into<String>,
        recipient_identity: SigningPublicKey,
        text: impl Into<String>,
        reply_snippet: impl Into<String>,
        sender_timestamp_ms: i64,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient_identity,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::Message(
                    proto::DirectMessage {
                        text: text.into(),
                        reply_snippet: reply_snippet.into(),
                        sender_timestamp_ms,
                    },
                )),
            },
            Vec::new(),
        )
    }

    pub fn send_direct_acknowledgement(
        command_id: impl Into<String>,
        recipient_identity: SigningPublicKey,
        message_id: impl Into<String>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient_identity,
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
        recipient_identity: SigningPublicKey,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient_identity,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::ContactAcceptance(
                    proto::DirectContactAcceptance {},
                )),
            },
            Vec::new(),
        )
    }

    pub fn send_direct_message_request(
        command_id: impl Into<String>,
        recipient_identity: SigningPublicKey,
        text: impl Into<String>,
        sender_timestamp_ms: i64,
        sender_contact_card: Vec<u8>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::send_direct_application(
            command_id.clone(),
            recipient_identity,
            proto::DirectApplication {
                application_id: command_id,
                body: Some(proto::direct_application::Body::Message(
                    proto::DirectMessage {
                        text: text.into(),
                        reply_snippet: String::new(),
                        sender_timestamp_ms,
                    },
                )),
            },
            sender_contact_card,
        )
    }

    fn send_direct_application(
        command_id: String,
        recipient_identity: SigningPublicKey,
        application: proto::DirectApplication,
        sender_contact_card: Vec<u8>,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id,
            body: Some(proto::client_command::Body::SendDirectApplication(
                proto::SendDirectApplication {
                    recipient_identity: recipient_identity.to_vec(),
                    application: Some(application),
                    local_only: false,
                    sender_contact_card,
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    /// Durably creates the core-owned Olm account when absent. Its public
    /// signed prekey becomes available in [`crate::ClientSnapshot`] only after
    /// this command commits successfully.
    pub fn ensure_pairwise_account(command_id: impl Into<String>) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::EnsurePairwiseAccount(
                proto::EnsurePairwiseAccount {},
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    pub fn migrate_legacy_pairwise_state(
        command_id: impl Into<String>,
        account_state: Vec<u8>,
        fallback_key: [u8; 32],
        sessions: Vec<(SigningPublicKey, Vec<u8>)>,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::MigrateLegacyPairwiseState(
                proto::MigrateLegacyPairwiseState {
                    format_version: crate::wire::LEGACY_PAIRWISE_MIGRATION_VERSION,
                    account_state,
                    fallback_key: fallback_key.to_vec(),
                    sessions: sessions
                        .into_iter()
                        .map(|(remote_identity, state)| proto::LegacyPairwiseSession {
                            remote_identity: remote_identity.to_vec(),
                            state,
                        })
                        .collect(),
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    pub fn register_pairwise_contact(
        command_id: impl Into<String>,
        prekey_bundle: Vec<u8>,
        relay_url: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::register_pairwise_contact_with_relationship(
            command_id,
            prekey_bundle,
            relay_url,
            proto::PairwiseRelationship::Contact,
        )
    }

    pub fn register_pairwise_contact_with_relationship(
        command_id: impl Into<String>,
        prekey_bundle: Vec<u8>,
        relay_url: impl Into<String>,
        relationship: proto::PairwiseRelationship,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::RegisterPairwiseContact(
                proto::RegisterPairwiseContact {
                    prekey_bundle,
                    relay_url: relay_url.into(),
                    relationship: relationship as i32,
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    pub fn set_pairwise_relationship(
        command_id: impl Into<String>,
        identity: SigningPublicKey,
        relationship: proto::PairwiseRelationship,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::SetPairwiseRelationship(
                proto::SetPairwiseRelationship {
                    identity: identity.to_vec(),
                    relationship: relationship as i32,
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    pub fn remove_pairwise_contact(
        command_id: impl Into<String>,
        identity: SigningPublicKey,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::RemovePairwiseContact(
                proto::RemovePairwiseContact {
                    identity: identity.to_vec(),
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }

    pub fn send_pairwise_control(
        command_id: impl Into<String>,
        recipient_identity: SigningPublicKey,
        content_kind: proto::OutboundKind,
        payload: Vec<u8>,
    ) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: command_id.into(),
            body: Some(proto::client_command::Body::SendPairwiseControl(
                proto::SendPairwiseControl {
                    recipient_identity: recipient_identity.to_vec(),
                    content_kind: content_kind as i32,
                    payload,
                },
            )),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }
}
