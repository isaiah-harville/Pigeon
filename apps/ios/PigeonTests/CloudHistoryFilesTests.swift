import PigeonClientSDK
import XCTest

@testable import Pigeon
@testable import PigeonFFI

/// Photos and files in iCloud history, once no relay has them any more.
@MainActor
final class CloudHistoryFilesTests: CloudHistoryTestCase {
  private let bytes = Data((0..<3_000).map { UInt8(truncatingIfNeeded: $0) })

  /// A phone that holds files Bob sent, and one that could not be fetched.
  private func phoneWithFiles(
    _ count: Int, quiet: Duration = .seconds(3_600)
  ) async throws -> (SessionManager, Contact) {
    let phone = try phone()
    phone.quiet = quiet
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    let messages = (0..<count).compactMap { _ in
      var message = ChatMessage(mine: false, text: "")
      message.attachments = [file()]
      return message.imported(me: session.memberID.hexEncoded, peer: bob.id.hexEncoded)
    }
    XCTAssertEqual(messages.count, count)
    try XCTUnwrap(session.engine).importHistory(
      import: HistoryImport(messages: messages, removed: [], ephemeral: [], notes: []))
    session.releaseEngine()

    session = try await phone.launch()
    let media = try XCTUnwrap(session.mediaStore)
    for message in session.messages(with: bob) {
      let attachment = try XCTUnwrap(message.attachments.first)
      try save(attachment.id, in: media)
      session.fetchAttachment(attachment, at: place(of: message, with: bob))
    }
    return (session, bob)
  }

  private func save(_ id: String, in media: MediaStore) throws {
    let workspace = try MediaPreparer.makeWorkspace()
    defer { try? FileManager.default.removeItem(at: workspace) }
    let plain = workspace.appendingPathComponent("plain")
    try bytes.write(to: plain)
    try media.save(id, from: plain)
  }

  private func file() -> MessageAttachment {
    var pointer = Pigeon_Wire_V1_AttachmentPointer()
    pointer.relayURL = "wss://files.example/ws"
    pointer.chunkLocators = [randomSeed()]
    pointer.key = randomSeed()
    pointer.size = UInt64(bytes.count)
    pointer.mediaType = "application/pdf"
    pointer.fileName = "plan.pdf"
    return MessageAttachment(received: PigeonAttachmentPointer(proto: pointer))
  }

  private func place(of message: ChatMessage, with contact: Contact) -> AttachmentLocation {
    .direct(contactID: contact.id, messageID: message.id)
  }

  private func files(_ session: SessionManager, _ contact: Contact) -> [MessageAttachment] {
    session.conversationStore.messages(for: contact.id).flatMap(\.attachments)
  }

  func testAnotherPhoneGetsAFileThatNoRelayHas() async throws {
    let (old, bob) = try await phoneWithFiles(3)
    try await iCloud(old).turnOn()
    XCTAssertNil(try iCloud(old).problem)
    XCTAssertNil(try iCloud(old).files)
    XCTAssertTrue(files(old, bob).allSatisfy(\.isInHistory))

    let new = try await newPhoneSees()
    XCTAssertEqual(files(new, bob).map(\.state), [.remote, .remote, .remote])
    let message = try XCTUnwrap(new.conversationStore.messages(for: bob.id).first)
    let wanted = try XCTUnwrap(message.attachments.first)
    new.fetchAttachment(wanted, at: place(of: message, with: bob))

    try await eventually { self.files(new, bob).first?.state == .stored }
    XCTAssertEqual(try new.mediaStore?.data(wanted.id), bytes)
    XCTAssertTrue(new.filesForHistory.isEmpty)
  }

  func testAFileSentToThisPhoneDoesNotWaitForICloud() async throws {
    let (session, bob) = try await phoneWithFiles(1)
    let message = try XCTUnwrap(session.conversationStore.messages(for: bob.id).first)
    let wanted = try XCTUnwrap(message.attachments.first)
    let here = try XCTUnwrap(session.historyPlace(of: wanted, at: place(of: message, with: bob)))
    XCTAssertFalse(here.isFromElsewhere)
    let engine = FakeEngine(
      state: FakeClientState(memberID: session.memberID.hexEncoded, name: "Alice", relays: []))
    engine.relayFile = bytes
    let transfer = EngineTransfer(
      engine: engine, store: try XCTUnwrap(session.mediaStore), progress: { _ in })

    let fetched = await transfer.fetch(wanted, keptAs: here)

    XCTAssertEqual(fetched.state, .stored)
    XCTAssertEqual(engine.historyFetches, 0)
    let elsewhere = HistoryFilePlace(message: here.message, index: 0, isFromElsewhere: true)
    _ = await transfer.fetch(wanted, keptAs: elsewhere)
    XCTAssertEqual(engine.historyFetches, 1)

    engine.relayFile = nil
    engine.historyFile = bytes
    let kept = await transfer.fetch(wanted, keptAs: here)
    XCTAssertEqual(kept.state, .stored)
    XCTAssertTrue(kept.isInHistory)
  }

