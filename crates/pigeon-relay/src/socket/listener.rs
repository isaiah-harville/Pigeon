// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::io;

use tokio::net::{TcpListener, TcpSocket, lookup_host};

/// What the kernel may buffer for one connection in each direction. Left to
/// itself, Linux lets a buffer grow to several megabytes for a client that is
/// not reading, or that the relay is not reading from, and counts it against
/// the relay's container. Linux reserves twice this value.
const KERNEL_BUFFER_BYTES: u32 = 128 * 1024;
const BACKLOG: u32 = 1024;

/// Listens on the first address `bind_addr` resolves to that works. Accepted
/// connections inherit the buffer sizes.
pub async fn listen(bind_addr: &str) -> io::Result<TcpListener> {
    let mut failure = io::Error::new(io::ErrorKind::InvalidInput, "resolves to no address");
    for address in lookup_host(bind_addr).await? {
        let socket = if address.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        #[cfg(unix)]
        socket.set_reuseaddr(true)?;
        socket.set_send_buffer_size(KERNEL_BUFFER_BYTES)?;
        socket.set_recv_buffer_size(KERNEL_BUFFER_BYTES)?;
        match socket.bind(address).and_then(|()| socket.listen(BACKLOG)) {
            Ok(listener) => return Ok(listener),
            Err(error) => failure = error,
        }
    }
    Err(failure)
}
