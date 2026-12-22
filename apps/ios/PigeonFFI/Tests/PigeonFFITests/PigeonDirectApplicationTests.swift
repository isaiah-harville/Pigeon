import Foundation
import PigeonClientSDK
import XCTest

@testable import PigeonFFI

final class PigeonDirectApplicationTests: XCTestCase {
  func testTypedBodiesRoundTripThroughProtobuf() throws {
    let bodies: [PigeonDirectApplication.Body] = [
      .message(PigeonDirectMessage(text: "hello", senderTimestampMilliseconds: 1)),
      .message(
        PigeonDirectMessage(
          text: "see https://pigeon.example", senderTimestampMilliseconds: 2,
          linkPreview: PigeonLinkPreview(
            url: "https://pigeon.example", title: "Pigeon", siteName: "pigeon.example",
            description: "Private messages", imageAttachmentIndex: 0))),
      .acknowledgement(messageID: "message"),
      .reaction(messageID: "message", emoji: "🕊️"),
      .reaction(messageID: "message", emoji: nil),
      .ephemeralState(enabled: true),
      .transportState(.local),
      .screenshotNotice,
      .contactAcceptance,
      .relayRecommendation(urls: ["https://relay.example"]),
      .contactCardUpdate(card: Data([4, 2]), issuedAtMilliseconds: 9),
      .edit(messageID: "message", text: "fixed"),
      .edit(messageID: "message", text: ""),
      .deletion(messageID: "message"),
      .readReceipt(messageIDs: ["first", "second"]),
      .typing(isTyping: true),
      .typing(isTyping: false),
    ]

    for (index, body) in bodies.enumerated() {
      let application = PigeonDirectApplication(id: "application-\(index)", body: body)
      let command = PigeonCoreCommand(
        id: "command-\(index)",
        body: .sendDirectApplication(
          PigeonSendDirectApplication(
            recipientMemberID: Data(repeating: 7, count: 48), application: application)))

      let proto = try command.proto()

      XCTAssertEqual(
        proto.sendDirectApplication.recipientMemberID, Data(repeating: 7, count: 48))
      XCTAssertEqual(
        try PigeonDirectApplication(proto: proto.sendDirectApplication.application),
        application)
    }
  }

  func testReceivedApplicationMapsToTransportNeutralEvent() throws {
    var message = Pigeon_Wire_V1_DirectMessage()
    message.text = "hello directly"
    message.replySnippet = "parent"
    message.senderTimestampMs = 1_234
    var application = Pigeon_Wire_V1_DirectApplication()
    application.applicationID = "direct-message"
    application.message = message
    var received = Pigeon_Wire_V1_DirectApplicationReceived()
    received.senderIdentity = Data(repeating: 9, count: 32)
    received.senderMemberID = Data(repeating: 8, count: 48)
    received.application = application
    var event = Pigeon_Wire_V1_AppEvent()
    event.version = 1
    event.eventID = "direct"
    event.directApplicationReceived = received

    XCTAssertEqual(
      try PigeonCoreEvent(proto: event).body,
      .directApplicationReceived(
        PigeonDirectApplicationReceivedEvent(
          senderIdentity: Data(repeating: 9, count: 32),
          senderMemberID: Data(repeating: 8, count: 48),
          application: PigeonDirectApplication(
            id: "direct-message",
            body: .message(
              PigeonDirectMessage(
                text: "hello directly", senderTimestampMilliseconds: 1_234,
                replySnippet: "parent"))))))
  }

  func testSnapshotMapsPairwiseRequestAdmission() throws {
    var contact = Pigeon_Wire_V1_PairwiseContactState()
    contact.identity = Data(repeating: 4, count: 32)
    contact.memberID = Data(repeating: 5, count: 48)
    contact.relationship = .incomingRequest
    contact.introductionReceived = true
    contact.established = true
    contact.mailboxAddress = Data(repeating: 6, count: 32)
    var snapshot = Pigeon_Wire_V1_ClientSnapshot()
    snapshot.checkpointGeneration = 9
    snapshot.pairwiseContacts = [contact]

    let mapped = try PigeonCoreSnapshot(proto: snapshot)

    XCTAssertEqual(
      mapped.pairwiseContacts,
      [
        PigeonPairwiseContactState(
          identity: Data(repeating: 4, count: 32), memberID: Data(repeating: 5, count: 48),
          relationship: .incomingRequest, introductionReceived: true, introductionSent: false,
          established: true, mailboxAddress: Data(repeating: 6, count: 32))
      ])
  }
}
