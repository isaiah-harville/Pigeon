import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Nothing said in an ephemeral chat reaches history, which can go to iCloud.
extension SessionEngineTests {
  private struct Talk {
    let fixture: Fixture
    let bob: Contact
    /// What Bob said while the chat was ephemeral.
    let secret: ChatMessage
    let bobsHistory: () -> [HistoryMessage]

    @MainActor var history: [HistoryMessage] { fixture.state.history.messages }
  }

  private func talkAfterAnEphemeralTime() async throws -> Talk {
    let fixture = try await makeFixture()
    let bob = try await addPeer("Bob", to: fixture)
    fixture.manager.setEphemeral(true, for: bob)
    await fixture.bus.settle()
    let peer = try XCTUnwrap(fixture.bus.engines[bob.id.hexEncoded])
    _ = try peer.sendText(
      memberId: fixture.state.memberID, text: "the secret", id: UUID().uuidString)
    await fixture.bus.settle()
    let secret = try XCTUnwrap(
      fixture.manager.messages(with: bob).first { $0.text == "the secret" })
    return Talk(
      fixture: fixture, bob: bob, secret: secret, bobsHistory: { peer.state.history.messages })
  }

  private func quotes(_ messages: [HistoryMessage]) -> [String?] {
    messages.compactMap { message in
      guard case .text(_, _, let reply, _, _, _) = message.body else { return nil }
      return .some(reply?.quote)
    }
  }

  func testAReplyAfterAnEphemeralTimeKeepsNoQuoteFromItOnEitherSide() async throws {
    let talk = try await talkAfterAnEphemeralTime()
    let manager = talk.fixture.manager
    manager.setEphemeral(false, for: talk.bob)
    await talk.fixture.bus.settle()

    manager.send("yes", answering: talk.secret, linkPreview: nil, to: talk.bob)
    await talk.fixture.bus.settle()

    XCTAssertEqual(quotes(talk.history), [nil])
    XCTAssertEqual(quotes(talk.bobsHistory()), [nil])
    let sent = try XCTUnwrap(manager.messages(with: talk.bob).last { !$0.system })
    XCTAssertEqual(sent.text, "yes")
    XCTAssertNil(sent.replySnippet)
  }

  func testAReplyInAnEphemeralChatQuotesAndIsNotKept() async throws {
    let talk = try await talkAfterAnEphemeralTime()
    let manager = talk.fixture.manager

    manager.send("yes", answering: talk.secret, linkPreview: nil, to: talk.bob)
    await talk.fixture.bus.settle()

    XCTAssertEqual(
      manager.messages(with: talk.bob).last { !$0.system }?.replySnippet, "the secret")
    XCTAssertEqual(quotes(talk.history), [])
    XCTAssertEqual(quotes(talk.bobsHistory()), [])
  }

  func testAReplyToAKeptMessageStillQuotesIt() async throws {
    let talk = try await talkAfterAnEphemeralTime()
    let manager = talk.fixture.manager
    manager.setEphemeral(false, for: talk.bob)
    manager.send("open", to: talk.bob)
    await talk.fixture.bus.settle()
    let open = try XCTUnwrap(manager.messages(with: talk.bob).last { $0.text == "open" })

    manager.send("indeed", answering: open, linkPreview: nil, to: talk.bob)

    XCTAssertEqual(quotes(talk.history), [nil, "open"])
  }

  func testAPhotoStillUploadingWhenTheChatStopsBeingEphemeralIsNotKept() async throws {
    let talk = try await talkAfterAnEphemeralTime()
    let manager = talk.fixture.manager
    let store = try XCTUnwrap(manager.mediaStore)
    defer { _ = store.wipe() }
    let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try Data("photo".utf8).write(to: source)
    defer { try? FileManager.default.removeItem(at: source) }
    let id = MessageAttachment.localID()
    try store.save(id, from: source)
    var photo = ChatMessage(mine: true, text: "look", pending: true)
    photo.replySnippet = "the secret"
    photo.attachments = [
      MessageAttachment(
        id: id, mediaType: "image/jpeg", fileName: nil, size: 5, width: 1, height: 1,
        durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .uploading)
    ]
    XCTAssertTrue(manager.record(photo, for: talk.bob.id))

    manager.setEphemeral(false, for: talk.bob)
    manager.uploadDirectAttachments(messageID: photo.id, contactID: talk.bob.id)
    for _ in 0..<50 where manager.attachmentTransfers.isActive(photo.id.uuidString) {
      try await Task.sleep(for: .milliseconds(20))
    }
    await talk.fixture.bus.settle()

    XCTAssertEqual(
      manager.conversationStore.message(id: photo.id, for: talk.bob.id)?.delivery, .delivered)
    XCTAssertEqual(quotes(talk.history), [])
    XCTAssertEqual(quotes(talk.bobsHistory()), [nil])
  }

  func testARelaySharedInAnEphemeralTimeIsNotSentAgainAfterIt() async throws {
    let talk = try await talkAfterAnEphemeralTime()
    let manager = talk.fixture.manager
    var shared = ChatMessage(mine: true, text: "You shared a relay", pending: true)
    shared.system = true
    shared.event = .relayRecommendation
    shared.relayRecommendationURLs = ["wss://relay.example/ws"]
    XCTAssertTrue(manager.record(shared, for: talk.bob.id))
    XCTAssertTrue(manager.canResend(shared, to: talk.bob))
    manager.setEphemeral(false, for: talk.bob)

    XCTAssertFalse(manager.canResend(shared, to: talk.bob))
    manager.resend(shared, to: talk.bob)
    await talk.fixture.bus.settle()

    XCTAssertTrue(talk.history.isEmpty)
    XCTAssertTrue(talk.bobsHistory().isEmpty)
  }
}
