use prost::Message;

use pigeon_core::{
    Error, MAX_CLIENT_COMMAND_BYTES, MAX_DIRECT_MESSAGE_BYTES, MAX_GROUP_MEMBERS,
    decode_client_command, wire_proto,
};

#[test]
fn oversized_command_is_rejected_before_protobuf_decode() {
    let bytes = vec![0u8; MAX_CLIENT_COMMAND_BYTES + 1];
    assert!(matches!(
        decode_client_command(&bytes),
        Err(Error::ResourceLimit("client command bytes"))
    ));
}

#[test]
fn excessive_repeated_members_are_rejected_after_bounded_decode() {
    let command = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: "command-1".into(),
        body: Some(wire_proto::client_command::Body::CreateGroup(
            wire_proto::CreateGroup {
                name: "Friends".into(),
                member_identities: vec![vec![7u8; 32]; MAX_GROUP_MEMBERS + 1],
                relay_url: "https://relay.example".into(),
                mesh_enabled: false,
                coordinator_public_key: pigeon_core::SigningKeypair::from_seed(&[60; 32])
                    .public_key()
                    .to_vec(),
            },
        )),
    };

    assert!(matches!(
        decode_client_command(&command.encode_to_vec()),
        Err(Error::ResourceLimit("group members"))
    ));
}

#[test]
fn unsupported_command_version_fails_explicitly() {
    let command = wire_proto::ClientCommand {
        version: 1,
        command_id: "command-1".into(),
        body: None,
    };
    assert!(matches!(
        decode_client_command(&command.encode_to_vec()),
        Err(Error::UnsupportedVersion {
            kind: "command",
            version: 1
        })
    ));
}

#[test]
fn oversized_direct_message_is_rejected_before_crypto_state_changes() {
    let command = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: "direct-1".into(),
        body: Some(wire_proto::client_command::Body::SendDirectApplication(
            wire_proto::SendDirectApplication {
                recipient_member_id: vec![7; 48],
                application: Some(wire_proto::DirectApplication {
                    application_id: "message-1".into(),
                    body: Some(wire_proto::direct_application::Body::Message(
                        wire_proto::DirectMessage {
                            text: "x".repeat(MAX_DIRECT_MESSAGE_BYTES + 1),
                            reply_snippet: String::new(),
                            sender_timestamp_ms: 1,
                            attachments: Vec::new(),
                            link_preview: None,
                        },
                    )),
                }),
                local_only: false,
                sender_contact_card: Vec::new(),
            },
        )),
    };

    assert!(matches!(
        decode_client_command(&command.encode_to_vec()),
        Err(Error::ResourceLimit("direct message text"))
    ));
}
