import Foundation
import SwiftProtobuf
import XCTest

@testable import PigeonFFI

final class PigeonCoreEventTests: XCTestCase {
  func testEveryGroupEventMapsAndKeepsUnknownKinds() throws {
    let events = try eventFixtures().compactMap(PigeonCoreEvent.init(proto:))
    XCTAssertEqual(
      events.map(\.id),
      ["created", "message", "reaction", "policy", "delivery", "warning", "not-added"])
    try assertEventBodies(events)
  }

  func testADirectEventIsLeftToTheEngineAndAnEmptyOneIsRefused() throws {
    let direct = event(id: "direct", body: .directApplicationReceived(.init()))
    XCTAssertNil(try PigeonCoreEvent(proto: direct))
    XCTAssertThrowsError(try PigeonCoreEvent(proto: Pigeon_Wire_V1_AppEvent()))
  }

  func testAnAttachmentPointerKeepsEveryFieldTheAppShows() throws {
    let pointer = try PigeonAttachmentPointer(encoded: attachment.serializedData())
    XCTAssertEqual(pointer.encoded, try attachment.serializedData())
    XCTAssertEqual(pointer.relayURL, "wss://relay.example")
    XCTAssertEqual(pointer.chunkLocators, [Data([1]), Data([2])])
    XCTAssertEqual(pointer.size, 5)
    XCTAssertEqual(pointer.mediaType, "image/jpeg")
    XCTAssertEqual(pointer.fileName, "photo.jpg")
    XCTAssertEqual([pointer.width, pointer.height, pointer.durationMilliseconds], [4, 3, 6])
    XCTAssertEqual(pointer.thumbnail, Data([0xFF, 0xD8]))
  }

  private var attachment: Pigeon_Wire_V1_AttachmentPointer {
    var pointer = Pigeon_Wire_V1_AttachmentPointer()
    pointer.relayURL = "wss://relay.example"
    pointer.chunkLocators = [Data([1]), Data([2])]
    pointer.size = 5
    pointer.mediaType = "image/jpeg"
    pointer.fileName = "photo.jpg"
    pointer.width = 4
    pointer.height = 3
    pointer.durationMs = 6
    pointer.thumbnail = Data([0xFF, 0xD8])
    return pointer
  }

  private func eventFixtures() -> [Pigeon_Wire_V1_AppEvent] {
    var created = Pigeon_Wire_V1_GroupCreated()
    created.groupID = Data([1])
    created.ownerIdentity = Data([2])
    created.name = "Birds"
    created.relayURL = "https://relay.example"
    created.epoch = 3
    created.policyRevision = 4

    var message = Pigeon_Wire_V1_GroupMessageReceived()
    message.groupID = Data([1])
    message.messageID = "message"
    message.senderIdentity = Data([3])
    message.body = Data("hello".utf8)
    message.replyToMessageID = "parent"
    message.epoch = 5
    message.linkPreview.url = "https://pigeon.example"
    message.linkPreview.title = "Pigeon"
    message.attachments = [attachment]

    var reaction = Pigeon_Wire_V1_GroupReactionReceived()
    reaction.groupID = Data([1])
    reaction.messageID = "reaction"
    reaction.senderIdentity = Data([4])
    reaction.targetMessageID = "message"
    reaction.reaction = "bird"
    reaction.epoch = 6

    return [
      event(id: "created", body: .groupCreated(created)),
      event(id: "message", body: .groupMessageReceived(message)),
      event(id: "reaction", body: .groupReactionReceived(reaction)),
      event(id: "policy", body: .groupPolicyChanged(policyFixture())),
      event(id: "delivery", body: .groupDeliveryChanged(deliveryFixture())),
      event(id: "warning", body: .groupSecurityWarning(warningFixture())),
      event(id: "not-added", body: .groupInviteeNotAdded(notAddedFixture())),
    ]
  }

  private func notAddedFixture() -> Pigeon_Wire_V1_GroupInviteeNotAdded {
    var notAdded = Pigeon_Wire_V1_GroupInviteeNotAdded()
    notAdded.groupID = Data([1])
    notAdded.inviteeIdentity = Data([8])
    notAdded.reason = "invalid key"
    notAdded.epoch = 12
    return notAdded
  }

