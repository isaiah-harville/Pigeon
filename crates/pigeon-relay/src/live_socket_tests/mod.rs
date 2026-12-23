// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! End-to-end tests over real WebSockets against a running relay router.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::{Value, json};

use crate::app::{self, AppState};
use crate::config::RelayConfig;

mod blob;
mod budget;
mod group;
mod group_signal;
mod mailbox;
mod mailbox_delivery;
mod outbound;
mod proxy;
mod replaced;
mod storage;
mod welcome;

pub(super) fn config(directory: &tempfile::TempDir) -> RelayConfig {
    let mut config = RelayConfig::from_env().unwrap();
    config.bind_addr = "127.0.0.1:0".into();
    config.state_dir = directory.path().to_path_buf();
    config.coordinator_signing_seed = Some([8; 32]);
    config.group.max_groups = 4;
    config.group.max_entries_per_group = 1024;
    config.group.max_total_bytes = 1024 * 1024;
    config.group.max_fetch_batch_bytes = 1024 * 1024;
    config.coordinator.max_logs = 4;
    config.coordinator.max_candidates_per_log = 1024;
    config.coordinator.max_candidates_per_epoch = 1024;
    config.coordinator.max_candidates_per_capability_per_epoch = 1024;
    config.coordinator.max_total_bytes = 1024 * 1024;
    config
}

pub(super) async fn start(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = crate::socket::listen("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app::router(state)).await.unwrap();
    });
    (address, task)
}

pub(super) struct Socket(TcpStream);

impl Socket {
    pub(super) fn connect_path(
        address: SocketAddr,
        path: &str,
        min_version: u32,
        max_version: u32,
    ) -> Self {
        let mut socket = Self::upgrade(address, path);
        socket.send(json!({"type":"hello","min_protocol_version":min_version,"max_protocol_version":max_version}));
        assert_eq!(socket.receive()["type"], "compatible");
        socket
    }

    pub(super) fn upgrade(address: SocketAddr, path: &str) -> Self {
        let (socket, status) = Self::upgrade_with(address, path, "");
        assert_eq!(status, 101);
        socket
    }

    /// Asks for an upgrade with extra `headers` lines and returns the status.
    pub(super) fn upgrade_with(address: SocketAddr, path: &str, headers: &str) -> (Self, u16) {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\nSec-WebSocket-Version: 13\r\n{headers}\r\n").as_bytes()).unwrap();
        let mut response = Vec::new();
        while !response.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            response.push(byte[0]);
        }
        let status = std::str::from_utf8(&response[9..12]).unwrap();
        (Self(stream), status.parse().unwrap())
    }

    pub(super) fn send(&mut self, value: Value) {
        self.send_text(&value.to_string());
    }

    pub(super) fn send_text(&mut self, text: &str) {
        self.try_send_text(text).unwrap();
    }

    /// Sends a frame the relay may refuse mid-write, so a reset is not an
    /// error here; `expect_closed` checks the outcome.
    pub(super) fn try_send_text(&mut self, text: &str) -> std::io::Result<()> {
        self.try_send_partial(text.len(), text.as_bytes())
    }

    /// Writes the header of a text frame announcing `announced` payload bytes,
    /// then only `payload`, so the relay holds a partly received message.
    pub(super) fn try_send_partial(
        &mut self,
        announced: usize,
        payload: &[u8],
    ) -> std::io::Result<()> {
        self.write_frame(0x81, announced, payload)
    }

    pub(super) fn try_send_binary(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.write_frame(0x82, payload.len(), payload)
    }

    /// Sends a ping and reads its pong.
    pub(super) fn ping(&mut self) {
        self.write_frame(0x89, 0, &[]).unwrap();
        assert_eq!(self.read_frame().0, 0x0a);
    }

    fn write_frame(&mut self, head: u8, announced: usize, payload: &[u8]) -> std::io::Result<()> {
        let mut frame = vec![head];
        match announced {
            0..=125 => frame.push(0x80 | announced as u8),
            126..=65535 => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(announced as u16).to_be_bytes());
            }
            _ => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(announced as u64).to_be_bytes());
            }
        }
        let mask = [17, 29, 43, 59];
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % 4]),
        );
        self.0.write_all(&frame)
    }

    /// The relay dropped the connection: end of stream, a reset, or a close
    /// frame, and no other reply.
    pub(super) fn expect_closed(&mut self) {
        let mut byte = [0];
        match self.0.read(&mut byte) {
            Ok(0) => {}
            Ok(_) => assert_eq!(byte[0] & 0x0f, 8, "expected the relay to close"),
            Err(error) => assert!(
                matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                ),
                "expected the relay to close, got {error}"
            ),
        }
    }

    pub(super) fn receive(&mut self) -> Value {
        let (opcode, body) = self.read_frame();
        assert_eq!(opcode, 1, "expected a text frame");
        serde_json::from_slice(&body).unwrap()
    }

    pub(super) fn receive_binary(&mut self) -> Vec<u8> {
        let (opcode, body) = self.read_frame();
        assert_eq!(opcode, 2, "expected a binary frame");
        body
    }

    /// The next message, put together from its fragments.
    fn read_frame(&mut self) -> (u8, Vec<u8>) {
        let (mut last, opcode, mut message) = self.read_fragment();
        while !last {
            let (is_last, continuation, fragment) = self.read_fragment();
            assert_eq!(continuation, 0, "expected a continuation frame");
            message.extend(fragment);
            last = is_last;
        }
        (opcode, message)
    }

    /// One WebSocket frame: whether it is its message's last, its opcode, and
    /// its payload.
    pub(super) fn read_fragment(&mut self) -> (bool, u8, Vec<u8>) {
        let mut head = [0; 2];
        self.0.read_exact(&mut head).unwrap();
        let size = match head[1] & 0x7f {
            126 => {
                let mut bytes = [0; 2];
                self.0.read_exact(&mut bytes).unwrap();
                u16::from_be_bytes(bytes) as usize
            }
            127 => {
                let mut bytes = [0; 8];
                self.0.read_exact(&mut bytes).unwrap();
                u64::from_be_bytes(bytes) as usize
            }
            size => size as usize,
        };
        let mut body = vec![0; size];
        self.0.read_exact(&mut body).unwrap();
        (head[0] & 0x80 != 0, head[0] & 0x0f, body)
    }

    pub(super) fn expect_no_frame(&mut self) {
        self.0
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut byte = [0];
        let result = self.0.read(&mut byte);
        assert!(
            matches!(result, Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock || error.kind() == std::io::ErrorKind::TimedOut)
        );
        self.0
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
    }
}
