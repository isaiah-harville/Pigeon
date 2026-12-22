import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

// swiftlint:disable type_body_length identifier_name
@MainActor
final class MessageRequestTests: XCTestCase {
  func launchFresh(seed: Data, key: SymmetricKey, file: String, bus: TestBus) async throws
    -> SessionManager
  {
    wipeStoreFamily(key, file)
    return try await launchSession(seed: seed, key: key, file: file, bus: bus)
  }

  func addRemoteCard(
    of recipient: SessionManager, to sender: SessionManager, on bus: TestBus
  ) async throws {
    try await addCard(of: recipient, to: sender, on: bus, admission: .outgoingRequest)
  }

  func addCard(
    of recipient: SessionManager, to sender: SessionManager, on bus: TestBus,
    admission: ContactAdmission
  ) async throws {
    let card = try XCTUnwrap(recipient.myCard)
    XCTAssertTrue(
      sender.addContact(card, admission: admission))
    await bus.settle()
  }

  func testScannedContactCanBecomeOutgoingMessageRequest() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-scanned-a.store")
    wipeStoreFamily(keyB, "requests-scanned-b.store")
    let alice = try await launchSession(
      seed: randomSeed(), key: keyA, file: "requests-scanned-a.store", bus: bus)
    let bob = try await launchSession(
      seed: randomSeed(), key: keyB, file: "requests-scanned-b.store", bus: bus)
    alice.setMyName("Alice")
    await bus.settle()
    bob.setMyName("Bob")
    await bus.settle()

