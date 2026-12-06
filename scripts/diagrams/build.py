# /// script
# requires-python = ">=3.12"
# ///
"""Writes the How It Works diagrams as Excalidraw scenes in docs/diagrams/.

Each diagram is a short spec below. Run `uv run scripts/diagrams/build.py`,
open each scene in Excalidraw, and export it as SVG next to the scene (Export
image, background on, embed scene off). Then run
`uv run scripts/diagrams/build.py --annotate` to give each SVG the title and
description screen readers announce.
"""

import sys

from annotate import annotate
from changes import message_changes
from scene import MUTED, OUT, Scene, Sequence


def identity() -> Scene:
    s = Scene("pigeon_01_identity")
    s.title("Becoming contacts", "No accounts or phone numbers. You are your key pair.")
    alice = s.box(0, 0, 300, "Alice's phone", "device", h=70)
    bob = s.box(760, 0, 300, "Bob's phone", "device", h=70)
    ak = s.box(
        0, 110, 300, "Root identity key\nML-DSA-65, in the Keychain", "private", 18
    )
    bk = s.box(
        760, 110, 300, "Root identity key\nML-DSA-65, in the Keychain", "private", 18
    )
    s.connect(alice, ak)
    s.connect(bob, bk)
    ac = s.box(
        0,
        260,
        300,
        "Contact card (v4, ~132 bytes)\nmember id = SHA-384(root key)\nmailbox address = SHA-256(root key)\nname, up to 4 relays",
        "public",
        17,
    )
    bc = s.box(
        760,
        260,
        300,
        "Contact card (v4, ~132 bytes)\nmember id = SHA-384(root key)\nmailbox address = SHA-256(root key)\nname, up to 4 relays",
        "public",
        17,
    )
    s.connect(ak, ac, "hash the public key")
    s.connect(bk, bc, "hash the public key")
    s.connect(ac, bc, "scan QR codes, or share contact links", both=True)
    sn = s.box(
        330,
        470,
        400,
        "Safety number: 60 digits from both member ids, the same on both phones. "
        "Compare it in person to mark the contact verified.",
        "note",
        17,
    )
    s.connect(ac, sn, axis="v")
    s.connect(bc, sn, axis="v")
    s.text(
        0,
        640,
        "The card is public and unsigned. The member id commits to the key; "
        "opening the chat checks the real key against it.",
        16,
        MUTED,
        width=1060,
    )
    s.legend(0, 700)
    return s


def open_chat() -> Scene:
    s = Scene("pigeon_02_open_chat")
    s.title(
        "Opening a chat: a two-member MLS group",
        "One round trip. Bob's phone must be online once.",
    )
    q = Sequence(
        s,
        [
            ("a", "Alice", "device"),
            ("m", "Relay or Bluetooth", "relay"),
            ("b", "Bob", "device"),
        ],
    )
    q.note(["a"], "Alice scanned Bob's card: member id and mailbox")
    q.msg(
        "a",
        "m",
        "KeyPackage: Alice's public keys, signed by her root key, naming Bob's member id",
    )
    q.msg("m", "b", "KeyPackage")
    q.note(["b"], "Checks it names him. Creates the MLS group (suite 0x0051).")
    q.msg(
        "b", "m", "Welcome: group secrets sealed to Alice's KeyPackage with ML-KEM-768"
    )
    q.msg("m", "a", "Welcome")
    q.note(
        ["a"],
        "Member-id check: Bob's root key in the group must hash to the member id on the card",
        "private",
    )
    q.msg(
        "a",
        "b",
        "Messages Alice queued go out: AES-256-GCM, signed with ML-DSA-65",
        dashed=True,
    )
    q.note(
        ["a", "m", "b"],
        "Every message gets a fresh key from a one-way chain, deleted after use: forward secrecy.",
        "public",
    )
    q.finish()
    return s


def transports() -> Scene:
    s = Scene("pigeon_03_transports")
    s.title(
        "One lock, three couriers",
        "The same MLS ciphertext travels over whatever link is available.",
    )
    alice = s.box(0, 160, 220, "Alice's phone", "device", h=80)
    box = s.box(290, 160, 230, "MLS ciphertext\nAES-256-GCM", "private", 18, h=80)
    ble = s.box(
        620,
        0,
        330,
        "Bluetooth LE mesh\nnearby; other phones forward the box",
        "relay",
        17,
    )
    wifi = s.box(
        620, 160, 330, "Local Wi-Fi\nsame network, more bandwidth", "relay", 17
    )
    relay = s.box(
        620, 310, 330, "Relay mailbox\nfar apart; stores until fetched", "relay", 17
    )
    bob = s.box(1050, 160, 220, "Bob's phone", "device", h=80)
    s.connect(alice, box, "encrypt")
    for courier in (ble, wifi, relay):
        s.connect(box, courier)
        s.connect(courier, bob)
    s.text(
        0,
        450,
        "Couriers see ciphertext, its size and timing, and the routing metadata they need. "
        "None of them holds a message key or can forge a message.",
        16,
        MUTED,
        width=1270,
    )
    return s


