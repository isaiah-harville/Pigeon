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

import hashlib
import html
import json
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "docs" / "diagrams"

INK = "#1e1e1e"
MUTED = "#495057"
FILL = {
    "device": "#a5d8ff",
    "relay": "#e9ecef",
    "apple": "#e9ecef",
    "private": "#ffc9c9",
    "public": "#b2f2bb",
    "note": "#fff3bf",
    "step": "#d0bfff",
    "plain": "#ffffff",
}
FONT = 5
CHAR = 0.5
LINE = 1.25


def seed(*parts: object) -> int:
    digest = hashlib.sha256("/".join(map(str, parts)).encode()).digest()
    return int.from_bytes(digest[:4], "big") >> 1


def wrap(text: str, width: float, size: int) -> str:
    limit = max(8, int(width / (size * CHAR)))
    lines: list[str] = []
    for paragraph in text.split("\n"):
        line = ""
        for word in paragraph.split():
            if line and len(line) + 1 + len(word) > limit:
                lines.append(line)
                line = word
            else:
                line = f"{line} {word}" if line else word
        lines.append(line)
    return "\n".join(lines)


def text_size(text: str, size: int) -> tuple[float, float]:
    lines = text.split("\n")
    return max(len(line) for line in lines) * size * CHAR, len(lines) * size * LINE


