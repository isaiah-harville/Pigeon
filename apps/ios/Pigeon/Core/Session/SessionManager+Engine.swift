import Foundation
import PigeonClientSDK

/// What the engine reports, on its way into history and the lists on screen.
extension SessionManager {
  func listen(to engine: any MessagingClientProtocol) {
    engineUpdates?.cancel()
    let listener = engine.listen()
    engineUpdates = Task { [weak self] in
      await withTaskCancellationHandler {
        while let update = await listener.nextUpdate() { self?.handle(update) }
      } onCancel: {
        listener.cancel()
      }
    }
  }

  func handle(_ update: ClientUpdate) {
    guard engine != nil, !isIdentityMoveFrozen else { return }
    switch update {
    case .eventsReady, .status: absorbEngineEvents()
    case .connectionsChanged: refreshConnections()
    }
  }

  /// Takes everything pending. A save that fails stops messaging; the engine
  /// still holds the event and hands it over at the next launch.
  func absorbEngineEvents() {
    defer { keepSending() }
    do {
      try recordEngineEvents()
      try refreshFromEngine()
      linkFlow?.refresh()
    } catch {
      note(isPersistenceHealthy ? .coreUnavailable : .persistenceFailed)
      if !isPersistenceHealthy { applyConnectivity() }
    }
  }

  /// Each event is saved before it is acknowledged, and one that comes back
  /// after a crash changes nothing.
  func recordEngineEvents() throws {
    guard let engine, isPersistenceHealthy else { return }
    try refreshOwnDevices(from: engine)
    while let event = try nextEvent(of: engine) {
      try record(EngineEvent(event))
      try engine.ack(id: event.id)
    }
    try adoptEchoes()
  }

  /// The client files what an event says in history before it hands it over,
  /// so a disk that is full fails here.
  private func nextEvent(of engine: any MessagingClientProtocol) throws -> Event? {
    do {
      return try engine.nextEvent()
    } catch MessagingError.Storage(let message) {
      recordSaveOutcome(false)
      throw MessagingError.Storage(message: message)
    }
  }

  private func record(_ event: EngineEvent) throws {
    switch event {
    case .direct(let direct, let sender):
      guard let contact = try contact(for: sender, sending: direct) else {
        if case .message = direct { note(.messageFromUnknownSender) }
        return
      }
      try record(
        direct, from: contact, device: Data(hexEncoded: sender.memberId) ?? contact.id)
    case .group(let group):
      if case .created = group.event { try keepSettings(ofGroupReplacedBy: group.groupID) }
      try record([group])
    case .sent(let messageID): try recordSent(messageID)
    case .chatRenamed(let old, let new): try moveChat(from: old, to: new)
    case .devices(let notice, let chat, let id): try record(notice, in: chat, eventID: id)
    case .ownDevice(let event): try record(event)
    case .oldMessagesArrived: showOldMessages()
    case .contactMoved, .ignored: return
    }
  }

  /// Nil when the sender is not a contact and has not sent a message, which is
  /// what makes someone a request.
  private func contact(
    for sender: ContactRef, sending event: DirectChatEvent
  ) throws -> Contact? {
    let ids = [sender.conversationId, sender.memberId].compactMap(Data.init(hexEncoded:))
    if let contact = ids.lazy.compactMap(knownContact).first { return contact }
    guard case .message = event,
      let known = try engine?.contacts().first(where: { $0.memberId == sender.memberId }),
      let id = Data(hexEncoded: known.conversationId)
    else { return nil }
    let contact = Contact(known, id: id)
    contacts.append(contact)
    try takeRestoredChat(for: id)
    return contact
  }

  /// Brings the lists on screen up to date with the engine. A contact only the
  /// engine has is a request that sent nothing yet, so none is added here.
  func refreshFromEngine() throws {
    guard let engine else { return }
    try refreshOwnDevices(from: engine)
    try refreshOldMessages(from: engine)
    try refreshContacts(from: engine)
    try refreshBlockedDevices(from: engine)
    let current = try engine.groups().compactMap { group in
      var known = ChatGroup(group)
      if linksDevices { known?.upgrade = try .init(engine.groupUpgrade(groupId: group.groupId)) }
      return known
    }
    rememberFormerRelays(changedBy: current.map { ($0.groupID, $0.relayURL) })
    if groups != current {
      let added = Set(current.map(\.groupID)).subtracting(groups.map(\.groupID))
      groups = current
      if !added.isEmpty { preloadGroupSigningKeys() }
    }
    let invites = try engine.invites()
    if groupInvites != invites { groupInvites = invites }
    let joins = try engine.joins()
    if groupInviteJoins != joins { groupInviteJoins = joins }
  }

