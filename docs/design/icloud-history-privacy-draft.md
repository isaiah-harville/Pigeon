# Draft: what the privacy policy says about iCloud history

**This is a draft.** The maintainer edits it, moves it into `site/privacy-policy/`, sets a
new effective date, and publishes it before an app with iCloud history ships. Then this
page goes. Nothing in it applies to a released app yet.

## New section, after "Information Stored On Your Device"

> ### History In iCloud
>
> Pigeon can keep an encrypted copy of your history in your own iCloud, so that your
> other devices can show your old messages. This is off until you turn it on in
> **Menu > Devices and history**.
>
> While it is on, Pigeon encrypts your messages, edits, reactions, contacts, group names,
> photos, and files on your device and then stores them in your private iCloud database.
> The key is in your iCloud Keychain, which Apple cannot read. Your identity keys are never
> copied to iCloud, so a copy of your history cannot send messages as you.
>
> While a chat is ephemeral, Pigeon does not copy the messages that either of you sends in
> it. It does copy the names of your contacts, and that includes people you have an
> ephemeral chat with. It also copies edits of, and reactions to, messages from before the
> chat became ephemeral. Once ephemeral is off, new messages are copied again, and so is a
> message from the other person that was sent before that and arrives later. Their message can
> also repeat something from the ephemeral time, for example when they use an older version
> of Pigeon and reply to it. Pigeon cannot tell, and copies that message.
>
> We cannot see your iCloud database or your key. Apple cannot read your history, but it
> can see that you keep Pigeon history in iCloud, how many encrypted items there are, their
> approximate sizes, when they change, and whether you have a recovery key. Apple's own
> privacy policy covers iCloud.
>
> Anyone who can use a device that is signed in to your Apple Account with iCloud Keychain
> may be able to read this history. If you share one Apple Account with someone, you share one
> history. The people you message are not told that you keep it.
>
> You can make a recovery key, which opens your history if you lose all your devices. We
> never receive it and cannot replace it. Whoever has it and can open your iCloud can
> read your history.
>
> The copy stays in your iCloud until you delete it. Turning the setting off asks whether
> to delete it. **Delete from iCloud** deletes it for all of your devices, and each device
> keeps the messages it already has. You can also delete it in the iCloud settings of your
> device. Deleting the Pigeon app does not delete it.

## Changes to other sections

- **Information Stored On Your Device** says that message data is "intended to remain on
  your device unless you choose to send a message". Add: "or turn on history in iCloud".
- **Information Pigeon Does Not Collect** stays as it is. We receive none of this.
