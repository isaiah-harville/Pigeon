# pigeonwire

Pigeon's end-to-end encrypted messaging client for Python servers, bots, and
scripts. You import it as `pigeon`. It wraps the `pigeon-client` Rust crate
through UniFFI, so it speaks the same protocol as the Pigeon app, the `pigeon`
terminal client, and the Swift SDK.

The [Python quickstart](https://docs.pigeonwire.app/pigeon-client/python/)
shows how to open a vault, record events, and send a message.

Pigeon is pre-release and has not had an independent security audit.

## Build and test

You need `rustup` and `uv`. From this directory:

```sh
uv build --wheel          # builds the wheel with the size-tuned `sdk` Cargo profile
uv run pytest             # offline tests; the quickstart test skips without a relay
```

`scripts/e2e.sh --python`, from the repository root, runs the quickstart test
against a local relay.

## License

[MPL-2.0](LICENSE).
