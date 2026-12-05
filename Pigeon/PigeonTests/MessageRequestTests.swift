import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

// swiftlint:disable type_body_length identifier_name
@MainActor
final class MessageRequestTests: XCTestCase {
  func launchFresh(seed: Data, key: SymmetricKey, file: String, bus: TestBus) throws
    -> SessionManager
  {
    wipeStoreFamily(key, file)
    return try launchSession(seed: seed, key: key, file: file, bus: bus)
  }

  func addRemoteCard(of recipient: SessionManager, to sender: SessionManager) throws {
    try addCard(of: recipient, to: sender, admission: .outgoingRequest)
  }

  func addCard(
    of recipient: SessionManager, to sender: SessionManager, admission: ContactAdmission
  ) throws {
    let card = try XCTUnwrap(recipient.myCard)
    XCTAssertTrue(
      sender.addContact(card, admission: admission))
  }

  func testScannedContactCanBecomeOutgoingMessageRequest() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-scanned-a.store")
    wipeStoreFamily(keyB, "requests-scanned-b.store")
    let alice = try launchSession(
      seed: randomSeed(), key: keyA, file: "requests-scanned-a.store", bus: bus)
    let bob = try launchSession(
      seed: randomSeed(), key: keyB, file: "requests-scanned-b.store", bus: bus)
    alice.setMyName("Alice")
    bob.setMyName("Bob")

