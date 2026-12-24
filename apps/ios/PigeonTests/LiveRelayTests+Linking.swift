import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Two of Bob's devices as the app runs them, from the QR code to the removal.
extension LiveRelayTests {
  /// Devices of one person wait before they write to each other.
  private static let ownDevices: Duration = .seconds(300)

  private func launchLinking(_ name: String) async throws -> SessionManager {
    try await launch(name) { $0.linksDevices = true }
  }

  private func shown(_ session: SessionManager) -> [String] {
    session.contacts.first.map { session.messages(with: $0).filter { !$0.system }.map(\.text) }
      ?? []
  }

  func testAPhoneLinksAnIPadSendsItOldMessagesAndRemovesIt() async throws {
    let ada = try await launchLinking("Ada")
    let phone = try await launchLinking("Bob's phone")
    let iPad = try await launchLinking("Bob's iPad")
    try await waitUntil("every mailbox authenticated") {
      [ada, phone, iPad].allSatisfy { $0.relayLinkState == .online }
    }
    try await pair(requester: phone, accepter: ada)
    phone.send("before linking", to: try XCTUnwrap(phone.contacts.first))
    try await waitUntil("Ada reads Bob's phone") { self.shown(ada).contains("before linking") }

    try await link(iPad, to: phone)
    try await waitUntil("Ada knows both devices", timeout: Self.ownDevices) {
      ada.contacts.first?.id.isPersonID == true && ada.contacts.first?.devices.count == 2
    }
    XCTAssertEqual(ada.contacts.count, 1)
    XCTAssertTrue(shown(ada).contains("before linking"), "the chat moved with its messages")
    try await waitUntil("the iPad has Bob's contacts", timeout: Self.ownDevices) {
      iPad.contacts.map(\.displayName) == ["Ada"]
    }
    XCTAssertFalse(try XCTUnwrap(iPad.contacts.first).verifiedInPerson)

    try await chatOnBoth(ada: ada, phone: phone, iPad: iPad)
    try await sendOldMessages(from: phone, to: iPad)
    try await remove(iPad, from: phone, ada: ada)
  }

  private func link(_ new: SessionManager, to old: SessionManager) async throws {
    XCTAssertTrue(new.canBecomeLinkedDevice)
    let onNew = LinkFlow(side: .new, session: new)
    let onOld = LinkFlow(side: .existing, session: old)
    onNew.showOffer()
    guard case .showOffer(let text) = onNew.step else { return XCTFail("no QR code") }
    onOld.scan(text)
    var code = ""
    try await waitUntil("the phone shows a code", timeout: Self.ownDevices) {
      if case .showCode(let shown) = onOld.step { code = shown }
      return !code.isEmpty && onNew.step == .enterCode
    }
    onNew.enter(code: code)
    try await waitUntil("the phone asks", timeout: Self.ownDevices) {
      onOld.step == .confirm(name: "Bob's iPad")
    }
    await onOld.confirm {}
    try await waitUntil("both are linked", timeout: Self.ownDevices) {
      onNew.isLinked && onOld.isLinked
    }
    XCTAssertEqual(old.listedOwnDevices.map(\.name), ["Bob's phone", "Bob's iPad"])
    XCTAssertFalse(new.canBecomeLinkedDevice)
  }

  private func chatOnBoth(
    ada: SessionManager, phone: SessionManager, iPad: SessionManager
  ) async throws {
    ada.send("to both", to: try XCTUnwrap(ada.contacts.first))
    try await waitUntil("both of Bob's devices get it", timeout: Self.ownDevices) {
      [phone, iPad].allSatisfy { self.shown($0).contains("to both") }
    }
    iPad.send("from the iPad", to: try XCTUnwrap(iPad.contacts.first))
    try await waitUntil("Ada and the phone have it", timeout: Self.ownDevices) {
      [ada, phone].allSatisfy { self.shown($0).contains("from the iPad") }
    }
    let onPhone = phone.messages(with: try XCTUnwrap(phone.contacts.first))
    XCTAssertEqual(onPhone.last { $0.text == "from the iPad" }?.mine, true)
  }

  private func sendOldMessages(from old: SessionManager, to new: SessionManager) async throws {
    XCTAssertFalse(shown(new).contains("before linking"))
    XCTAssertTrue(new.canAskForOldMessages)
    XCTAssertFalse(old.canAskForOldMessages)
    XCTAssertTrue(new.askForOldMessages())
    try await waitUntil("both show a code", timeout: Self.ownDevices) {
      old.oldMessages.unanswered.first?.code != nil && new.oldMessages.codes.first?.code != nil
    }
    let approval = try XCTUnwrap(old.oldMessages.unanswered.first)
    let code = try XCTUnwrap(approval.code)
    XCTAssertEqual(new.oldMessages.codes.first?.code, code)
    XCTAssertTrue(old.approveOldMessages(for: approval.device, code: code))
    try await waitUntil("the old messages are in the chat", timeout: Self.ownDevices) {
      self.shown(new).contains("before linking")
        && new.oldMessages.transfers.first?.isFinished == true
    }
  }

  private func remove(
    _ iPad: SessionManager, from phone: SessionManager, ada: SessionManager
  ) async throws {
    let device = try XCTUnwrap(phone.otherOwnDevices.first)
    XCTAssertEqual(try phone.removeOwnDevice(device, keeping: []), DeviceRemoval())
    XCTAssertEqual(phone.otherOwnDevices, [])
    try await waitUntil("the iPad says it was removed", timeout: Self.ownDevices) {
      iPad.isRemovedDevice
    }
    try await waitUntil("Ada stops writing to it", timeout: Self.ownDevices) {
      let person = ada.contacts.first.flatMap {
        try? ada.engine?.person(personId: $0.id.hexEncoded)
      }
      return person?.devices.count == 1
    }
    ada.send("after the removal", to: try XCTUnwrap(ada.contacts.first))
    try await waitUntil("the phone gets it", timeout: Self.ownDevices) {
      self.shown(phone).contains("after the removal")
    }
    XCTAssertFalse(shown(iPad).contains("after the removal"))
  }
}
