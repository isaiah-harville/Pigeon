"""Adds the <title> and <desc> screen readers announce to each exported SVG."""

import html
import json
import re

from scene import OUT

DESCRIPTIONS = {
    "pigeon_01_identity": "Each phone keeps its ML-DSA-65 root key in the Keychain and derives a public contact card from it: a SHA-384 member id, a SHA-256 mailbox address, a name, and up to four relays. The phones swap cards by QR code or contact link, and both show the same 60-digit safety number to compare in person.",
    "pigeon_02_open_chat": "Alice sends Bob a KeyPackage naming his member id. Bob creates a two-member MLS group and answers with a Welcome sealed to Alice with ML-KEM-768. Alice checks that Bob's root key hashes to the member id on his card, then her queued messages go out.",
    "pigeon_03_transports": "Alice's phone encrypts once. The same MLS ciphertext reaches Bob over a Bluetooth LE mesh, local Wi-Fi, or a relay mailbox. No courier holds a message key.",
    "pigeon_04_relay": "Bob opens his mailbox by proving he owns the key it is named after: the relay sends a nonce and Bob signs it with ML-DSA-65. Alice deposits ciphertext. The relay stores it up to 30 days, hands it to Bob, and deletes it only after Bob saves it and acknowledges.",
    "pigeon_05_locked_delivery": "Three paths for a locked phone. A running app decrypts, saves, and acknowledges. A relaunched app holds ciphertext in memory and leaves it on the relay until unlock. With the app not running, a blank push wakes the notification extension, which spools ciphertext to disk before acknowledging; the app decrypts it after unlock.",
    "pigeon_06_group_relay": "The owner registers the group on its relay and leaves the Welcome there once. Members get a small notice, fetch the Welcome, authenticate their capability, and then append and fetch messages encrypted once for the group. The coordinator orders and signs membership commits.",
    "pigeon_07_group_epochs": "Adding Carol moves the group from epoch 1 to epoch 2, and removing Bob moves it to epoch 3. Carol cannot read epoch 1 messages and Bob cannot read epoch 3 messages.",
    "pigeon_08_invite_link": "A joiner opens an invite link and seals a join request to the invite's ML-KEM-768 key in an inbox on the group relay. An admin's app accepts or approves it, asks for join material, adds the joiner through the coordinator, and sends a sealed locator for the Welcome, which the joiner fetches and checks.",
    "pigeon_09_recovery": "When the coordinator is stuck, an admin proposes a replacement that binds the group's current state. A majority of admins endorse it, the new relay orders one recovery commit, and every client checks it before switching.",
    "pigeon_10_relay_move": "You change relays. Your new card goes to each contact inside the encrypted chat, they send later messages to the new relay, and you keep reading the old relay until every contact has the card or 30 days pass.",
    "pigeon_11_message_changes": "Alice edits or deletes a message. The edit travels as MLS ciphertext that the relay stores without a push. Bob applies it only if MLS names the same sender as the original and it is inside the window by his own clock. Bob's read receipt travels the same quiet way. Typing travels live: the relay passes it to Bob's open connection or drops it, and stores nothing.",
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