class Scene:
    def __init__(self, name: str) -> None:
        self.name = name
        self.elements: list[dict] = []
        self.count = 0

    def _id(self, kind: str) -> str:
        self.count += 1
        return f"{self.name}-{kind}-{self.count}"

    def _base(self, kind: str, x: float, y: float, w: float, h: float) -> dict:
        element_id = self._id(kind)
        return {
            "id": element_id,
            "type": kind,
            "x": round(x, 1),
            "y": round(y, 1),
            "width": round(w, 1),
            "height": round(h, 1),
            "angle": 0,
            "strokeColor": INK,
            "backgroundColor": "transparent",
            "fillStyle": "solid",
            "strokeWidth": 2,
            "strokeStyle": "solid",
            "roughness": 1,
            "opacity": 100,
            "groupIds": [],
            "frameId": None,
            "roundness": None,
            "seed": seed(self.name, element_id),
            "version": 1,
            "versionNonce": seed(self.name, element_id, "nonce"),
            "isDeleted": False,
            "boundElements": [],
            "updated": 1,
            "link": None,
            "locked": False,
        }

    def text(
        self,
        x: float,
        y: float,
        text: str,
        size: int = 20,
        color: str = INK,
        align: str = "left",
        width: float | None = None,
        container: str | None = None,
    ) -> dict:
        if width:
            text = wrap(text, width, size)
        w, h = text_size(text, size)
        if align == "center":
            x -= w / 2
        element = self._base("text", x, y, w, h)
        element.update(
            strokeColor=color,
            text=text,
            originalText=text,
            fontSize=size,
            fontFamily=FONT,
            textAlign=align,
            verticalAlign="middle" if container else "top",
            containerId=container,
            lineHeight=LINE,
            autoResize=True,
        )
        self.elements.append(element)
        return element

    def box(
        self,
        x: float,
        y: float,
        w: float,
        label: str,
        fill: str = "plain",
        size: int = 20,
        h: float | None = None,
        shape: str = "rectangle",
        dashed: bool = False,
    ) -> dict:
        wrapped = wrap(label, w - 28, size)
        _, text_h = text_size(wrapped, size)
        h = h or text_h + 30
        element = self._base(shape, x, y, w, h)
        element.update(
            backgroundColor=FILL[fill],
            roundness={"type": 3} if shape == "rectangle" else None,
            strokeStyle="dashed" if dashed else "solid",
        )
        self.elements.append(element)
        label_el = self.text(
            x + w / 2,
            y + (h - text_h) / 2,
            wrapped,
            size,
            align="center",
            container=element["id"],
        )
        element["boundElements"].append({"id": label_el["id"], "type": "text"})
        return element

    def line(
        self, x1: float, y1: float, x2: float, y2: float, dashed: bool = False
    ) -> dict:
        element = self._base("line", x1, y1, x2 - x1, y2 - y1)
        element.update(
            strokeColor=MUTED,
            strokeWidth=1,
            strokeStyle="dashed" if dashed else "solid",
            points=[[0, 0], [x2 - x1, y2 - y1]],
            lastCommittedPoint=None,
            startBinding=None,
            endBinding=None,
            startArrowhead=None,
            endArrowhead=None,
        )
        self.elements.append(element)
        return element

    def arrow(
        self,
        points: list[tuple[float, float]],
        start: dict | None = None,
        end: dict | None = None,
        dashed: bool = False,
        both: bool = False,
    ) -> dict:
        x0, y0 = points[0]
        rel = [[round(px - x0, 1), round(py - y0, 1)] for px, py in points]
        xs = [p[0] for p in rel]
        ys = [p[1] for p in rel]
        element = self._base("arrow", x0, y0, max(xs) - min(xs), max(ys) - min(ys))
        element.update(
            roundness={"type": 2},
            strokeStyle="dashed" if dashed else "solid",
            points=rel,
            lastCommittedPoint=None,
            startBinding={"elementId": start["id"], "focus": 0, "gap": 6}
            if start
            else None,
            endBinding={"elementId": end["id"], "focus": 0, "gap": 6} if end else None,
            startArrowhead="arrow" if both else None,
            endArrowhead="arrow",
            elbowed=False,
        )
        for target in (start, end):
            if target:
                target["boundElements"].append({"id": element["id"], "type": "arrow"})
        self.elements.append(element)
        return element

    def connect(
        self,
        a: dict,
        b: dict,
        label: str = "",
        dashed: bool = False,
        both: bool = False,
        axis: str = "",
    ) -> None:
        ax, ay = a["x"] + a["width"] / 2, a["y"] + a["height"] / 2
        bx, by = b["x"] + b["width"] / 2, b["y"] + b["height"] / 2
        horizontal = axis == "h" or (axis != "v" and abs(bx - ax) >= abs(by - ay))
        if horizontal:
            sx = a["x"] + a["width"] if bx > ax else a["x"]
            ex = b["x"] if bx > ax else b["x"] + b["width"]
            points = [(sx, ay), (ex, by)]
            mid = ((sx + ex) / 2, min(ay, by))
        else:
            sy = a["y"] + a["height"] if by > ay else a["y"]
            ey = b["y"] if by > ay else b["y"] + b["height"]
            points = [(ax, sy), (bx, ey)]
            mid = (max(ax, bx) + 12, (sy + ey) / 2 - 12)
        self.arrow(points, a, b, dashed, both)
        if label:
            if horizontal:
                self.text(mid[0], mid[1] - 34, label, 16, MUTED, "center")
            else:
                self.text(mid[0], mid[1], label, 16, MUTED)

    def title(self, text: str, subtitle: str = "") -> None:
        self.text(0, -110, text, 32)
        if subtitle:
            self.text(0, -62, subtitle, 18, MUTED)

    def legend(self, x: float, y: float) -> None:
        self.box(x, y, 210, "Private: never leaves the device", "private", 16)
        self.box(x + 230, y, 170, "Public: safe to share", "public", 16)
        self.box(x + 420, y, 200, "Sees only ciphertext", "relay", 16)

    def save(self) -> Path:
        scene = {
            "type": "excalidraw",
            "version": 2,
            "source": "https://github.com/isaiah-harville/Pigeon/blob/main/scripts/diagrams/build.py",
            "elements": self.elements,
            "appState": {"viewBackgroundColor": "#ffffff", "gridSize": None},
            "files": {},
        }
        path = OUT / f"{self.name}.excalidraw"
        path.write_text(json.dumps(scene, indent=2) + "\n")
        return path


class Sequence:
    """Actors across the top, lifelines down, messages as horizontal arrows."""

    GAP = 400
    WIDTH = 260
    NOTE = 340

    def __init__(self, scene: Scene, actors: list[tuple[str, str, str]]) -> None:
        self.scene = scene
        self.x: dict[str, float] = {}
        self.y = 120.0
        for i, (key, label, fill) in enumerate(actors):
            left = i * self.GAP
            scene.box(left, 0, self.WIDTH, label, fill, 20, h=80)
            self.x[key] = left + self.WIDTH / 2
        self.keys = [a[0] for a in actors]

    def msg(self, a: str, b: str, label: str, dashed: bool = False) -> None:
        xa, xb = self.x[a], self.x[b]
        span = abs(xb - xa) - 30
        wrapped = wrap(label, span, 16)
        _, h = text_size(wrapped, 16)
        self.scene.text((xa + xb) / 2, self.y, wrapped, 16, INK, "center")
        self.y += h + 8
        direction = 1 if xb > xa else -1
        self.scene.arrow(
            [(xa + 6 * direction, self.y), (xb - 6 * direction, self.y)], dashed=dashed
        )
        self.y += 34

    def note(self, keys: list[str], label: str, fill: str = "note") -> None:
        xs = [self.x[k] for k in keys]
        half = (self.NOTE if len(keys) == 1 else self.WIDTH) / 2
        left = min(xs) - half + 10
        right = max(xs) + half - 10
        element = self.scene.box(left, self.y, right - left, label, fill, 16)
        self.y += element["height"] + 26

    def finish(self) -> None:
        bottom = self.y + 10
        for key in self.keys:
            self.scene.line(self.x[key], 80, self.x[key], bottom, dashed=True)
        self.scene.elements.sort(key=lambda e: 0 if e["type"] == "line" else 1)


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
        "None of them holds a key or can forge a message.",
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
    q.note(["r"], "Stores the envelope up to 30 days. Holds no keys.", "relay")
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
]

