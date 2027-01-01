import Foundation
import PigeonClientSDK

/// What one fake engine keeps across a relaunch.
nonisolated final class FakeClientState: @unchecked Sendable {
  let memberID: String
  var name: String
  var relays: [String]
  var contacts: [String: PigeonClientSDK.Contact] = [:]
  var blocked: [BlockedMember] = []
  var events: [Event] = []
  /// Every command id this client ever sent under.
  var sentIDs: Set<String> = []
  var outbox: [FakeDelivery] = []
  /// Messages held until the contact's chat opens.
  var waiting: [String: [FakeDelivery]] = [:]
  var pushTokens: [String?] = []
  var isExported = false
  var history = FakeHistory()
  var groups: [Group] = []
  var invites: [Invite] = []
  var joins: [InviteJoin] = []
  /// Who has each of this client's group messages.
  var delivered: [String: Set<String>] = [:]
  /// The devices of each person who linked several, by person id.
  var persons: [String: FakePerson] = [:]
  /// This user's own devices.
  var linkedDevices: [LinkedDevice] = []
  var contactsNotReadingLinks: [String] = []
  /// Groups with no entry can't be upgraded by this client.
  var groupUpgrades: [String: GroupUpgrade] = [:]
  var readsLinkedDevices = false
  var pendingLink: PendingLink?
  var hasCopiesToSend = false
  var linkCalls: [String] = []
  var approvals: [DeviceApproval] = []
  var historyCodes: [HistoryCode] = []
  var transfers: [HistoryTransfer] = []
  var askedAs: [String] = []
  /// The introductions this client has shown its user, by sender.
  var introductions: Set<String> = []

  init(memberID: String, name: String, relays: [String]) {
    self.memberID = memberID
    self.name = name
    self.relays = relays
  }

  var reference: ContactRef { ContactRef(memberId: memberID, name: name) }

  func devices(of recipient: String) -> [String] { persons[recipient]?.devices ?? [recipient] }

  /// Says that `devices` are one person's, as the engine does once it read
  /// their device list.
  func link(_ devices: [String], as person: String) {
    let joined = devices.filter { persons[person]?.devices.contains($0) != true }
    persons[person, default: FakePerson()].devices = devices
    for device in devices {
      contacts[device]?.conversationId = person
      history.link(device, to: person)
    }
    for device in joined { emit(.person(event: .conversationRenamed(from: device, to: person))) }
  }

  /// A new group takes the place of the only one, once everybody has answered.
  func finishUpgrade(leavingOut left: [String] = []) -> String {
    let old = groups[0]
    var new = old
    new.groupId = String(repeating: "ab", count: 32)
    new.members.removeAll(where: left.contains)
    groups.append(new)
    groupUpgrades[old.groupId] = .fake(.upgraded, otherGroup: new.groupId, onlyHere: left)
    groupUpgrades[new.groupId] = .fake(.notNeeded, otherGroup: old.groupId)
    emit(.groupCreated(groupId: new.groupId, name: new.name, owner: new.owner))
    return new.groupId
  }

  func emit(_ body: EventBody) {
    events.append(Event(id: UUID().uuidString, body: body))
  }
}

nonisolated struct FakePerson {
  var devices: [String] = []
}

/// One thing on its way from a client to another over a relay.
nonisolated struct FakeDelivery {
  enum Payload {
    case hello
    case welcome
    case accepted(String)
    case application(EventBody)
    case receipt(String)
    case group(Group)
    case groupEvent(EventBody)
    case groupReceipt(groupID: String, messageID: String)
  }

  let from: String
  let to: String
  let payload: Payload
  /// The id a `sent` event names. Nil for what no history shows.
  var messageID: String?
}

nonisolated extension FakeClientState {
  /// Applies a delivery the way the engine does, and queues what it answers.
  func receive(_ delivery: FakeDelivery, sender: ContactRef, relays: [String]) {
    if receiveGroup(delivery) { return }
    guard !blocked.contains(where: { $0.memberId == delivery.from }) else { return }
    switch delivery.payload {
    case .hello:
      if contacts[delivery.from] == nil {
        contacts[delivery.from] = .fake(sender, relays: relays, .incomingRequest)
      }
      contacts[delivery.from]?.chatOpen = true
      send(.welcome, to: delivery.from)
    case .welcome:
      contacts[delivery.from]?.chatOpen = true
      outbox += waiting.removeValue(forKey: delivery.from) ?? []
    case .accepted(let id):
      contacts[delivery.from]?.relationship = .contact
      emit(.accepted(by: sender, acceptanceId: id))
    case .receipt(let id): emit(.delivered(to: sender, messageId: id))
    case .application(let body): receive(body, delivery: delivery)
    case .group, .groupEvent, .groupReceipt: break
    }
  }

  private func receiveGroup(_ delivery: FakeDelivery) -> Bool {
    switch delivery.payload {
    case .group(let group):
      let isNew = !groups.contains { $0.groupId == group.groupId }
      groups = groups.filter { $0.groupId != group.groupId } + [group]
      if isNew {
        emit(.groupCreated(groupId: group.groupId, name: group.name, owner: group.owner))
      }
    case .groupEvent(let body):
      emit(body)
      if case .groupMessage(let group, _, let id, _, _, _, _) = body {
        send(.groupReceipt(groupID: group, messageID: id), to: delivery.from)
      }
    case .groupReceipt(let group, let id):
      delivered[id, default: []].insert(delivery.from)
      let intended = groups.first { $0.groupId == group }?.members.count ?? 1
      emit(.groupDelivered(
        groupId: group, messageId: id, delivered: UInt32(delivered[id]?.count ?? 0),
        intended: UInt32(max(0, intended - 1))))
    default: return false
    }
    return true
  }

  private func receive(_ body: EventBody, delivery: FakeDelivery) {
    guard let contact = contacts[delivery.from] else { return }
    if contact.relationship == .incomingRequest {
      guard case .message = body, introductions.insert(delivery.from).inserted else { return }
    }
    if contact.relationship == .outgoingRequest {
      contacts[delivery.from]?.relationship = .contact
    }
    emit(body)
    if let id = delivery.messageID { send(.receipt(id), to: delivery.from) }
  }

  func send(_ payload: FakeDelivery.Payload, to member: String, messageID: String? = nil) {
    let delivery = FakeDelivery(
      from: memberID, to: member, payload: payload, messageID: messageID)
    if case .application = payload, contacts[member]?.chatOpen != true {
      waiting[member, default: []].append(delivery)
    } else {
      outbox.append(delivery)
    }
  }
}

nonisolated extension GroupUpgrade {
  static func fake(
    _ step: GroupUpgradeStep, waitingFor: [String] = [], otherGroup: String? = nil,
    onlyHere: [String] = [], canCancel: Bool = false
  ) -> GroupUpgrade {
    GroupUpgrade(
      step: step, waitingFor: waitingFor, otherGroup: otherGroup, onlyHere: onlyHere,
      canCancel: canCancel)
  }
}

nonisolated extension PigeonClientSDK.Contact {
  static func fake(
    _ reference: ContactRef, relays: [String], _ relationship: Relationship
  ) -> PigeonClientSDK.Contact {
    PigeonClientSDK.Contact(
      memberId: reference.memberId, name: reference.name, relays: relays,
      relationship: relationship, trust: .unverified, preferredRelay: nil, chatOpen: false,
      introductionSent: false, conversationId: reference.memberId)
  }
}