def relay() -> Scene:
    s = Scene("pigeon_04_relay")
    s.title(
        "The relay mailbox",
        "A blind store-and-forward box. It learns only public keys.",
    )
    q = Sequence(
        s, [("b", "Bob", "device"), ("r", "Relay", "relay"), ("a", "Alice", "device")]
    )
    q.msg(
        "b", "r", 'Open mailbox: SHA-256("pigeon/mailbox-address/v1" + root public key)'
    )
    q.msg("r", "b", "Challenge: a random 32-byte nonce")
    q.msg(
        "b",
        "r",
        'Root public key + ML-DSA-65 signature over "pigeon/mailbox-challenge/v1" + nonce',
    )
    q.note(
        ["r"],
        "Key hashes to the address? Signature valid? Then Bob may read.",
        "public",
    )
    q.msg("a", "r", "Deposit: opaque MLS ciphertext for Bob's address")
    q.note(["r"], "Stores the envelope up to 30 days. Holds no message keys.", "relay")
    q.msg("r", "b", "Envelope")
    q.note(["b"], "Decrypt, record, and save durably", "private")
    q.msg("b", "r", "Ack: the relay deletes its copy")
    q.note(
        ["b", "r", "a"],
        "A save that fails is never acked, so the relay redelivers. Mail Pigeon can never open is acked and dropped.",
    )
    q.finish()
    return s


def locked() -> Scene:
    s = Scene("pigeon_05_locked_delivery")
    s.title(
        "Receiving while locked",
        "Always on, not a setting. Three paths, and none of them loses a message.",
    )
    cols = [
        (
            "App running when the screen locks",
            [
                ("The vault key is already in memory", "device"),
                (
                    "Decrypt, record, and save (file class: after first unlock)",
                    "private",
                ),
                ("Ack the relay", "relay"),
                ('Content-free notification: "New message"', "note"),
            ],
        ),
        (
            "iOS relaunches Pigeon while locked",
            [
                ("Vault key unavailable until unlock", "device"),
                ("Hold the ciphertext in memory only", "plain"),
                (
                    "Content-free notification. No ack: the relay keeps its copy.",
                    "note",
                ),
                ("After unlock: decrypt, save, then ack", "private"),
            ],
        ),
        (
            "App not running: push wake-up (on by default)",
            [
                ("Relay asks APNs for a blank push to an opaque token", "apple"),
                (
                    "Notification extension answers the relay's challenge and spools the ciphertext to disk (fsync)",
                    "plain",
                ),
                ("Ack only after the spool is durable", "relay"),
                (
                    "After unlock: the app drains the spool, decrypts, and saves",
                    "private",
                ),
            ],
        ),
    ]
    for c, (head, steps) in enumerate(cols):
        x = c * 400
        top = s.box(x, 0, 340, head, "step", 20, h=80)
        prev = top
        y = 130
        for label, fill in steps:
            node = s.box(x, y, 340, label, fill, 17, h=90)
            s.connect(prev, node)
            prev = node
            y += 140
    s.text(
        0,
        720,
        "Nothing is decrypted without the vault key, and nothing is acked before it is saved. "
        "Notifications never carry the sender or the text.",
        16,
        MUTED,
        width=1140,
    )
    return s


def group_relay() -> Scene:
    s = Scene("pigeon_06_group_relay")
    s.title(
        "Group chats on the group relay",
        "Encrypted once for the group. The coordinator orders changes but holds no keys.",
    )
    q = Sequence(
        s,
        [
            ("o", "Owner", "device"),
            ("r", "Group relay + coordinator", "relay"),
            ("m", "Members", "device"),
        ],
    )
    q.note(["o"], "Creates the MLS group and picks its relay")
    q.msg(
        "o",
        "r",
        "Register the group (proof-of-work admission) and member capability keys",
    )
    q.msg("o", "r", "Welcome drop: stored once under a random locator")
    q.msg("o", "m", "Small notice in each 1:1 chat: locator + hash", dashed=True)
    q.msg("m", "r", "Fetch the Welcome drop; check its hash")
    q.msg("m", "r", "Authenticate the member capability: sign the relay's challenge")
    q.msg("m", "r", "Append messages, MLS-encrypted once for the group")
    q.msg("r", "m", "Fetch messages and signed coordinator receipts")
    q.note(
        ["o", "r", "m"],
        "Membership and policy commits are ordered by the coordinator and signed (ML-DSA-65). Every client checks the receipt, the MLS commit, and the group policy before applying it.",
        "public",
    )
    q.finish()
    return s


