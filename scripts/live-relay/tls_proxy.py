"""Terminate TLS on localhost:<listen> and forward bytes to 127.0.0.1:<target>.

The app connects to relays only over TLS, and pigeon-relay expects a reverse
proxy in front of it to terminate TLS. Used by scripts/live-relay-test.sh.

Usage: tls_proxy.py <listen-port> <target-port> <cert.pem> <key.pem>
"""

import asyncio
import ssl
import sys


async def pipe(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except (ConnectionError, ssl.SSLError):
        pass
    finally:
        writer.close()


async def serve(listen_port: int, target_port: int, cert: str, key: str) -> None:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)

    async def handle(
        client_reader: asyncio.StreamReader, client_writer: asyncio.StreamWriter
    ) -> None:
        try:
            upstream_reader, upstream_writer = await asyncio.open_connection(
                "127.0.0.1", target_port
            )
        except OSError:
            client_writer.close()
            return
        await asyncio.gather(
            pipe(client_reader, upstream_writer), pipe(upstream_reader, client_writer)
        )

    server = await asyncio.start_server(
        handle, ["127.0.0.1", "::1"], listen_port, ssl=context
    )
    print(f"tls proxy listening on {listen_port}", flush=True)
    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: tls_proxy.py <listen-port> <target-port> <cert.pem> <key.pem>")
    asyncio.run(serve(int(sys.argv[1]), int(sys.argv[2]), sys.argv[3], sys.argv[4]))
