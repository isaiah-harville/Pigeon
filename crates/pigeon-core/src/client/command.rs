use prost::Message;

use crate::Error;
use crate::wire::{self, PROTOCOL_VERSION, proto};

mod directory;
mod group;
mod linking;
mod pairwise;

#[derive(Clone, Debug)]
pub struct ClientCommand {
    pub(crate) inner: proto::ClientCommand,
}

impl ClientCommand {
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        Ok(Self {
            inner: wire::decode_client_command(bytes)?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        self.inner.encode_to_vec()
    }

    pub(crate) fn body(&self) -> Result<&proto::client_command::Body, Error> {
        self.inner.body.as_ref().ok_or(Error::MalformedBundle)
    }

    pub fn command_id(&self) -> &str {
        &self.inner.command_id
    }

    pub fn acknowledge_effects(
        command_id: impl Into<String>,
        outbound_item_ids: Vec<String>,
        event_ids: Vec<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids,
                event_ids,
            }),
        )
    }

    fn from_body(command_id: String, body: proto::client_command::Body) -> Result<Self, Error> {
        let inner = proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id,
            body: Some(body),
        };
        wire::validate_client_command(&inner)?;
        Ok(Self { inner })
    }
}
