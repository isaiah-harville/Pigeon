// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One short-lived `/blob/ws` socket per transfer. [`Link`] is the seam the
//! transfer logic runs over, so its tests drive an in-memory relay instead
//! of a network.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use pigeon_core::{BlobPutAuthorization, MAX_BLOB_BYTES};
use rustls::ClientConfig;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use super::wire::{self, ClientFrame, Locator, PROTOCOL_VERSION, Refusal, ServerFrame};
use crate::relay::{Socket, open};

/// How long one frame may take to send or arrive. A blob is up to 1 MiB, so
/// this is longer than the mailbox handshake deadline.
const FRAME_TIMEOUT: Duration = Duration::from_secs(60);

/// What the transfer logic asks a relay.
pub(crate) enum Request<'a> {
    PutMailbox {
        locator: Locator,
        recipient: [u8; 32],
        blob: &'a [u8],
    },
    PutGroup {
        locator: Locator,
        authorization: Box<BlobPutAuthorization>,
        readers: u32,
        blob: &'a [u8],
    },
    Get {
        locator: Locator,
    },
}

/// One relay reply, with a fetched blob's bytes already read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Stored(Locator),
    Blob(Locator, Vec<u8>),
    Missing(Locator),
    Refused(Option<Locator>, Refusal),
}

pub(crate) trait Link: Send {
    async fn send(&mut self, request: Request<'_>) -> Result<(), String>;
    async fn answer(&mut self) -> Result<Answer, String>;
}

/// Opens a negotiated [`Link`] to the relay a relay URL names.
pub(crate) trait Connector: Sync {
    type Link: Link;
    async fn connect(&self, relay_url: &str) -> Result<Self::Link, String>;
}

/// Real relays, over the client's post-quantum TLS.
pub(crate) struct TlsConnector {
    pub tls: Arc<ClientConfig>,
}

impl Connector for TlsConnector {
    type Link = SocketLink;

    async fn connect(&self, relay_url: &str) -> Result<SocketLink, String> {
        let endpoint =
            endpoint(relay_url).ok_or("the relay URL has no blob endpoint".to_string())?;
        let mut link = SocketLink(open(&endpoint, &self.tls, MAX_BLOB_BYTES).await?);
        link.write(Message::Text(ClientFrame::hello().to_json()))
            .await?;
        match link.frame().await? {
            ServerFrame::Compatible {
                protocol_version: PROTOCOL_VERSION,
            } => Ok(link),
            ServerFrame::Incompatible {
                min_protocol_version,
                max_protocol_version,
            } => Err(format!(
                "relay speaks blob protocol {min_protocol_version}–{max_protocol_version}, this client {PROTOCOL_VERSION}; one of them needs updating"
            )),
            _ => Err("relay did not negotiate the blob protocol".into()),
        }
    }
}

pub(crate) struct SocketLink(Socket);

impl SocketLink {
    async fn write(&mut self, message: Message) -> Result<(), String> {
        timeout(FRAME_TIMEOUT, self.0.send(message))
            .await
            .map_err(|_| "relay stopped reading".to_string())?
            .map_err(|error| error.to_string())
    }

    /// The next data frame, skipping control frames.
    async fn next_data(&mut self) -> Result<Message, String> {
        loop {
            let message = timeout(FRAME_TIMEOUT, self.0.next())
                .await
                .map_err(|_| "relay did not answer".to_string())?
                .ok_or("connection closed")?
                .map_err(|error| error.to_string())?;
            match message {
                Message::Text(_) | Message::Binary(_) => return Ok(message),
                Message::Close(_) => return Err("connection closed".into()),
                _ => {}
            }
        }
    }

    async fn frame(&mut self) -> Result<ServerFrame, String> {
        match self.next_data().await? {
            Message::Text(text) => wire::parse(&text),
            _ => Err("relay sent a blob where a reply belongs".into()),
        }
    }
}

impl Link for SocketLink {
    async fn send(&mut self, request: Request<'_>) -> Result<(), String> {
        let (frame, blob) = match request {
            Request::PutMailbox {
                locator,
                recipient,
                blob,
            } => (
                ClientFrame::put_mailbox(&locator, &recipient, blob.len()),
                Some(blob),
            ),
            Request::PutGroup {
                locator,
                authorization,
                readers,
                blob,
            } => (
                ClientFrame::put_group(&locator, &authorization, readers, blob.len()),
                Some(blob),
            ),
            Request::Get { locator } => (ClientFrame::get(&locator), None),
        };
        self.write(Message::Text(frame.to_json())).await?;
        if let Some(blob) = blob {
            self.write(Message::Binary(blob.to_vec())).await?;
        }
        Ok(())
    }

    async fn answer(&mut self) -> Result<Answer, String> {
        Ok(match self.frame().await? {
            ServerFrame::Stored { locator } => Answer::Stored(locator),
            ServerFrame::Missing { locator } => Answer::Missing(locator),
            ServerFrame::Error { locator, reason } => Answer::Refused(locator, reason),
            ServerFrame::Blob { locator, size } => {
                let Message::Binary(bytes) = self.next_data().await? else {
                    return Err("relay sent a reply where a blob belongs".into());
                };
                if bytes.len() as u64 != size {
                    return Err("relay sent a blob of the wrong length".into());
                }
                Answer::Blob(locator, bytes)
            }
            ServerFrame::Compatible { .. } | ServerFrame::Incompatible { .. } => {
                return Err("relay negotiated twice".into());
            }
        })
    }
}

/// `/blob/ws` on a relay URL's host, keeping its `ws` or `wss` scheme as
/// pointers and cards allow. `None` for any other scheme, credentials, a
/// fragment, or whitespace.
pub(crate) fn endpoint(relay_url: &str) -> Option<String> {
    let (scheme, rest) = relay_url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "ws" | "wss")
        || relay_url.contains('#')
        || relay_url.chars().any(char::is_whitespace)
    {
        return None;
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.is_empty() || authority.starts_with(':') || authority.contains('@') {
        return None;
    }
    Some(format!("{scheme}://{authority}/blob/ws"))
}

#[cfg(test)]
mod tests {
    use super::endpoint;

    #[test]
    fn the_blob_endpoint_is_on_the_relays_host() {
        assert_eq!(
            endpoint("wss://relay.example:8443/ws").as_deref(),
            Some("wss://relay.example:8443/blob/ws")
        );
        assert_eq!(
            endpoint("WS://127.0.0.1:9000").as_deref(),
            Some("ws://127.0.0.1:9000/blob/ws")
        );
        for refused in [
            "https://relay.example/ws",
            "wss://user@relay.example/ws",
            "wss:///ws",
            "wss://relay.example/ws#x",
            "wss://relay example/ws",
            "relay.example",
        ] {
            assert_eq!(endpoint(refused), None, "{refused}");
        }
    }
}
