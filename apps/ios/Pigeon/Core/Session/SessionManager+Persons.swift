import Foundation
import PigeonClientSDK

/// People with several devices. Their chat and contact are named by a person
/// id, and each device by a member id.
extension SessionManager {
  /// The contact a chat, or one of a person's devices, belongs to.
  func knownContact(_ id: Data) -> Contact? { contactIndex(id).map { contacts[$0] } }

  func contactIndex(_ id: Data) -> Int? {
    contacts.firstIndex { $0.id == id }
      ?? contacts.firstIndex { $0.linkedDevices.contains(id) }
  }

  /// The contact with this person id, or with one of the person's devices. The
  /// client can name a person before it renames the chat.
  func contact(ofPerson id: Data) -> Contact? {
    knownContact(id) ?? devices(ofPerson: id).lazy.compactMap(knownContact).first
  }

  func devices(ofPerson id: Data) -> [Data] {
    guard id.isPersonID, let person = try? engine?.person(personId: id.hexEncoded) else {
      return []
    }
    return person.devices.compactMap { Data(hexEncoded: $0.memberId) }
  }

  /// What a chat is named by now. A task may have started under an earlier name.
  func currentChatID(_ id: Data) -> Data { knownContact(id)?.id ?? id }

  /// Someone's devices as the engine knows them. Naming, accepting, and
  /// forgetting work on one device each. The engine gives a device the person's
  /// name only once it has heard from it.
  func devices(
    of id: Data, in engine: any MessagingClientProtocol
  ) throws -> [PigeonClientSDK.Contact] {
    let names = Set((knownContact(id)?.linkedDevices ?? []).adding([id]).map(\.hexEncoded))
    return try engine.contacts().filter { device in
      names.contains(device.memberId) || device.conversationId == id.hexEncoded
    }
  }

  func commandEachDevice(
    of id: Data,
    _ body: (any MessagingClientProtocol, PigeonClientSDK.Contact) throws -> Void
  ) -> Bool {
    command { engine in
      let devices = try devices(of: id, in: engine)
      guard !devices.isEmpty else { throw MessagingError.Unknown(message: "not a contact") }
      for device in devices { try body(engine, device) }
    }
  }

  /// The numbers to compare with someone, one for each device they use.
  func safetyNumbers(with contact: Contact) -> [DeviceSafetyNumber] {
    guard contact.id.isPersonID else {
      return [
        DeviceSafetyNumber(
          device: contact.id, name: "", number: safetyNumber(with: contact),
          state: isVerifiedInPerson(contact) ? .verified : .unverified)
      ]
    }
    guard let engine, let person = try? engine.person(personId: contact.id.hexEncoded),
      let known = try? devices(of: contact.id, in: engine)
    else { return [] }
    let trust = Dictionary(known.map { ($0.memberId, $0.trust) }) { first, _ in first }
    return person.devices.filter { !$0.isRejected }.compactMap { device in
      guard let id = Data(hexEncoded: device.memberId) else { return nil }
      return DeviceSafetyNumber(
        device: id, name: DisplayName.sanitize(device.name), number: safetyNumber(withMember: id),
        state: trust[device.memberId].map { trust in
          trust == .verifiedInPerson ? .verified : .unverified
        } ?? .unreached)
    }
  }

  /// A device of a contact to name in a call that puts them in a group. The
  /// client adds their others. Nil when all of them are in `members`.
  func device(of contactID: Data, toJoin members: [Data]) -> Data? {
    guard let engine, let devices = try? devices(of: contactID, in: engine) else { return nil }
    return devices.lazy.filter { $0.relationship == .contact && $0.chatOpen }
      .compactMap { Data(hexEncoded: $0.memberId) }
      .first { !members.contains($0) }
  }

  /// Old messages stand in the chat with someone from when they become a
  /// contact. History may have them under a person this client knows nothing of.
  func takeRestoredChat(for contactID: Data) throws {
    guard !contactID.isPersonID, let history,
      let person = try PersonChats.person(with: contactID, in: history.engine),
      !contacts.contains(where: { $0.id == person }),
      !conversationStore.messages(for: person).isEmpty
    else { return }
    restoredNames.people[contactID] = restoredNames.people[person]
    try moveChat(from: person, to: contactID)
  }

