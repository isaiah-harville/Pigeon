import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class SessionRelaunchDeliveryTests: XCTestCase {
  func testTerminatedPeerReceivesQueuedCoreMessageAfterRelaunch() async throws {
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
    let sender = try await launchSession(
      seed: senderSeed, key: senderKey, file: senderFile, bus: bus)
    var receiver: SessionManager? = try await launchSession(
      seed: receiverSeed, key: receiverKey, file: receiverFile, bus: bus)
    try await exchangeCards(sender, try XCTUnwrap(receiver), on: bus)
    await bus.settle()
    let receiverMemberID = try XCTUnwrap(receiver).memberID
    let receiverOnSender = try XCTUnwrap(sender.contacts.first { $0.id == receiverMemberID })

    sender.send("before termination", to: receiverOnSender)
    await bus.settle()
    XCTAssertEqual(
      try XCTUnwrap(receiver).messages(
        with: try XCTUnwrap(receiver?.contacts.first { $0.id == sender.memberID })
      ).last?.text,
      "before termination")

    bus.disconnect(try XCTUnwrap(receiver))
    receiver = nil
    sender.send("while terminated", to: receiverOnSender)
    await bus.settle()

    let relaunched = try await launchSession(
      seed: receiverSeed, key: receiverKey, file: receiverFile, bus: bus)
    let senderOnReceiver = try XCTUnwrap(
      relaunched.contacts.first { $0.id == sender.memberID })
    XCTAssertEqual(relaunched.messages(with: senderOnReceiver).last?.text, "while terminated")
  }

  private func exchangeCards(
    _ first: SessionManager, _ second: SessionManager, on bus: TestBus
  ) async throws {
    let firstCard = try XCTUnwrap(first.myCard)
    let secondCard = try XCTUnwrap(second.myCard)
    XCTAssertTrue(first.addContact(secondCard, admission: .verifiedInPerson))
    await bus.settle()
    XCTAssertTrue(second.addContact(firstCard, admission: .verifiedInPerson))
    await bus.settle()
  }
}
