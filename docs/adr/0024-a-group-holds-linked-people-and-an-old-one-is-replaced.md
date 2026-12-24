# 0024. A group holds linked people, and an old one is replaced

- Status: Accepted
- Date: 2026-12-24
- Amends: [0023](0023-linked-devices-vouch-for-each-other.md)

## Context

Linked people ([ADR 0023](0023-linked-devices-vouch-for-each-other.md)) got version 4 groups,
which hold devices. A lost phone that owns such a group stays in it and reads. A plain member's
new tablet waits until an admin adds it. Version 5 groups solve both for people whom a directory
lists ([ADR 0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)).

## Decision

**Policy version 6 is version 5 with the devices' own word as evidence.** A linked person is one
member with several devices. The commit that changes them carries a statement, every member
checks it, and the group's order settles two devices that remove each other.

**A device signs its statement of all links and removals.** ADR 0023 left it unsigned, because a
1:1 chat proves who sent it. In a group an admin passes it on, so it needs its own proof.

**An old group is replaced and never changed.** The owner agrees to upgrade it. The owner's app offers
it inside the old group, each member's app answers with a KeyPackage, and only when all have does
it make a new group with the same name and people. The old group closes and points to the new one.

**One older app keeps the old group.** No timer moves people without it.

## Consequences

- A lost device leaves every version 6 group, the owner's included, once one of the person's
  other devices says so and an admin's app, or any member's if no admin device is left, commits.
- A plain member's new device still waits for some admin's app to be online, but for nobody's
  decision. The relay takes a group's capabilities only from an admin.
- A contact or a group member can show others what a device said about its person's devices.
- After an upgrade, history stays in the old chat, and a group that was verified as a whole must be
  verified again.
- If the owner's only device is lost, nobody can upgrade the group. Its members make a new one.
- Released clients keep their version 4 groups. A new group with one of them is version 4 too.

[Groups that know linked people](../design/linked-people-in-groups.md) has the rules, the
shapes, the attackers, and the sources.