  private func policyFixture() -> Pigeon_Wire_V1_GroupPolicyChanged {
    var policy = Pigeon_Wire_V1_GroupPolicyChanged()
    policy.kind = .UNRECOGNIZED(71)
    policy.groupID = Data([1])
    policy.actorIdentity = Data([5])
    policy.subjectIdentity = Data([6])
    policy.epoch = 7
    policy.policyRevision = 8
    policy.name = "Flock"
    policy.relayURL = "https://relay-two.example"
    return policy
  }

  private func deliveryFixture() -> Pigeon_Wire_V1_GroupDeliveryChanged {
    var delivery = Pigeon_Wire_V1_GroupDeliveryChanged()
    delivery.groupID = Data([1])
    delivery.messageID = "message"
    delivery.state = .UNRECOGNIZED(72)
    delivery.epoch = 9
    delivery.deliveredCount = 2
    delivery.intendedCount = 3
    return delivery
  }

  private func warningFixture() -> Pigeon_Wire_V1_GroupSecurityWarning {
    var warning = Pigeon_Wire_V1_GroupSecurityWarning()
    warning.groupID = Data([1])
    warning.code = 10
    warning.evidenceID = Data([7])
    warning.epoch = 11
    return warning
  }

  private func assertEventBodies(_ events: [PigeonCoreEvent]) throws {
    XCTAssertEqual(
      events[0].body,
      .groupCreated(
        PigeonGroupCreatedEvent(
          groupID: Data([1]), ownerIdentity: Data([2]), name: "Birds",
          relayURL: "https://relay.example", epoch: 3, policyRevision: 4)))
    XCTAssertEqual(
      events[1].body,
      .groupMessageReceived(
        PigeonGroupMessageReceivedEvent(
          groupID: Data([1]), messageID: "message", senderIdentity: Data([3]),
          body: Data("hello".utf8), replyToMessageID: "parent", epoch: 5,
          linkPreview: PigeonLinkPreview(
            url: "https://pigeon.example", title: "Pigeon", siteName: "", description: "",
            imageAttachmentIndex: nil),
          attachments: [try PigeonAttachmentPointer(encoded: attachment.serializedData())])))
    XCTAssertEqual(
      events[2].body,
      .groupReactionReceived(
        PigeonGroupReactionReceivedEvent(
          groupID: Data([1]), messageID: "reaction", senderIdentity: Data([4]),
          targetMessageID: "message", reaction: "bird", epoch: 6)))
    XCTAssertEqual(
      events[3].body,
      .groupPolicyChanged(
        PigeonGroupPolicyChangedEvent(
          kind: .unknown(71), groupID: Data([1]), actorIdentity: Data([5]),
          subjectIdentity: Data([6]), epoch: 7, policyRevision: 8, name: "Flock",
          relayURL: "https://relay-two.example")))
    XCTAssertEqual(
      events[4].body,
      .groupDeliveryChanged(
        PigeonGroupDeliveryChangedEvent(
          groupID: Data([1]), messageID: "message", state: .unknown(72), epoch: 9,
          deliveredCount: 2, intendedCount: 3)))
    XCTAssertEqual(
      events[5].body,
      .groupSecurityWarning(
        PigeonGroupSecurityWarningEvent(
          groupID: Data([1]), code: 10, evidenceID: Data([7]), epoch: 11)))
    XCTAssertEqual(
      events[6].body,
      .groupInviteeNotAdded(
        PigeonGroupInviteeNotAddedEvent(
          groupID: Data([1]), inviteeIdentity: Data([8]), reason: "invalid key", epoch: 12)))
  }

  private func event(
    id: String,
    body: Pigeon_Wire_V1_AppEvent.OneOf_Body
  ) -> Pigeon_Wire_V1_AppEvent {
    var event = Pigeon_Wire_V1_AppEvent()
    event.version = 1
    event.eventID = id
    event.body = body
    return event
  }
}
