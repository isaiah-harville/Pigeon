import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class SessionRelaunchDeliveryTests: XCTestCase {
  func testTerminatedPeerReceivesQueuedCoreMessageAfterRelaunch() throws {
    let bus = TestBus()
    let senderSeed = randomSeed()
    let receiverSeed = randomSeed()
    let senderKey = SymmetricKey(size: .bits256)
    let receiverKey = SymmetricKey(size: .bits256)
    let senderFile = "core-relaunch-sender-\(UUID().uuidString).store"
    let receiverFile = "core-relaunch-receiver-\(UUID().uuidString).store"
    defer {
      wipeStoreFamily(senderKey, senderFile)
      wipeStoreFamily(receiverKey, receiverFile)
    }
    let sender = try launchSession(
      seed: senderSeed, key: senderKey, file: senderFile, bus: bus)
    var receiver: SessionManager? = try launchSession(
      seed: receiverSeed, key: receiverKey, file: receiverFile, bus: bus)
    try exchangeCards(sender, try XCTUnwrap(receiver))
    let receiverID = try XCTUnwrap(receiver).myID
    let receiverMemberID = try XCTUnwrap(receiver).memberID
    let receiverOnSender = try XCTUnwrap(sender.contacts.first { $0.id == receiverMemberID })

    sender.send("before termination", to: receiverOnSender)
    XCTAssertEqual(
      try XCTUnwrap(receiver).messages(
        with: try XCTUnwrap(receiver?.contacts.first { $0.id == sender.memberID })
      ).last?.text,
      "before termination")

    bus.disconnect(receiverID)
    receiver = nil
    sender.send("while terminated", to: receiverOnSender)

    let relaunched = try launchSession(
      seed: receiverSeed, key: receiverKey, file: receiverFile, bus: bus)
    let senderOnReceiver = try XCTUnwrap(
      relaunched.contacts.first { $0.id == sender.memberID })
    XCTAssertEqual(relaunched.messages(with: senderOnReceiver).last?.text, "while terminated")
    XCTAssertTrue(bus.dispositions.allSatisfy { $0 == .consumed })
  }

  private func exchangeCards(_ first: SessionManager, _ second: SessionManager) throws {
    let firstCard = try XCTUnwrap(first.myCard)
    let secondCard = try XCTUnwrap(second.myCard)
    XCTAssertTrue(first.addContact(secondCard, admission: .verifiedInPerson))
    XCTAssertTrue(second.addContact(firstCard, admission: .verifiedInPerson))
  }
}
