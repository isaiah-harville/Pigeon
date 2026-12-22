import Foundation
import XCTest

@testable import Pigeon

/// The relay sends a message larger than 64 KiB in several WebSocket frames.
extension LiveRelayTests {
  /// Bob comes back to a backlog too large for one frame, but within one
  /// group page, and reads all of it in order.
  func testALargeGroupPageArrivesWholeAfterTimeAway() async throws {
    let a = try await launch("Alice")
    let b = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && b.relayLinkState == .online
    }
    try await pair(requester: b, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins the group") {
      b.groups.first?.members.contains(b.myID) == true
    }
    let group = try XCTUnwrap(a.groups.first)

    await setOnline(false, b)
    let sent = (0..<60).map { "\($0) " + String(repeating: "é", count: 4_000) }
    for text in sent {
      try a.sendGroupMessage(text, in: group, replyToMessageID: nil, linkPreview: nil)
    }
    try await waitUntil("the relay stores every message") {
      a.groupConversations[group.groupID]?.messages.filter { $0.delivery?.state == .sent }.count
        == sent.count
    }
    XCTAssertTrue(groupTexts(b, group.groupID).isEmpty)

    await setOnline(true, b)
    try await waitUntil("Bob reads the whole backlog") {
      self.groupTexts(b, group.groupID).count == sent.count
    }
    XCTAssertEqual(groupTexts(b, group.groupID), sent)
  }
}