def epochs() -> Scene:
    s = Scene("pigeon_07_group_epochs")
    s.title(
        "Epochs bound who can read what",
        "Each membership change starts a new epoch with new secrets.",
    )
    e1 = s.box(0, 0, 260, "Epoch 1\nAlice, Bob", "public", 20, h=90)
    e2 = s.box(420, 0, 260, "Epoch 2\nAlice, Bob, Carol", "public", 20, h=90)
    e3 = s.box(840, 0, 260, "Epoch 3\nAlice, Carol", "public", 20, h=90)
    s.connect(e1, e2, "commit: add Carol")
    s.connect(e2, e3, "commit: remove Bob")
    s.box(
        0,
        160,
        520,
        "Carol gets epoch 2 secrets in her Welcome, not the keys for epoch 1 messages.",
        "note",
        17,
    )
    s.box(
        580,
        160,
        520,
        "Bob never receives epoch 3 secrets, so he cannot read later messages.",
        "note",
        17,
    )
    s.text(
        0,
        300,
        "The relay stores ciphertext from every epoch but cannot bridge them.",
        16,
        MUTED,
    )
    return s


def invite() -> Scene:
    s = Scene("pigeon_08_invite_link")
    s.title(
        "Joining by invite link",
        "The relay sees pseudonymous inbox keys and opaque bytes.",
    )
    q = Sequence(
        s,
        [
            ("j", "Joiner", "device"),
            ("i", "Invite inbox on the group relay", "relay"),
            ("a", "Admin", "device"),
        ],
    )
    q.note(
        ["j"],
        "The link's fragment holds a bearer secret, the group and relay, the coordinator key, the mode, an expiry, and the invite's ML-KEM-768 key. Browsers never send a fragment to a server.",
        "public",
    )
    q.msg(
        "j",
        "i",
        "Join request sealed with HPKE to the invite key: root-signed intent, request id, reply inbox",
    )
    q.msg("i", "a", "Request, when the admin's app connects")
    q.note(
        ["a"],
        "Public invite: accepted while current and under 128 members. Private: the admin approves.",
    )
    q.msg("a", "i", "Ask for join material, sealed to the reply inbox")
    q.msg("j", "i", "Root-bound MLS join material, sealed")
    q.msg("i", "a", "Join material")
    q.note(
        ["a"],
        "MLS Add, ordered by the coordinator. The Welcome is dropped on the group relay.",
    )
    q.msg("a", "i", "Welcome locator, sealed to the reply inbox")
    q.msg("i", "j", "Locator")
    q.note(
        ["j"],
        "Fetches the Welcome, checks the policy and the coordinator key, then shows the group",
        "private",
    )
    q.finish()
    return s


def recovery() -> Scene:
    s = Scene("pigeon_09_recovery")
    s.title(
        "Replacing a stuck coordinator",
        "No new group and no new authority: the admins agree on one exact proposal.",
    )
    steps = [
        ("The coordinator can no longer make progress", "relay"),
        (
            "Any current admin proposes a replacement. The proposal binds the last epoch, policy and roster hashes, receipt head, new relay and coordinator key, and the next capabilities.",
            "step",
        ),
        (
            "A strict majority of non-owner admins endorse that exact proposal. With no other admins, the owner signs alone.",
            "public",
        ),
        (
            "The new relay registers rotated capabilities and orders one recovery commit",
            "relay",
        ),
        (
            "Every client checks the recovery certificate, receipt, MLS commit, and unchanged policy, then switches",
            "private",
        ),
    ]
    prev = None
    y = 0
    for label, fill in steps:
        node = s.box(0, y, 620, label, fill, 18)
        if prev:
            s.connect(prev, node)
        prev = node
        y += node["height"] + 50
    return s


def relay_move() -> Scene:
    s = Scene("pigeon_10_relay_move")
    s.title(
        "Changing relays", "Contacts learn your new relays inside the encrypted chat."
    )
    q = Sequence(
        s,
        [
            ("y", "You", "device"),
            ("o", "Old relay", "relay"),
            ("n", "New relay", "relay"),
            ("c", "Contact", "device"),
        ],
    )
    q.note(["y"], "Change your relays in Settings")
    q.msg(
        "y",
        "c",
        "Your new card, sent inside each chat and accepted only if it names you",
        dashed=True,
    )
    q.note(
        ["c"], "Takes the new relays; keeps your name, verification, and relationship"
    )
    q.msg("c", "n", "Later messages go to your new relay")
    q.msg(
        "o",
        "y",
        "You keep reading the old relay until every contact has the card and it is empty, or 30 days",
    )
    q.note(
        ["y", "o", "n", "c"],
        "If the app quits before every contact has the card, it finishes on the next launch without sending anyone the card twice.",
    )
    q.finish()
    return s


DIAGRAMS = [
    identity,
    open_chat,
    transports,
    relay,
    locked,
    group_relay,
    epochs,
    invite,
    recovery,
    relay_move,
    message_changes,
]


def main() -> int:
    if sys.argv[1:] == ["--annotate"]:
        return annotate()
    OUT.mkdir(parents=True, exist_ok=True)
    for build in DIAGRAMS:
        print(build().save().relative_to(OUT.parents[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
