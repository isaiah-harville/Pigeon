mod content;

pub use content::{AuthenticatedGroupMessage, GroupCiphertext};
pub(crate) use content::{decode_content, encode_content};

use crate::Error;
use crate::attachment::{AttachmentPointer, check_message_attachments, parse_attachments};
use crate::identity::SigningPublicKey;
use crate::message_change::MAX_READ_RECEIPT_IDS;
use crate::wire::{
    MAX_GROUP_ACKNOWLEDGEMENT_BATCH, MAX_GROUP_APPLICATION_BYTES, MAX_MLS_OBJECT_BYTES,
    MAX_REACTION_BYTES, fixed, proto, validate_link_preview,
};

pub const GROUP_MESSAGE_ID_BYTES: usize = 16;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct GroupMessageId([u8; GROUP_MESSAGE_ID_BYTES]);

impl GroupMessageId {
    pub fn from_bytes(bytes: [u8; GROUP_MESSAGE_ID_BYTES]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; GROUP_MESSAGE_ID_BYTES] {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GroupApplication {
    Text {
        body: Vec<u8>,
        reply_to: Option<GroupMessageId>,
        attachments: Vec<AttachmentPointer>,
        sender_timestamp_ms: i64,
        link_preview: Option<proto::LinkPreview>,
    },
    Reaction {
        target: GroupMessageId,
        reaction: String,
        sender_timestamp_ms: i64,
    },
    Acknowledgement {
        messages: Vec<AcknowledgedMessage>,
    },
    RecoveryControl {
        kind: RecoveryControlKind,
        recipient: Option<Box<SigningPublicKey>>,
        payload: Vec<u8>,
    },
    /// The full new text of `target`. Members accept it only from the
    /// original's sender (`check_message_change`).
    Edit {
        target: GroupMessageId,
        body: Vec<u8>,
        sender_timestamp_ms: i64,
    },
    Deletion {
        target: GroupMessageId,
        sender_timestamp_ms: i64,
    },
    ReadReceipt {
        messages: Vec<AcknowledgedMessage>,
    },
    Typing {
        typing: bool,
    },
    /// Asks the admins to change a person's devices (policy version 5).
    #[doc(hidden)]
    DeviceRequest(proto::GroupDeviceRequest),
    #[doc(hidden)]
    DeviceWelcome(proto::GroupDeviceWelcome),
    #[doc(hidden)]
    Upgrade(proto::GroupUpgradeNote),
}

/// One received message covered by a batched delivery receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AcknowledgedMessage {
    pub original_sender: SigningPublicKey,
    pub message_id: GroupMessageId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryControlKind {
    Proposal,
    Endorsement,
    Candidate,
}

impl GroupApplication {
    /// A chat message. `body` may be empty only when there is at least one
    /// attachment.
    pub fn text(
        body: Vec<u8>,
        reply_to: Option<GroupMessageId>,
        attachments: Vec<AttachmentPointer>,
        sender_timestamp_ms: i64,
    ) -> Self {
        Self::Text {
            body,
            reply_to,
            attachments,
            sender_timestamp_ms,
            link_preview: None,
        }
    }

    pub fn reaction(
        target: GroupMessageId,
        reaction: impl Into<String>,
        sender_timestamp_ms: i64,
    ) -> Self {
        Self::Reaction {
            target,
            reaction: reaction.into(),
            sender_timestamp_ms,
        }
    }

    pub fn acknowledgements(messages: Vec<AcknowledgedMessage>) -> Result<Self, Error> {
        check_acknowledgement_batch(messages.len())?;
        Ok(Self::Acknowledgement { messages })
    }

    /// `body` may be empty; the members check it against the original.
    pub fn edit(target: GroupMessageId, body: Vec<u8>, sender_timestamp_ms: i64) -> Self {
        Self::Edit {
            target,
            body,
            sender_timestamp_ms,
        }
    }

    pub fn deletion(target: GroupMessageId, sender_timestamp_ms: i64) -> Self {
        Self::Deletion {
            target,
            sender_timestamp_ms,
        }
    }

    pub fn read_receipt(messages: Vec<AcknowledgedMessage>) -> Result<Self, Error> {
        check_read_receipt(messages.len())?;
        Ok(Self::ReadReceipt { messages })
    }

    pub fn typing(typing: bool) -> Self {
        Self::Typing { typing }
    }

    pub fn recovery_control(
        kind: RecoveryControlKind,
        recipient: Option<SigningPublicKey>,
        payload: Vec<u8>,
    ) -> Self {
        Self::RecoveryControl {
            kind,
            recipient: recipient.map(Box::new),
            payload,
        }
    }

    pub fn text_body(&self) -> Option<&[u8]> {
        match self {
            Self::Text { body, .. } => Some(body),
            _ => None,
        }
    }

    fn sender_timestamp_ms(&self) -> i64 {
        match self {
            Self::Text {
                sender_timestamp_ms,
                ..
            }
            | Self::Reaction {
                sender_timestamp_ms,
                ..
            }
            | Self::Edit {
                sender_timestamp_ms,
                ..
            }
            | Self::Deletion {
                sender_timestamp_ms,
                ..
            } => *sender_timestamp_ms,
            Self::Acknowledgement { .. }
            | Self::RecoveryControl { .. }
            | Self::ReadReceipt { .. }
            | Self::Typing { .. }
            | Self::DeviceRequest(_)
            | Self::DeviceWelcome(_)
            | Self::Upgrade(_) => 0,
        }
    }

    fn into_proto(self) -> Result<proto::group_application_content::Body, Error> {
        use proto::group_application_content::Body;
        match self {
            Self::Text {
                body,
                reply_to,
                attachments,
                link_preview,
                ..
            } => {
                let attachments = attachments
                    .iter()
                    .map(AttachmentPointer::to_proto)
                    .collect::<Vec<_>>();
                check_text(&body, &attachments, link_preview.as_ref())?;
                check_message_attachments(&attachments)?;
                Ok(Body::Text(proto::GroupText {
                    body,
                    reply_to_message_id: reply_to
                        .map(|id| id.as_bytes().to_vec())
                        .unwrap_or_default(),
                    attachments,
                    link_preview,
                }))
            }
            Self::Reaction {
                target, reaction, ..
            } => {
                check_reaction(&reaction)?;
                Ok(Body::Reaction(proto::GroupReaction {
                    target_message_id: target.as_bytes().to_vec(),
                    reaction,
                }))
            }
            Self::Acknowledgement { messages } => {
                check_acknowledgement_batch(messages.len())?;
                Ok(Body::Acknowledgement(proto::GroupAcknowledgement {
                    messages: acknowledged_to_proto(messages),
                }))
            }
            Self::Edit { target, body, .. } => {
                check_edit(&body)?;
                Ok(Body::Edit(proto::GroupEdit {
                    target_message_id: target.as_bytes().to_vec(),
                    body,
                }))
            }
            Self::Deletion { target, .. } => Ok(Body::Deletion(proto::GroupDeletion {
                target_message_id: target.as_bytes().to_vec(),
            })),
            Self::ReadReceipt { messages } => {
                check_read_receipt(messages.len())?;
                Ok(Body::ReadReceipt(proto::GroupReadReceipt {
                    messages: acknowledged_to_proto(messages),
                }))
            }
            Self::Typing { typing } => Ok(Body::Typing(proto::GroupTyping { typing })),
            Self::DeviceRequest(request) => Ok(Body::DeviceRequest(request)),
            Self::DeviceWelcome(welcome) => Ok(Body::DeviceWelcome(welcome)),
            Self::Upgrade(note) => Ok(Body::Upgrade(note)),
            Self::RecoveryControl {
                kind,
                recipient,
                payload,
            } => {
                if payload.is_empty() || payload.len() > MAX_MLS_OBJECT_BYTES {
                    return Err(Error::ResourceLimit("group recovery control bytes"));
                }
                Ok(Body::RecoveryControl(proto::GroupRecoveryControl {
                    kind: kind.to_proto() as i32,
                    recipient_identity: recipient.map(|key| key.to_vec()).unwrap_or_default(),
                    payload,
                }))
            }
        }
    }

    fn from_proto(
        body: proto::group_application_content::Body,
        sender_timestamp_ms: i64,
    ) -> Result<Self, Error> {
        use proto::group_application_content::Body;
        match body {
            Body::Text(text) => {
                check_text(&text.body, &text.attachments, text.link_preview.as_ref())?;
                let reply_to = optional_message_id(&text.reply_to_message_id)?;
                Ok(Self::Text {
                    attachments: parse_attachments(&text.attachments)?,
                    body: text.body,
                    reply_to,
                    sender_timestamp_ms,
                    link_preview: text.link_preview,
                })
            }
            Body::Reaction(reaction) => {
                check_reaction(&reaction.reaction)?;
                Ok(Self::Reaction {
                    target: message_id(&reaction.target_message_id)?,
                    reaction: reaction.reaction,
                    sender_timestamp_ms,
                })
            }
            Body::Acknowledgement(acknowledgement) => {
                check_acknowledgement_batch(acknowledgement.messages.len())?;
                Ok(Self::Acknowledgement {
                    messages: acknowledged_from_proto(&acknowledgement.messages)?,
                })
            }
            Body::Edit(edit) => {
                check_edit(&edit.body)?;
                Ok(Self::Edit {
                    target: message_id(&edit.target_message_id)?,
                    body: edit.body,
                    sender_timestamp_ms,
                })
            }
            Body::Deletion(deletion) => Ok(Self::Deletion {
                target: message_id(&deletion.target_message_id)?,
                sender_timestamp_ms,
            }),
            Body::ReadReceipt(receipt) => {
                check_read_receipt(receipt.messages.len())?;
                Ok(Self::ReadReceipt {
                    messages: acknowledged_from_proto(&receipt.messages)?,
                })
            }
            Body::Typing(typing) => Ok(Self::Typing {
                typing: typing.typing,
            }),
            Body::DeviceRequest(request) => Ok(Self::DeviceRequest(request)),
            Body::DeviceWelcome(welcome) => Ok(Self::DeviceWelcome(welcome)),
            Body::Upgrade(note) => Ok(Self::Upgrade(note)),
            Body::RecoveryControl(control) => {
                if control.payload.is_empty() || control.payload.len() > MAX_MLS_OBJECT_BYTES {
                    return Err(Error::ResourceLimit("group recovery control bytes"));
                }
                let recipient = if control.recipient_identity.is_empty() {
                    None
                } else {
                    Some(Box::new(
                        SigningPublicKey::from_bytes(&control.recipient_identity)
                            .map_err(|_| Error::Serialization)?,
                    ))
                };
                Ok(Self::RecoveryControl {
                    kind: RecoveryControlKind::from_proto(control.kind)?,
                    recipient,
                    payload: control.payload,
                })
            }
        }
    }
}

impl RecoveryControlKind {
    fn to_proto(self) -> proto::GroupRecoveryControlKind {
        match self {
            Self::Proposal => proto::GroupRecoveryControlKind::Proposal,
            Self::Endorsement => proto::GroupRecoveryControlKind::Endorsement,
            Self::Candidate => proto::GroupRecoveryControlKind::Candidate,
        }
    }

    fn from_proto(value: i32) -> Result<Self, Error> {
        match proto::GroupRecoveryControlKind::try_from(value)
            .map_err(|_| Error::MalformedBundle)?
        {
            proto::GroupRecoveryControlKind::Proposal => Ok(Self::Proposal),
            proto::GroupRecoveryControlKind::Endorsement => Ok(Self::Endorsement),
            proto::GroupRecoveryControlKind::Candidate => Ok(Self::Candidate),
            proto::GroupRecoveryControlKind::Unspecified => Err(Error::MalformedBundle),
        }
    }
}

fn message_id(bytes: &[u8]) -> Result<GroupMessageId, Error> {
    Ok(GroupMessageId::from_bytes(fixed(
        bytes,
        Error::Serialization,
    )?))
}

fn optional_message_id(bytes: &[u8]) -> Result<Option<GroupMessageId>, Error> {
    if bytes.is_empty() {
        Ok(None)
    } else {
        message_id(bytes).map(Some)
    }
}

fn check_text(
    body: &[u8],
    attachments: &[proto::AttachmentPointer],
    link_preview: Option<&proto::LinkPreview>,
) -> Result<(), Error> {
    if body.len() > MAX_GROUP_APPLICATION_BYTES {
        return Err(Error::ResourceLimit("group text bytes"));
    }
    if body.is_empty() && attachments.is_empty() {
        return Err(Error::MalformedBundle);
    }
    let text = utf8(body)?;
    if let Some(preview) = link_preview {
        validate_link_preview(preview, text, attachments)?;
    }
    Ok(())
}

fn utf8(body: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(body).map_err(|_| Error::MalformedBundle)
}

fn check_reaction(reaction: &str) -> Result<(), Error> {
    if reaction.len() > MAX_REACTION_BYTES {
        return Err(Error::ResourceLimit("group reaction bytes"));
    }
    Ok(())
}

fn check_edit(body: &[u8]) -> Result<(), Error> {
    if body.len() > MAX_GROUP_APPLICATION_BYTES {
        return Err(Error::ResourceLimit("group edit bytes"));
    }
    utf8(body).map(|_| ())
}

fn check_acknowledgement_batch(len: usize) -> Result<(), Error> {
    check_batch(
        len,
        MAX_GROUP_ACKNOWLEDGEMENT_BATCH,
        "group acknowledgement batch",
    )
}

fn check_read_receipt(len: usize) -> Result<(), Error> {
    check_batch(len, MAX_READ_RECEIPT_IDS, "group read receipt batch")
}

fn check_batch(len: usize, maximum: usize, label: &'static str) -> Result<(), Error> {
    if len == 0 || len > maximum {
        return Err(Error::ResourceLimit(label));
    }
    Ok(())
}

fn acknowledged_to_proto(
    messages: Vec<AcknowledgedMessage>,
) -> Vec<proto::GroupAcknowledgedMessage> {
    messages
        .into_iter()
        .map(|message| proto::GroupAcknowledgedMessage {
            original_sender_identity: message.original_sender.to_vec(),
            message_id: message.message_id.as_bytes().to_vec(),
        })
        .collect()
}

fn acknowledged_from_proto(
    messages: &[proto::GroupAcknowledgedMessage],
) -> Result<Vec<AcknowledgedMessage>, Error> {
    messages
        .iter()
        .map(|message| {
            Ok(AcknowledgedMessage {
                original_sender: SigningPublicKey::from_bytes(&message.original_sender_identity)
                    .map_err(|_| Error::Serialization)?,
                message_id: message_id(&message.message_id)?,
            })
        })
        .collect()
}
