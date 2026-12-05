import Foundation
import PigeonFFI
import SwiftUI
import XCTest

@testable import Pigeon

/// Records every request the URL loading system starts while it is
/// registered, without sending any.
private final class RecordingURLProtocol: URLProtocol, @unchecked Sendable {
  nonisolated(unsafe) static var requested: [URL] = []
  private static let lock = NSLock()

  override class func canInit(with request: URLRequest) -> Bool {
    lock.withLock { requested.append(request.url ?? URL(fileURLWithPath: "/")) }
    return false
  }

  static func reset() { lock.withLock { requested = [] } }
  static var hosts: [String] { lock.withLock { requested.compactMap { $0.host() } } }
}

extension SessionCoreIntegrationTests {
  /// ADR 0013: the receiver never fetches a link. Receiving a text with a
  /// link and its preview, recording it, and drawing it starts no request.
  func testReceivingALinkWithItsPreviewMakesNoNetworkRequest() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 63)
    let contact = try fixture.manager.establishChat(with: peer)
    let text = "the tracker is at https://watch.example/p?id=7, and mail me at a@watch.example"
    let preview = PigeonLinkPreview(
      url: "https://watch.example/p?id=7", title: "A page", siteName: "Watch",
      description: "Opened by the sender only", imageAttachmentIndex: nil)

    URLProtocol.registerClass(RecordingURLProtocol.self)
    RecordingURLProtocol.reset()
    defer { URLProtocol.unregisterClass(RecordingURLProtocol.self) }

    try fixture.manager.absorbCoreEvents([
      PigeonCoreEvent(
        id: "link-event",
        body: .directApplicationReceived(
          PigeonDirectApplicationReceivedEvent(
            senderIdentity: peer.identity.rootPublicKey,
            senderMemberID: contact.id,
            application: PigeonDirectApplication(
              id: "33333333-3333-3333-3333-333333333333",
              body: .message(
                PigeonDirectMessage(
                  text: text, senderTimestampMilliseconds: 1, linkPreview: preview))))))
    ])
    let received = try XCTUnwrap(fixture.manager.conversationStore.messages(for: contact.id).last)
    XCTAssertEqual(received.linkPreview, preview)

    let renderer = ImageRenderer(
      content: LinkedMessageBody(
        text: received.text, mine: false, linkPreview: received.linkPreview
      )
      .frame(width: 320))
    XCTAssertNotNil(renderer.uiImage)
    RunLoop.main.run(until: Date().addingTimeInterval(0.5))

    XCTAssertFalse(
      LinkPreviewFetcher.startedHosts.all.contains("watch.example"),
      "receiving must never fetch a preview")
    XCTAssertFalse(
      RecordingURLProtocol.hosts.contains("watch.example"),
      "receiving must never load the link: \(RecordingURLProtocol.requested)")
  }
}