  func testTheWarningCountsFilesThatGoToICloudOnceMore() async throws {
    let (session, _) = try await phoneWithFiles(2)
    XCTAssertEqual(session.historyFileSize, HistoryFileSize(inICloud: 6_000, onPhone: 6_000))
    try await iCloud(session).turnOn()
    try iCloud(session).stopSyncing()
    XCTAssertEqual(session.historyFileSize, HistoryFileSize(inICloud: 6_000, onPhone: 0))
  }

  func testAFullPhoneDoesNotSyncAgainUntilSomethingChanges() async throws {
    let (old, _) = try await phoneWithFiles(1, quiet: .zero)
    let history = try iCloud(old)
    history.freeBytes = { 400 * 1_024 * 1_024 }
    await history.turnOn()
    try await Task.sleep(for: .milliseconds(300))
    let before = await cloud.calls
    try await Task.sleep(for: .milliseconds(300))
    let after = await cloud.calls
    XCTAssertEqual(before, after)
    XCTAssertEqual(history.problem, .phoneFull)
  }

  func testAFullPhoneStillSyncsItsMessagesAndSaysThatFilesWait() async throws {
    let (old, bob) = try await phoneWithFiles(2)
    let history = try iCloud(old)
    history.freeBytes = { 400 * 1_024 * 1_024 }
    await history.turnOn()
    XCTAssertEqual(history.problem, .phoneFull)
    XCTAssertEqual(history.files, CloudHistory.FileProgress(done: 0, total: 2))
    var media = await cloud.mediaCount
    XCTAssertEqual(media, 0)
    let new = try await newPhoneSees()
    XCTAssertEqual(files(new, bob).count, 2)

    history.freeBytes = { 4_000 * 1_024 * 1_024 }
    await history.sync()
    XCTAssertNil(history.problem)
    media = await cloud.mediaCount
    XCTAssertGreaterThan(media, 1)
  }

  func testAFileThatDoesNotOpenIsCountedAndHoldsUpNoOther() async throws {
    let (old, bob) = try await phoneWithFiles(3)
    let damaged = files(old, bob)[1]
    let media = try XCTUnwrap(old.mediaStore)
    try Data("damaged".utf8).write(
      to: media.directory.appendingPathComponent(damaged.id).appendingPathExtension("media"))

    try await iCloud(old).turnOn()

    XCTAssertEqual(try iCloud(old).skippedFiles, [damaged.id])
    XCTAssertNil(try iCloud(old).problem)
    XCTAssertEqual(files(old, bob).map(\.isInHistory), [true, false, true])
  }

  func testNoFileIsCopiedUntilICloudHistoryIsOn() async throws {
    let (old, bob) = try await phoneWithFiles(1)
    try await iCloud(old).sync()
    XCTAssertFalse(files(old, bob).contains(where: \.isInHistory))
    XCTAssertEqual(old.filesForHistory.count, 1)
  }

  func testAFileOfAMessageThatHistoryDoesNotHoldStaysOut() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    session.setEphemeral(true, for: bob)
    var message = ChatMessage(mine: false, text: "")
    var attachment = file()
    attachment.state = .stored
    message.attachments = [attachment]
    XCTAssertTrue(session.record(message, for: bob.id))
    session.setEphemeral(false, for: bob)

    XCTAssertEqual(files(session, bob).count, 1)
    XCTAssertTrue(session.filesForHistory.isEmpty)
    try await iCloud(session).turnOn()
    let media = await cloud.mediaCount
    XCTAssertEqual(media, 0)
  }

  func testAFileThatTheRelayDroppedIsTriedAgainAfterASync() async throws {
    let (old, bob) = try await phoneWithFiles(1)
    old.setAttachmentState(
      .uploading, id: files(old, bob)[0].id,
      at: place(of: old.conversationStore.messages(for: bob.id)[0], with: bob))
    try await iCloud(old).turnOn()
    let new = try await newPhoneSees()
    let place = place(of: new.conversationStore.messages(for: bob.id)[0], with: bob)
    new.setAttachmentState(.missing, id: files(new, bob)[0].id, at: place)
    old.setAttachmentState(
      .stored, id: files(old, bob)[0].id,
      at: self.place(of: old.conversationStore.messages(for: bob.id)[0], with: bob))
    try await iCloud(old).sync()

    try await iCloud(new).sync()

    XCTAssertEqual(files(new, bob)[0].state, .remote)
  }
}
