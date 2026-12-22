import XCTest

@testable import Pigeon

final class ChatInteractionTests: XCTestCase {
  func testPendingMessageRequestCannotConfigureChat() {
    XCTAssertTrue(ChatInteraction.canConfigureChat(requestState: .none))
    XCTAssertFalse(ChatInteraction.canConfigureChat(requestState: .incoming))
    XCTAssertFalse(ChatInteraction.canConfigureChat(requestState: .outgoing))
  }
}
