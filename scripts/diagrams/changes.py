"""The How It Works diagram for edits, deletes, read receipts, and typing."""

from scene import Scene, Sequence


def message_changes() -> Scene:
    s = Scene("pigeon_11_message_changes")
    s.title(
        "Edits, receipts, and typing",
        "Each one is an MLS message in the chat. The relay only learns how to carry it.",
    )
    q = Sequence(
        s, [("a", "Alice", "device"), ("r", "Relay", "relay"), ("b", "Bob", "device")]
    )
    q.note(["a"], "Alice edits her message, or deletes it for everyone", "private")
    q.msg("a", "r", "MLS ciphertext, marked quiet: store it, send no push")
    q.msg("r", "b", "Delivered the next time Bob connects")
    q.note(
        ["b"],
        "Same MLS sender as the original? Inside 15 minutes for an edit, or 24 hours for a delete, by Bob's clock? Otherwise ignore it.",
        "public",
    )
    q.msg("b", "r", "Read receipt, marked quiet", dashed=True)
    q.msg("r", "a", "Alice sees Read", dashed=True)
    q.msg("a", "r", "Typing, marked live: never store it")
    q.msg("r", "b", "Passed to Bob's open connection, or dropped", dashed=True)
    q.note(
        ["a", "r", "b"],
        "The relay answers a live send the same way whether or not Bob is connected. It sees which kind of delivery an item asked for, never its content or which message it changes.",
    )
    q.finish()
    return s
