import PigeonClientSDK
import XCTest

@testable import Pigeon

/// What must never leave the phone, checked on a second phone that opens all
/// of the cloud.
@MainActor
final class CloudHistoryPrivacyTests: CloudHistoryTestCase {
  func testNothingOfAnEphemeralChatReachesICloudAlsoOnceTheChatIsOrdinary() async throws {
    let phone = try phone()
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    try await iCloud(session).turnOn()
    session.send("ordinary", to: bob)
    session.setEphemeral(true, for: bob)
    session.send("not for long", to: bob)
    try await iCloud(session).sync()
    let secret = try lastDelivered(in: session, to: bob)
    session.setEphemeral(false, for: bob)
    let current = try XCTUnwrap(session.contacts.first)
    XCTAssertTrue(session.edit(secret, to: "changed afterwards", in: current))
    session.toggleReaction("👍", for: secret, in: current)
    session.send("ordinary again", to: current)
    try await iCloud(session).sync()
    XCTAssertEqual(
      texts(session, bob.id), ["ordinary", "changed afterwards", "ordinary again"])
    session.releaseEngine()

    session = try await phone.launch()
    try await iCloud(session).stopSyncing()
    try await iCloud(session).turnOn()

    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["ordinary", "ordinary again"])
    let shown = new.conversationStore.messages(for: bob.id)
    XCTAssertTrue(shown.allSatisfy { $0.edits == nil && $0.personalReaction == nil })
  }

  func testNotesStayOnThePhone() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    let message = try lastDelivered(in: old, to: bob)
    old.setDelivery(.failed, messageID: message.id, contactID: bob.id)
    old.persist()
    XCTAssertFalse(try XCTUnwrap(old.engine).historyNotes().isEmpty)
    try await iCloud(old).turnOn()

    let new = try await newPhoneSees()
    XCTAssertTrue(try XCTUnwrap(new.engine).historyNotes().isEmpty)
    XCTAssertNil(new.conversationStore.messages(for: bob.id).last?.delivery)
  }

  func testWhatOnlyThisPhoneShowsSurvivesAnImport() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let new = try await phone().launch()
    let carol = try addBob(to: new)
    new.setEphemeral(true, for: carol)
    new.send("not for long", to: carol)

    try await iCloud(new).turnOn()

    XCTAssertEqual(texts(new, bob.id), ["hello"])
    XCTAssertEqual(texts(new, carol.id), ["not for long"])
  }

  func testAMessageDeletedForMeIsGoneOnBothPhones() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("keep", to: bob)
    old.send("forget", to: bob)
    try await iCloud(old).turnOn()
    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["keep", "forget"])

    old.deleteForMe(try lastDelivered(in: old, to: bob), in: bob)
    XCTAssertEqual(texts(old, bob.id), ["keep"])
    try await iCloud(old).sync()
    try await iCloud(new).sync()

    XCTAssertEqual(texts(new, bob.id), ["keep"])
  }

  private func lastDelivered(in session: SessionManager, to contact: Contact) throws -> ChatMessage
  {
    let message = try XCTUnwrap(session.messages(with: contact).last { !$0.system })
    session.setDelivery(.delivered, messageID: message.id, contactID: contact.id)
    return try XCTUnwrap(session.conversationStore.message(id: message.id, for: contact.id))
  }
}
