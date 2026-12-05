# Diagnostic privacy

Pigeon diagnostics are a bounded, in-memory aid for local troubleshooting. They
must never contain plaintext, ciphertext, keys, fingerprints, contact names,
peer identifiers, relay addresses, payload sizes, raw errors, or message IDs.

App and session events use the closed `DiagnosticEvent` enum. Its cases have
no associated values, and each one renders a fixed string. Debug builds keep
every event. Release builds keep only the failures that are safe to show and
that a user can act on. The transports (BLE, local Wi-Fi, and relay) keep no
diagnostic buffer.

The Rust cryptography, mesh, and relay packages do not log per-message data or
addresses. At startup, the relay process may report its configuration state.
It must not print mailbox addresses, device tokens, envelope IDs, ciphertext,
or request bodies. Tests use synthetic identifiers and must not print secrets.