    let aliceCard = try XCTUnwrap(alice.myCard)
    XCTAssertTrue(
      bob.addContact(aliceCard, admission: .verifiedInPerson))
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })

    XCTAssertTrue(bob.beginMessageRequest(to: aliceOnBob.id))
    XCTAssertEqual(bob.contacts.first { $0.id == alice.memberID }?.requestState, .outgoing)
    XCTAssertTrue(try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID }).verifiedInPerson)
    XCTAssertTrue(bob.canSendMessage(to: aliceOnBob))

    bob.send("Hi Alice, it is Bob", to: aliceOnBob)

    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    XCTAssertEqual(bobOnAlice.requestState, .incoming)
    XCTAssertFalse(bobOnAlice.verifiedInPerson)
    XCTAssertEqual(
      alice.messages(with: bobOnAlice).filter { !$0.system }.map(\.text),
      ["Hi Alice, it is Bob"])
    XCTAssertFalse(bob.canSendMessage(to: aliceOnBob))
  }

  // swiftlint:disable:next function_body_length
  func testUnknownSenderCanDeliverExactlyOneIntroductionThenRecipientAccepts() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-a.store")
    wipeStoreFamily(keyB, "requests-b.store")
    let a = try launchSession(seed: randomSeed(), key: keyA, file: "requests-a.store", bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: "requests-b.store", bus: bus)
    a.setMyName("Alice")
    b.setMyName("Bob")

    try addRemoteCard(of: b, to: a)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })

    XCTAssertEqual(bOnA.requestState, .outgoing)
    XCTAssertTrue(a.canSendMessage(to: bOnA))
    a.openConversation(.direct(b.memberID))
    a.reportScreenshotTaken()
    XCTAssertNil(
      b.contacts.first { $0.id == a.memberID },
      "system events cannot create an incoming request")
    a.send("Hello from Alice", to: bOnA)

    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(aOnB.requestState, .incoming)
    XCTAssertEqual(b.incomingMessageRequests.map(\.id), [a.memberID])
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.map(\.text), ["Hello from Alice"])
    XCTAssertFalse(a.canSendMessage(to: bOnA))

    a.send("This must not be sent", to: bOnA)
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.count, 1)
    a.reportScreenshotTaken()
    XCTAssertFalse(
      b.messages(with: aOnB).contains { $0.event == .screenshot },
      "requests cannot use system events to bypass the one-introduction limit")
    let sharedRelay = try XCTUnwrap(URL(string: "wss://shared.example/ws"))
    a.relayURLs = [sharedRelay]
    a.shareRelay(sharedRelay, with: bOnA)
    XCTAssertFalse(
      b.messages(with: aOnB).contains { $0.event == .relayRecommendation },
      "relay recommendations cannot be sent during a pending request")

    a.setEphemeral(true, for: bOnA)
    a.setChatUsesBluetooth(true, for: bOnA)
    XCTAssertFalse(a.isEphemeral(bOnA), "pending requests cannot change chat persistence")
    XCTAssertFalse(
      a.bluetoothChatIDs.contains(b.memberID), "pending requests cannot change transport")

    b.acceptMessageRequest(from: aOnB)
    XCTAssertEqual(
      b.contacts.first { $0.id == a.memberID }?.requestState, ContactRequestState.none)
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)
    XCTAssertTrue(a.canSendMessage(to: bOnA))
    XCTAssertEqual(
      try a.coreClient?.stateSnapshot().pairwiseContacts.first { $0.memberID == b.memberID }?
        .relationship,
      .contact)
    a.setEphemeral(true, for: bOnA)
    XCTAssertEqual(
      try a.coreClient?.stateSnapshot().pairwiseContacts.first { $0.memberID == b.memberID }?
        .relationship,
      .contact)
    a.setChatUsesBluetooth(true, for: bOnA)
    XCTAssertTrue(a.isEphemeral(bOnA), "accepted chats can enable ephemeral mode")
    XCTAssertTrue(a.bluetoothChatIDs.contains(b.memberID), "accepted chats can switch transport")
    XCTAssertEqual(
      try a.coreClient?.stateSnapshot().pairwiseContacts.first { $0.memberID == b.memberID }?
        .relationship,
      .contact)
    XCTAssertEqual(
      try b.coreClient?.stateSnapshot().pairwiseContacts.first { $0.memberID == a.memberID }?
        .relationship,
      .contact)
    a.shareRelay(sharedRelay, with: bOnA)
    XCTAssertEqual(
      a.messages(with: bOnA).last { $0.event == .relayRecommendation }?
        .relayRecommendationURLs,
      [sharedRelay.absoluteString])
    XCTAssertEqual(
      b.messages(with: aOnB).last { $0.event == .relayRecommendation }?
        .relayRecommendationURLs,
      [sharedRelay.absoluteString])
  }

  func testRemoteRequestWorksWhenSenderIsNotLexicographicInitiator() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-order-a.store")
    wipeStoreFamily(keyB, "requests-order-b.store")
    let sender = try launchSession(
      seed: randomSeed(), key: keyA, file: "requests-order-a.store", bus: bus)
    let recipient = try launchSession(
      seed: randomSeed(), key: keyB, file: "requests-order-b.store", bus: bus)

    try addRemoteCard(of: recipient, to: sender)
    let contact = try XCTUnwrap(sender.contacts.first { $0.id == recipient.memberID })
    XCTAssertFalse(
      recipient.contacts.first { $0.id == sender.memberID }?.introductionReceived ?? false)
    sender.send("One-sided hello", to: contact)

    XCTAssertTrue(recipient.isPersistenceHealthy)
    XCTAssertTrue(
      recipient.contacts.first { $0.id == sender.memberID }?.introductionReceived ?? false)
    XCTAssertEqual(
      recipient.contacts.first { $0.id == sender.memberID }?.requestState, .incoming)
    let receivedContact = try XCTUnwrap(recipient.contacts.first { $0.id == sender.memberID })
    XCTAssertEqual(recipient.messages(with: receivedContact).last?.text, "One-sided hello")
  }

  func testIncomingRequestRejectsControlsAndRemembersEphemeralIntroduction() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-incoming-admission-a.store"
    let fileB = "requests-incoming-admission-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedB = randomSeed()
    let a = try launchSession(seed: randomSeed(), key: keyA, file: fileA, bus: bus)
    let b = try launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)

    try addRemoteCard(of: b, to: a)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })
    a.applyEphemeral(true, for: b.memberID, announce: false)
    a.sendEphemeralState(to: bOnA)
    XCTAssertNil(b.contacts.first { $0.id == a.memberID })

    b.applyEphemeral(true, for: a.memberID, announce: false)
    a.send("first introduction", to: bOnA)
    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertTrue(b.isEphemeral(aOnB), "the recipient's local setting remains active")
    XCTAssertTrue(b.isPersistenceHealthy)
    XCTAssertTrue(b.contacts.first { $0.id == a.memberID }?.introductionReceived ?? false)
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.count, 1)

    bus.disconnect(b.myID)
    let relaunched = try launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)
    let restored = try XCTUnwrap(relaunched.contacts.first { $0.id == a.memberID })
    XCTAssertTrue(relaunched.messages(with: restored).isEmpty)

    let forgedExtra = ChatMessage(mine: true, text: "second introduction", pending: true)
    a.transmit(forgedExtra, to: bOnA)
    XCTAssertTrue(relaunched.messages(with: restored).isEmpty)
  }

  func testOutgoingAcceptanceMutationWaitsForEnclosingMessageTransaction() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-accept-transaction-a.store"
    let fileB = "requests-accept-transaction-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let a = try launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: fileB, bus: bus)

    try addRemoteCard(of: b, to: a)
    a.acceptOutgoingRequest(from: b.memberID)
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)

    bus.disconnect(a.myID)
    let relaunched = try launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    XCTAssertEqual(relaunched.contacts.first { $0.id == b.memberID }?.requestState, .outgoing)
  }

  func testIncomingRequestQuarantineIsBoundedAndExpiredEntriesArePurged() throws {
    let bus = TestBus()
    let key = SymmetricKey(size: .bits256)
    let file = "requests-quarantine.store"
    wipeStoreFamily(key, file)
    let localSeed = randomSeed()
    let local = try launchSession(seed: localSeed, key: key, file: file, bus: bus)
    let remote = try launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-quarantine-remote.store", bus: bus)
    let card = try XCTUnwrap(remote.myCard)
    let expired = Contact(
      card: card.card, displayName: "Expired", relayURLs: card.relayURLs,
      verifiedInPerson: false, requestState: .incoming,
      requestCreatedAt: Date().addingTimeInterval(-SessionManager.incomingRequestLifetime - 1))
    local.contacts.append(expired)
    XCTAssertTrue(local.persist())

    bus.disconnect(local.myID)
    let relaunched = try launchSession(seed: localSeed, key: key, file: file, bus: bus)
    XCTAssertFalse(relaunched.contacts.contains { $0.id == remote.memberID })
  }

  func testIncomingRequestRelaysRemainInactiveUntilAcceptance() throws {
    let bus = TestBus()
    let local = try launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-relay-policy-local.store", bus: bus)
    let remote = try launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-relay-policy-remote.store", bus: bus)
    let card = try XCTUnwrap(remote.myCard)
    local.contacts.append(
      Contact(
        card: card.card, displayName: "Requester",
        relayURLs: [try XCTUnwrap(URL(string: "wss://relay.example"))],
        verifiedInPerson: false,
        requestState: .incoming, requestCreatedAt: Date()))

    XCTAssertTrue(local.relayEligibleContactIDs.isEmpty)
    local.contacts[0].requestState = .none
    XCTAssertEqual(local.relayEligibleContactIDs, [remote.memberID])
  }

  func testPreIntroductionStageIsShortLivedAndUserClearable() throws {
    let bus = TestBus()
    let local = try launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-short-stage-local.store", bus: bus)
    let remote = try launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-short-stage-remote.store", bus: bus)
    let card = try XCTUnwrap(remote.myCard)
    local.contacts.append(
      Contact(
        card: card.card, displayName: "Pending",
        verifiedInPerson: false, requestState: .incoming,
        requestCreatedAt: Date().addingTimeInterval(
          -SessionManager.preIntroductionLifetime - 1)))

    XCTAssertTrue(local.purgeExpiredIncomingRequests(now: Date()))
    XCTAssertTrue(local.contacts.isEmpty)

    local.contacts.append(
      Contact(
        card: card.card, displayName: "Pending",
        verifiedInPerson: false, requestState: .incoming, requestCreatedAt: Date()))
    XCTAssertEqual(local.stagedIncomingRequestCount, 1)
    local.clearStagedIncomingRequests()
    XCTAssertTrue(local.contacts.isEmpty)
  }

}
// swiftlint:enable type_body_length identifier_name