  private func refreshContacts(from engine: any MessagingClientProtocol) throws {
    let known = try engine.contacts()
    let chats = Dictionary(grouping: known, by: \.conversationId)
    let devices = Dictionary(grouping: known, by: \.memberId)
    var updated = contacts
    for index in updated.indices {
      let id = updated[index].id.hexEncoded
      let named = updated[index].linkedDevices.flatMap { devices[$0.hexEncoded] ?? [] }
      if let states = chats[id] ?? devices[id] ?? (named.isEmpty ? nil : named) {
        updated[index].follow(states)
      }
      if updated[index].id.isPersonID {
        updated[index].verifiedInPerson = try engine.person(personId: id)?.isVerified ?? false
      }
    }
    guard updated != contacts else { return }
    contacts = updated
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// Someone who is blocked can still link a device, and may write from it in a
  /// shared group.
  private func refreshBlockedDevices(from engine: any MessagingClientProtocol) throws {
    var updated = blockedContacts
    for index in updated.indices where updated[index].id.isPersonID {
      let person = try engine.person(personId: updated[index].id.hexEncoded)
      let devices = person?.devices.compactMap { Data(hexEncoded: $0.memberId) } ?? []
      updated[index].devices = updated[index].devices.adding(devices)
    }
    guard updated != blockedContacts else { return }
    blockedContacts = updated
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// Runs one engine command that history does not wait for. Returns whether
  /// the engine took it.
  @discardableResult
  func command(_ body: (any MessagingClientProtocol) throws -> Void) -> Bool {
    guard let engine, !isIdentityMoveFrozen, isPersistenceHealthy else { return false }
    do {
      try body(engine)
      return true
    } catch {
      return false
    }
  }

  /// Whether the engine no longer lists someone after `body` asks it to forget
  /// them. History forgets them only then, or their next message would bring
  /// them back as an accepted contact.
  func engineForgets(_ body: (any MessagingClientProtocol) throws -> Void) -> Bool {
    command { engine in
      do { try body(engine) } catch MessagingError.Unknown {}
    }
  }
}

extension Contact {
  /// Someone the engine heard from first.
  init(_ contact: PigeonClientSDK.Contact, id: Data) {
    let name = DisplayName.sanitize(contact.name)
    self.init(
      id: id, card: nil, displayName: name.isEmpty ? "Unnamed" : name, verifiedInPerson: false)
    follow([contact])
  }

  /// The name and the verified badge change only by the user's own action, so
  /// they never follow the engine.
  /// `states` holds each of the person's devices.
  mutating func follow(_ states: [PigeonClientSDK.Contact]) {
    if id.isPersonID {
      linkedDevices = linkedDevices.adding(states.compactMap { Data(hexEncoded: $0.memberId) })
    }
    relayURLs = states.flatMap(\.relays).reduce(into: []) { urls, relay in
      if let url = URL(string: relay), !urls.contains(url) { urls.append(url) }
    }
    preferredRelayURL = states.compactMap(\.preferredRelay).first.flatMap(URL.init(string:))
    hasOpenChat = states.contains(where: \.chatOpen)
    introductionSent = states.contains(where: \.introductionSent)
    let accepted = states.first { $0.relationship == .contact }
    switch (accepted ?? states.first)?.relationship {
    case nil: return
    case .contact:
      requestState = .none
      requestCreatedAt = nil
    case .incomingRequest:
      requestState = .incoming
      requestCreatedAt = requestCreatedAt ?? Date()
    case .outgoingRequest: requestState = .outgoing
    }
  }
}

extension ChatGroup {
  init?(_ group: Group) {
    guard let groupID = Data(hexEncoded: group.groupId), let owner = Data(hexEncoded: group.owner)
    else { return nil }
    self.init(
      groupID: groupID, name: group.name, relayURL: group.relayUrl, owner: owner,
      admins: group.admins.compactMap(Data.init(hexEncoded:)),
      members: group.members.compactMap(Data.init(hexEncoded:)),
      people: group.persons.compactMap(GroupMember.init),
      pendingInvitees: group.pendingInvitees.compactMap(Data.init(hexEncoded:)),
      epoch: group.epoch, dissolved: group.dissolved, isLeaving: group.leaving)
  }
}

extension GroupMember {
  init?(_ person: GroupPerson) {
    guard let id = Data(hexEncoded: person.personId) else { return nil }
    self.init(
      id: id, devices: person.devices.compactMap(Data.init(hexEncoded:)),
      expectedDevices: person.missing.count,
      role: person.isOwner ? .owner : person.isAdmin ? .admin : .member,
      isConfirmed: person.isConfirmed)
  }
}
