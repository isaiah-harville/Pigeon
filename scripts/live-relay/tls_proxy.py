"""Terminate TLS on localhost:<listen> and forward bytes to 127.0.0.1:<target>.

The app connects to relays only over TLS, and pigeon-relay expects a reverse
proxy in front of it to terminate TLS. Used by scripts/live-relay-test.sh and
the pigeon-e2e harness. `--only-group` limits the key exchange to one group,
such as `prime256v1`, to act like a relay behind a classical-only TLS proxy.
Prints how many connections the relay holds each time one opens or closes.

Usage: tls_proxy.py <listen-port> <target-port> <cert.pem> <key.pem> [--only-group <name>]
"""

import argparse
import asyncio
import ssl


async def pipe(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except (ConnectionError, ssl.SSLError):
        pass
    finally:
        writer.close()


async def serve(
    listen_port: int, target_port: int, cert: str, key: str, only_group: str | None
) -> None:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    if only_group:
        context.set_ecdh_curve(only_group)

    held = 0

    def count(change: int) -> None:
        nonlocal held
        held += change
        print(f"relay connections: {held}", flush=True)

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
        count(1)
        # Both ways end only once the relay has closed its side too.
        await asyncio.gather(
            pipe(client_reader, upstream_writer), pipe(upstream_reader, client_writer)
        )
        count(-1)

    server = await asyncio.start_server(
        handle, ["127.0.0.1", "::1"], listen_port, ssl=context
    )
    print(f"tls proxy listening on {listen_port}", flush=True)
    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Terminate TLS in front of a relay.")
    parser.add_argument("listen_port", type=int)
    parser.add_argument("target_port", type=int)
    parser.add_argument("cert")
    parser.add_argument("key")
    parser.add_argument("--only-group", help="offer only this key exchange group")
    args = parser.parse_args()
    asyncio.run(
        serve(args.listen_port, args.target_port, args.cert, args.key, args.only_group)
    )
