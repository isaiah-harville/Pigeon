# Golden device lists

A host's directory server signs the list of each account's devices
([ADR 0018](../../../docs/adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)).
These files are the contract for that server, in any language. The schema is
`crates/pigeon-core/proto/pigeon/wire/v1/person.proto`.

Every key here is a published test key. Never pin one.

| File | What it holds |
| --- | --- |
| `keys.json` | The directory's name, and the seed and public key of its current and next signing keys |
| `accepted-*.json` | A list, its encoding, and its signature. `body` is the encoded `DeviceList`, and `signed_list` is the `SignedDeviceList` a server hands out. |
| `accepted-signed-by-go.json` | The body of `accepted-two-devices.json`, signed by Go 1.27's `crypto/mldsa` with fresh randomness |
| `refused-*.json` | A `signed_list` that clients refuse, and why |

Byte strings are hex. A contact card is what a device uploads. The server
stores those bytes and does not need to read them, except for the 48-byte member
id it sorts by.

## Signing

The signature is ML-DSA-65 over `"pigeon.device-list.v1" || body`, with an empty
context. A signature with fresh randomness is as good as
`deterministic_signature`.

Encode and sign each version once, store the bytes, and serve those bytes.
Clients name a list by the SHA-256 of its body, so two encodings of one version
look like two lists. To move to the next key, sign the same body with it. The
version, digest, and person ids stay the same.

`../go/` is a sample in Go, and `sdks/python/tests/directory_server.py` is the same in
Python. [Give each account several devices](../../../crates/pigeon-client/docs/directory.md)
explains them.

## Who checks what

`crates/pigeon-core/tests/device_list_corpus.rs` checks that the core signs and
accepts every accepted list, refuses every refused one, and names every file.
The Go sample's tests (`go -C proto/directory/go test ./...`) and
`sdks/python/tests/test_directory_server.py` make the same bytes for every accepted list.

To change a case, edit it there and run:

```sh
PIGEON_WRITE_CORPUS=1 cargo test -p pigeon-core --test device_list_corpus
```

`accepted-signed-by-go.json` is not rewritten. If the body of
`accepted-two-devices.json` changes, sign it again with Go.