    let aliceCard = try XCTUnwrap(alice.myCard)
    XCTAssertTrue(
      bob.addContact(aliceCard, admission: .verifiedInPerson))
    await bus.settle()
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })

    XCTAssertTrue(bob.beginMessageRequest(to: aliceOnBob.id))
    await bus.settle()
    XCTAssertEqual(bob.contacts.first { $0.id == alice.memberID }?.requestState, .outgoing)
    XCTAssertTrue(try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID }).verifiedInPerson)
    XCTAssertTrue(bob.canSendMessage(to: aliceOnBob))

    bob.send("Hi Alice, it is Bob", to: aliceOnBob)
    await bus.settle()

    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    XCTAssertEqual(bobOnAlice.requestState, .incoming)
    XCTAssertFalse(bobOnAlice.verifiedInPerson)
    XCTAssertEqual(
      alice.messages(with: bobOnAlice).filter { !$0.system }.map(\.text),
      ["Hi Alice, it is Bob"])
    XCTAssertFalse(bob.canSendMessage(to: aliceOnBob))
  }

  // swiftlint:disable:next function_body_length
  func testUnknownSenderCanDeliverExactlyOneIntroductionThenRecipientAccepts() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-a.store")
    wipeStoreFamily(keyB, "requests-b.store")
    let a = try await launchSession(
      seed: randomSeed(), key: keyA, file: "requests-a.store", bus: bus)
    let b = try await launchSession(
      seed: randomSeed(), key: keyB, file: "requests-b.store", bus: bus)
    a.setMyName("Alice")
    await bus.settle()
    b.setMyName("Bob")
    await bus.settle()

    try await addRemoteCard(of: b, to: a, on: bus)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })

    XCTAssertEqual(bOnA.requestState, .outgoing)
    XCTAssertTrue(a.canSendMessage(to: bOnA))
    a.openConversation(.direct(b.memberID))
    await bus.settle()
    a.reportScreenshotTaken()
    await bus.settle()
    XCTAssertNil(
      b.contacts.first { $0.id == a.memberID },
      "system events cannot create an incoming request")
    a.send("Hello from Alice", to: bOnA)
    await bus.settle()

    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(aOnB.requestState, .incoming)
    XCTAssertEqual(b.incomingMessageRequests.map(\.id), [a.memberID])
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.map(\.text), ["Hello from Alice"])
    XCTAssertFalse(a.canSendMessage(to: bOnA))

    a.send("This must not be sent", to: bOnA)
    await bus.settle()
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.count, 1)
    a.reportScreenshotTaken()
    await bus.settle()
    XCTAssertFalse(
      b.messages(with: aOnB).contains { $0.event == .screenshot },
      "requests cannot use system events to bypass the one-introduction limit")
    let sharedRelay = try XCTUnwrap(URL(string: "wss://shared.example/ws"))
    a.relayURLs = [sharedRelay]
    a.shareRelay(sharedRelay, with: bOnA)
    await bus.settle()
    XCTAssertFalse(
      b.messages(with: aOnB).contains { $0.event == .relayRecommendation },
      "relay recommendations cannot be sent during a pending request")

    a.setEphemeral(true, for: bOnA)
    await bus.settle()
    XCTAssertFalse(a.isEphemeral(bOnA), "pending requests cannot change chat persistence")

    b.acceptMessageRequest(from: aOnB)
    await bus.settle()
    XCTAssertEqual(
      b.contacts.first { $0.id == a.memberID }?.requestState, ContactRequestState.none)
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)
    XCTAssertTrue(a.canSendMessage(to: bOnA))
    XCTAssertEqual(
      bus.state(of: a).contacts[b.memberID.hexEncoded]?.relationship,
      .contact)
    a.setEphemeral(true, for: bOnA)
    await bus.settle()
    XCTAssertEqual(
      bus.state(of: a).contacts[b.memberID.hexEncoded]?.relationship,
      .contact)
    XCTAssertTrue(a.isEphemeral(bOnA), "accepted chats can enable ephemeral mode")
    XCTAssertEqual(
      bus.state(of: a).contacts[b.memberID.hexEncoded]?.relationship,
      .contact)
    XCTAssertEqual(
      bus.state(of: b).contacts[a.memberID.hexEncoded]?.relationship,
      .contact)
    a.shareRelay(sharedRelay, with: bOnA)
    await bus.settle()
    XCTAssertEqual(
      a.messages(with: bOnA).last { $0.event == .relayRecommendation }?
        .relayRecommendationURLs,
      [sharedRelay.absoluteString])
    XCTAssertEqual(
      b.messages(with: aOnB).last { $0.event == .relayRecommendation }?
        .relayRecommendationURLs,
      [sharedRelay.absoluteString])
  }

  func testRemoteRequestWorksWhenSenderIsNotLexicographicInitiator() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-order-a.store")
    wipeStoreFamily(keyB, "requests-order-b.store")
    let sender = try await launchSession(
      seed: randomSeed(), key: keyA, file: "requests-order-a.store", bus: bus)
    let recipient = try await launchSession(
      seed: randomSeed(), key: keyB, file: "requests-order-b.store", bus: bus)

    try await addRemoteCard(of: recipient, to: sender, on: bus)
    let contact = try XCTUnwrap(sender.contacts.first { $0.id == recipient.memberID })
    XCTAssertFalse(
      recipient.contacts.first { $0.id == sender.memberID }?.introductionReceived ?? false)
    sender.send("One-sided hello", to: contact)
    await bus.settle()

    XCTAssertTrue(recipient.isPersistenceHealthy)
    XCTAssertTrue(
      recipient.contacts.first { $0.id == sender.memberID }?.introductionReceived ?? false)
    XCTAssertEqual(
      recipient.contacts.first { $0.id == sender.memberID }?.requestState, .incoming)
    let receivedContact = try XCTUnwrap(recipient.contacts.first { $0.id == sender.memberID })
    XCTAssertEqual(recipient.messages(with: receivedContact).last?.text, "One-sided hello")
  }

  func testIncomingRequestRejectsControlsAndRemembersEphemeralIntroduction() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-incoming-admission-a.store"
    let fileB = "requests-incoming-admission-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedB = randomSeed()
    let a = try await launchSession(seed: randomSeed(), key: keyA, file: fileA, bus: bus)
    let b = try await launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })
    a.applyEphemeral(true, for: b.memberID, announce: false)
    a.setEphemeral(false, for: bOnA)
    await bus.settle()
    XCTAssertNil(b.contacts.first { $0.id == a.memberID })

    b.applyEphemeral(true, for: a.memberID, announce: false)
    a.send("first introduction", to: bOnA)
    await bus.settle()
    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertTrue(b.isEphemeral(aOnB), "the recipient's local setting remains active")
    XCTAssertTrue(b.isPersistenceHealthy)
    XCTAssertTrue(b.contacts.first { $0.id == a.memberID }?.introductionReceived ?? false)
    XCTAssertEqual(b.messages(with: aOnB).filter { !$0.system }.count, 1)

    bus.disconnect(b)
    let relaunched = try await launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)
    let restored = try XCTUnwrap(relaunched.contacts.first { $0.id == a.memberID })
    XCTAssertTrue(relaunched.messages(with: restored).isEmpty)

    let forgedExtra = ChatMessage(mine: true, text: "second introduction", pending: true)
    a.transmit(forgedExtra, to: bOnA)
    await bus.settle()
    XCTAssertTrue(relaunched.messages(with: restored).isEmpty)
  }

  func testOutgoingAcceptanceMutationWaitsForEnclosingMessageTransaction() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-accept-transaction-a.store"
    let fileB = "requests-accept-transaction-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let a = try await launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try await launchSession(seed: randomSeed(), key: keyB, file: fileB, bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    a.acceptOutgoingRequest(from: b.memberID)
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)

    bus.disconnect(a)
    let relaunched = try await launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    XCTAssertEqual(relaunched.contacts.first { $0.id == b.memberID }?.requestState, .outgoing)
  }

  func testExpiredIncomingRequestsArePurgedAtLaunch() async throws {
    let bus = TestBus()
    let key = SymmetricKey(size: .bits256)
    let file = "requests-quarantine.store"
    wipeStoreFamily(key, file)
    let localSeed = randomSeed()
    let local = try await launchSession(seed: localSeed, key: key, file: file, bus: bus)
    let remote = try await launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-quarantine-remote.store", bus: bus)
    let card = try XCTUnwrap(remote.myCard)
    var expired = Contact(
      id: card.memberID, card: card.card, displayName: "Expired", relayURLs: card.relayURLs,
      verifiedInPerson: false, requestState: .incoming,
      requestCreatedAt: Date().addingTimeInterval(-SessionManager.incomingRequestLifetime - 1))
    expired.introductionReceived = true
    local.contacts.append(expired)
    XCTAssertTrue(local.persist())

    bus.disconnect(local)
    let relaunched = try await launchSession(seed: localSeed, key: key, file: file, bus: bus)
    XCTAssertFalse(relaunched.contacts.contains { $0.id == remote.memberID })
  }

  func testASenderStoredBeforeTheySentAnythingIsDroppedAtLaunch() async throws {
    let bus = TestBus()
    let key = SymmetricKey(size: .bits256)
    let file = "requests-silent-local.store"
    let seed = randomSeed()
    let local = try await launchFresh(seed: seed, key: key, file: file, bus: bus)
    let remote = try await launchFresh(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "requests-silent-remote.store", bus: bus)
    let card = try XCTUnwrap(remote.myCard)
    local.contacts.append(
      Contact(
        id: card.memberID, card: card.card, displayName: "Pending",
        verifiedInPerson: false, requestState: .incoming, requestCreatedAt: Date()))
    XCTAssertTrue(local.persist())

    bus.disconnect(local)
    let relaunched = try await launchSession(seed: seed, key: key, file: file, bus: bus)

    XCTAssertTrue(relaunched.contacts.isEmpty)
  }

}
// swiftlint:enable type_body_length identifier_name
