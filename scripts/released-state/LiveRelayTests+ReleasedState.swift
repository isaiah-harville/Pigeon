import CoreGraphics
import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Alice chats with made-up people on a released app, and what her app then has
/// on disk is written out for EngineUpgradeTests. scripts/write-released-state.sh
/// compiles this into that release.
extension LiveRelayTests {
  private struct Meta: Encodable {
    var file: String, key: Data, seed: Data
    var bob: Data, carol: Data, mallory: Data, dave: Data, erin: Data
    var birds: Data, owls: Data, queuedID: String, myID: Data, safetyNumber: String, bobLink: String
    var files: [String: Data]
  }

  func testWriteReleasedState() async throws {
    guard let path = ProcessInfo.processInfo.environment["PIGEON_RELEASED_STATE_DIR"] else {
      throw XCTSkip("scripts/write-released-state.sh sets PIGEON_RELEASED_STATE_DIR.")
    }
    let root = URL(fileURLWithPath: path)
    let file = "upgrade-alice.store"
    let key = SymmetricKey(size: .bits256)
    let seed = Data(repeating: 0xa1, count: 32)
    wipeStoreFamily(key, file)
    var alice: SessionManager? = SessionManager(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: seed)))
    let a = try XCTUnwrap(alice)
    a.useSeededScopedKeys(seed)
    try a.attachStore(EncryptedStore(key: key, fileName: file))
    a.setMyName("Alice")
    a.setAppActive(true)
    let b = try launch("Bob")
    let c = try launch("Carol")
    let m = try launch("Mallory")
    let e = try launch("Erin")
    try await eventually("mailboxes") {
      [a, b, c, m, e].allSatisfy { $0.relay?.linkState == .online }
    }
    try await pair(requester: b, accepter: a)
    try await pair(requester: a, accepter: c)
    try await pair(requester: m, accepter: a)
    let bobID = try XCTUnwrap(b.myMemberID)
    let carolID = try XCTUnwrap(c.myMemberID)
    let aliceID = try XCTUnwrap(a.myMemberID)
    func contact(_ s: SessionManager, _ id: Data) throws -> Contact {
      try XCTUnwrap(s.contacts.first { $0.id == id })
    }
    // In person: both scan.
    XCTAssertTrue(a.addContact(try XCTUnwrap(b.myCard), admission: .verifiedInPerson))
    // Erin asks, and Alice asks Dave, whose phone is off.
    XCTAssertTrue(e.addContact(try XCTUnwrap(a.myCard), admission: .outgoingRequest))
    e.send("May I join?", to: try contact(e, aliceID))
    let dave = try PigeonContactCard(
      rootPublicKey: MLDSA65.PrivateKey().publicKey.rawRepresentation, name: "Dave",
      relayURLs: [relayURL.absoluteString])
    XCTAssertTrue(a.addContact(ContactCard(card: dave), admission: .outgoingRequest))
    a.send("Hi Dave", to: try contact(a, dave.memberID))

    a.send("one from Alice", to: try contact(a, bobID))
    a.send("typo", to: try contact(a, bobID))
    b.send("two from Bob", to: try contact(b, aliceID))
    try await eventually("1:1 chat") {
      self.texts(b, from: a).contains("typo") && self.texts(a, from: b).contains("two from Bob")
    }
    let typo = try XCTUnwrap(a.messages(with: try contact(a, bobID)).last { $0.text == "typo" })
    XCTAssertTrue(a.edit(typo, to: "corrected", in: try contact(a, bobID)))
    let two = try XCTUnwrap(
      a.messages(with: try contact(a, bobID)).last { $0.text == "two from Bob" })
    a.toggleReaction("👍", for: two, in: try contact(a, bobID))
    let photo = try MediaPreparer.preparePhoto(at: try upgradePhoto())
    try b.send(
      "a photo", attachments: [photo], includingLocation: false, replySnippet: nil,
      to: try contact(b, aliceID))
    try await eventually("the photo's message arrives") {
      self.texts(a, from: b).contains("a photo")
    }

    try await a.createGroup(name: "Birds", memberIDs: [bobID, carolID], relayURL: relayURL)
    try await eventually("Birds forms") {
      [b, c].allSatisfy { $0.groups.first?.memberIdentities.contains($0.myID) == true }
        && a.pendingGroupRegistrationIDs.isEmpty
    }
    let birds = try XCTUnwrap(a.groups.first).groupID
    try await b.createGroup(name: "Owls", memberIDs: [aliceID], relayURL: relayURL)
    try await eventually("Owls forms") {
      a.groups.count == 2 && b.pendingGroupRegistrationIDs.isEmpty
    }
    let owls = try XCTUnwrap(a.groups.first { $0.groupID != birds }).groupID
    func group(_ s: SessionManager, _ id: Data) throws -> PigeonGroupState {
      try XCTUnwrap(s.groups.first { $0.groupID == id })
    }
    try a.sendGroupMessage(
      "Alice in Birds", in: try group(a, birds), replyToMessageID: nil, linkPreview: nil)
    try b.sendGroupMessage(
      "Bob in Birds", in: try group(b, birds), replyToMessageID: nil, linkPreview: nil)
    try c.sendGroupMessage(
      "Carol in Birds", in: try group(c, birds), replyToMessageID: nil, linkPreview: nil)
    try b.sendGroupMessage(
      "Bob in Owls", in: try group(b, owls), replyToMessageID: nil, linkPreview: nil)
    try await eventually("group chat") {
      Set(self.groupTexts(a, birds)).isSuperset(of: ["Bob in Birds", "Carol in Birds"])
        && self.groupTexts(a, owls).contains("Bob in Owls")
    }
    let entry = try XCTUnwrap(
      a.groupConversations[birds]?.messages.last {
        $0.content
          == .message(
            "Bob in Birds", replyToMessageID: nil)
      })
    try a.toggleGroupReaction("🎉", to: entry, in: birds)
    a.blockContact(try contact(a, try XCTUnwrap(m.myMemberID)))
    a.mute(.direct(carolID), for: .always)
    a.setPinned(true, .group(birds))
    a.setChatUsesBluetooth(true, for: try contact(a, carolID))
    try await eventually("Erin's request waits") {
      a.contacts.contains { $0.id == e.myMemberID && $0.requestState == .incoming }
    }
    try await Task.sleep(for: .seconds(2))

    // Alice's phone loses its connection, and she writes once more.
    a.pairwiseRelay.disconnect()
    a.send("queued before the update", to: try contact(a, bobID))
    a.pairwiseRelay.disconnect()
    a.relay?.setEnabled(false)
    a.groupRelay.disconnect()
    a.groupInviteRelay.disconnect()
    let queued = try XCTUnwrap(a.messages(with: try contact(a, bobID)).last { $0.mine })
    let safety = a.safetyNumber(with: try contact(a, bobID))
    alice = nil

    let support = try FileManager.default.url(
      for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
    var files: [String: Data] = [:]
    for case let name as String in try XCTUnwrap(
      FileManager.default.enumerator(atPath: support.path)) where name.hasPrefix(file)
    {
      let url = support.appendingPathComponent(name)
      var isDirectory: ObjCBool = false
      FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory)
      if !isDirectory.boolValue { files[name] = try Data(contentsOf: url) }
    }
    let meta = Meta(
      file: file, key: key.withUnsafeBytes { Data($0) }, seed: seed, bob: bobID, carol: carolID,
      mallory: try XCTUnwrap(m.myMemberID), dave: dave.memberID, erin: try XCTUnwrap(e.myMemberID),
      birds: birds, owls: owls, queuedID: queued.id.uuidString, myID: aliceID,
      safetyNumber: safety,
      bobLink: try XCTUnwrap(b.myCard?.shareURL?.absoluteString), files: files)
    try JSONEncoder().encode(meta).write(to: root.appendingPathComponent("alice.json"))
  }

  private func upgradePhoto() throws -> URL {
    let context = try XCTUnwrap(
      CGContext(
        data: nil, width: 320, height: 240, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.setFillColor(CGColor(red: 0.1, green: 0.6, blue: 0.4, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: 320, height: 240))
    let jpeg = try XCTUnwrap(BoundedImage.jpeg(try XCTUnwrap(context.makeImage()), quality: 0.8))
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID()).jpg")
    try jpeg.write(to: url)
    return url
  }
}