  /// Files a chat under another name, once someone linked a second device. The
  /// engine reports it again after a crash, and moving twice changes nothing.
  func moveChat(from old: Data, to new: Data) throws {
    guard old != new else { return }
    moveSettings(from: old, to: new)
    announceEphemeralMerge(of: old, with: new)
    moveContact(from: old, to: new)
    conversationStore.move(from: old, to: new)
    for ids in [
      \SessionManager.ephemeralContactIDs, \.localChatIDs, \.activeConversationIDs,
    ] where self[keyPath: ids].remove(old) != nil {
      self[keyPath: ids].insert(new)
    }
    if let index = blockedContacts.firstIndex(where: { $0.id == old }) {
      let blocked = blockedContacts.remove(at: index)
      let devices = blocked.devices.adding([old])
      if let known = blockedContacts.firstIndex(where: { $0.id == new }) {
        blockedContacts[known].devices = blockedContacts[known].devices.adding(devices)
      } else {
        blockedContacts.insert(
          BlockedContact(id: new, displayName: blocked.displayName, devices: devices), at: index)
      }
    }
    moveWhatIsOnScreen(from: old, to: new)
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// Of two contacts, the one the user had first keeps its name and place.
  private func moveContact(from old: Data, to new: Data) {
    guard let index = contacts.firstIndex(where: { $0.id == old }) else { return }
    guard let known = contacts.firstIndex(where: { $0.id == new }) else {
      contacts[index].linkedDevices = contacts[index].devices
      contacts[index].id = new
      return
    }
    let isOpen = presenter.activeConversation == .direct(old)
    let (moved, held) = (contacts[index], contacts[known])
    var merged = held
    merged.displayName = index < known ? moved.displayName : held.displayName
    merged.linkedDevices =
      isOpen ? moved.devices.adding(held.devices) : held.devices.adding(moved.devices)
    contacts[min(index, known)] = merged
    contacts.remove(at: max(index, known))
  }

  /// What was moved before has neither a contact nor settings left.
  private func moveSettings(from old: Data, to new: Data) {
    let settings = conversationSettings.entries[.direct(old)]
    guard settings != nil || contacts.contains(where: { $0.id == old }) else { return }
    func state(_ id: Data) -> ConversationSettings.Chat {
      let settings = conversationSettings.entries[.direct(id)]
      let readUpTo = settings?.lastReadAt ?? .distantPast
      return ConversationSettings.Chat(
        settings: settings, hasMessages: !conversationStore.messages(for: id).isEmpty,
        firstUnread: incomingDates(.direct(id)).filter { $0 > readUpTo }.min())
    }
    conversationSettings.move(
      from: .direct(old), to: .direct(new),
      merged: ConversationSettings.merged(moving: state(old), into: state(new)))
  }

  /// If one of two chats is ephemeral, both are from then on.
  private func announceEphemeralMerge(of old: Data, with new: Data) {
    let isEphemeral = [old, new].map(ephemeralContactIDs.contains)
    guard contacts.contains(where: { $0.id == old }), isEphemeral[0] != isEphemeral[1],
      let kept = isEphemeral[0] ? knownContact(new)?.id : knownContact(old)?.id,
      conversationStore.lastNonSystem(for: kept) != nil
    else { return }
    conversationStore.record(
      ChatMessage(mine: false, text: "Ephemeral enabled", system: true), for: kept,
      ephemeral: false)
  }

  private func moveWhatIsOnScreen(from old: Data, to new: Data) {
    let (from, to) = (ConversationID.direct(old), ConversationID.direct(new))
    if presenter.activeConversation == from { presenter.activeConversation = to }
    if let draft = pendingSharedDraft, draft.chatID == old {
      pendingSharedDraft = SharedDraft(chatID: new, text: draft.text)
    }
    typingIndicatorExpiries.removeValue(forKey: from)?.cancel()
    typingIndicators[from] = nil
    typingIdleChecks.removeValue(forKey: from)?.cancel()
    typingSignals[from] = nil
    moveReadReceipts(from: old, to: new)
  }
}

struct DeviceSafetyNumber: Identifiable, Equatable {
  enum State {
    case verified
    case unverified
    /// This phone has no chat with the device yet, and cannot verify it.
    case unreached
  }

  let device: Data
  /// What the device calls itself. Empty for a contact with one device.
  let name: String
  let number: String
  let state: State

  var id: Data { device }
}

nonisolated extension Data {
  /// A person with several devices is named by a shorter id than a device.
  var isPersonID: Bool { count != HistoryMessageRef.memberIDBytes }
}

nonisolated extension Array where Element == Data {
  func adding(_ others: [Data]) -> [Data] {
    others.reduce(into: self) { list, id in if !list.contains(id) { list.append(id) } }
  }
}
