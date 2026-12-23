import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class EngineEventTests: XCTestCase {
  private let bob = ContactRef(memberId: String(repeating: "0b", count: 48), name: "Bob")
  private let group = String(repeating: "aa", count: 32)
  private let member = String(repeating: "0C", count: 48)

  private func direct(_ body: EventBody) -> DirectChatEvent? {
    guard case .direct(let event, let from) = EngineEvent(Event(id: "e", body: body)),
      from == bob
    else { return nil }
    return event
  }

  private func grouped(_ body: EventBody) -> GroupChatEvent? {
    guard case .group(let event) = EngineEvent(Event(id: "e", body: body)),
      event.id == "e", event.groupID == Data(repeating: 0xaa, count: 32)
    else { return nil }
    return event.event
  }

  func testADirectMessageKeepsItsIdTimeAndQuote() {
    let event = direct(
      .message(
        from: bob, messageId: "M1", text: "hi", request: false, sentAtMs: 1_500,
        replyQuote: "earlier", linkPreview: nil, attachments: []))
    XCTAssertEqual(
      event,
      .message(
        IncomingDirectMessage(
          id: "M1", text: "hi", sentAt: Date(timeIntervalSince1970: 1.5),
          replySnippet: "earlier", linkPreview: nil, attachments: [])))
  }

  func testEditsAndDeletionsNameTheMessageAndNotTheChange() {
    XCTAssertEqual(
      direct(.messageEdited(from: bob, editId: "E", messageId: "M", text: "new")),
      .edited(messageID: "M", text: "new"))
    XCTAssertEqual(
      direct(.messageDeleted(from: bob, deletionId: "D", messageId: "M")),
      .deleted(messageID: "M"))
  }

  func testGroupPeopleAreNamedByMemberId() {
    XCTAssertEqual(
      grouped(
        .groupChanged(
          groupId: group, by: member, personId: nil, change: .memberLeft(member: member))),
      .changed(
        .memberLeft(
          actor: Data(repeating: 0x0c, count: 48), subject: Data(repeating: 0x0c, count: 48))))
  }

  func testAGroupMessageIsDeliveredOnlyOnceEveryoneHasIt() {
    let some = grouped(
      .groupDelivered(groupId: group, messageId: "M", delivered: 1, intended: 2))
    let all = grouped(.groupDelivered(groupId: group, messageId: "M", delivered: 2, intended: 2))
    XCTAssertEqual(
      some,
      .delivery(
        messageID: "M",
        GroupDeliverySummary(state: .deliveredTo, deliveredCount: 1, intendedCount: 2)))
    XCTAssertEqual(
      all,
      .delivery(
        messageID: "M",
        GroupDeliverySummary(state: .delivered, deliveredCount: 2, intendedCount: 2)))
  }

  func testAnEventForAGroupIdThatIsNotHexIsIgnored() {
    guard
      case .ignored = EngineEvent(
        Event(
          id: "e",
          body: .groupTyping(
            groupId: "zz", from: MemberRef(memberId: member, personId: nil, isMe: false),
            typing: true)))
    else { return XCTFail("recorded") }
  }

  func testHexIsReadBackAndNothingElseIs() {
    XCTAssertEqual(Data(hexEncoded: "00ffA1"), Data([0, 255, 161]))
    XCTAssertNil(Data(hexEncoded: "0"))
    XCTAssertNil(Data(hexEncoded: "+1"))
  }
}