DESCRIPTIONS = {
    "pigeon_01_identity": "Each phone keeps its ML-DSA-65 root key in the Keychain and derives a public contact card from it: a SHA-384 member id, a SHA-256 mailbox address, a name, and up to four relays. The phones swap cards by QR code or contact link, and both show the same 60-digit safety number to compare in person.",
    "pigeon_02_open_chat": "Alice sends Bob a KeyPackage naming his member id. Bob creates a two-member MLS group and answers with a Welcome sealed to Alice with ML-KEM-768. Alice checks that Bob's root key hashes to the member id on his card, then her queued messages go out.",
    "pigeon_03_transports": "Alice's phone encrypts once. The same MLS ciphertext reaches Bob over a Bluetooth LE mesh, local Wi-Fi, or a relay mailbox. No courier holds a key.",
    "pigeon_04_relay": "Bob opens his mailbox by proving he owns the key it is named after: the relay sends a nonce and Bob signs it with ML-DSA-65. Alice deposits ciphertext. The relay stores it up to 30 days, hands it to Bob, and deletes it only after Bob saves it and acknowledges.",
    "pigeon_05_locked_delivery": "Three paths for a locked phone. A running app decrypts, saves, and acknowledges. A relaunched app holds ciphertext in memory and leaves it on the relay until unlock. With the app not running, a blank push wakes the notification extension, which spools ciphertext to disk before acknowledging; the app decrypts it after unlock.",
    "pigeon_06_group_relay": "The owner registers the group on its relay and leaves the Welcome there once. Members get a small notice, fetch the Welcome, authenticate their capability, and then append and fetch messages encrypted once for the group. The coordinator orders and signs membership commits.",
    "pigeon_07_group_epochs": "Adding Carol moves the group from epoch 1 to epoch 2, and removing Bob moves it to epoch 3. Carol cannot read epoch 1 messages and Bob cannot read epoch 3 messages.",
    "pigeon_08_invite_link": "A joiner opens an invite link and seals a join request to the invite's ML-KEM-768 key in an inbox on the group relay. An admin's app accepts or approves it, asks for join material, adds the joiner through the coordinator, and sends a sealed locator for the Welcome, which the joiner fetches and checks.",
    "pigeon_09_recovery": "When the coordinator is stuck, an admin proposes a replacement that binds the group's current state. A majority of admins endorse it, the new relay orders one recovery commit, and every client checks it before switching.",
    "pigeon_10_relay_move": "You change relays. Your new card goes to each contact inside the encrypted chat, they send later messages to the new relay, and you keep reading the old relay until every contact has the card or 30 days pass.",
}


def annotate() -> int:
    for name, description in DESCRIPTIONS.items():
        path = OUT / f"{name}.svg"
        scene = json.loads((OUT / f"{name}.excalidraw").read_text())
        title = next(
            e["text"]
            for e in scene["elements"]
            if e["type"] == "text" and e["fontSize"] == 32
        )
        svg = path.read_text()
        start = svg.index("<svg ")
        end = svg.index(">", start)
        tag = svg[start:end]
        if "role=" not in tag:
            tag += ' role="img" aria-labelledby="title desc"'
        head = f'<title id="title">{html.escape(title)}</title><desc id="desc">{html.escape(description)}</desc>'
        body = svg[end + 1 :]
        body = re.sub(r"^<title id=\"title\">.*?</desc>", "", body, flags=re.DOTALL)
        path.write_text(svg[:start] + tag + ">" + head + body)
        print(path.relative_to(OUT.parents[1]))
    return 0


def main() -> int:
    if sys.argv[1:] == ["--annotate"]:
        return annotate()
    OUT.mkdir(parents=True, exist_ok=True)
    for build in DIAGRAMS:
        print(build().save().relative_to(OUT.parents[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
