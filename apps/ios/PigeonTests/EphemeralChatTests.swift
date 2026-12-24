import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class EphemeralChatTests: XCTestCase {
  func testNothingSaidInAnEphemeralChatIsSaved() {
    let contactID = Data(repeating: 4, count: 48)
    let store = ConversationStore()
    var notice = ChatMessage(mine: true, text: "You reported a screenshot", pending: true)
    notice.system = true
    notice.event = .screenshot

    for message in [ChatMessage(mine: true, text: "secret", pending: true), notice] {
      store.record(message, for: contactID, ephemeral: true)
    }

    XCTAssertEqual(store.messages(for: contactID).count, 2)
    XCTAssertNil(store.persistedConversations[contactID])
  }
}
