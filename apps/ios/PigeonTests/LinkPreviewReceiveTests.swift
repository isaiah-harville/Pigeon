import Foundation
import PigeonFFI
import SwiftUI
import XCTest

@testable import Pigeon

/// Records every request started while it is installed, in shared and in
/// ephemeral sessions, and fails each one without sending it.
private final class RecordingURLProtocol: URLProtocol, @unchecked Sendable {
  nonisolated(unsafe) static var requested: [URL] = []
  private static let lock = NSLock()

  override class func canInit(with request: URLRequest) -> Bool {
    lock.withLock { requested.append(request.url ?? URL(fileURLWithPath: "/")) }
    return true
  }

  override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
  override func startLoading() {
    client?.urlProtocol(self, didFailWithError: URLError(.notConnectedToInternet))
  }
  override func stopLoading() {}

  static func install() {
    reset()
    registerClass(RecordingURLProtocol.self)
    swapEphemeralConfiguration()
  }

  static func uninstall() {
    swapEphemeralConfiguration()
    unregisterClass(RecordingURLProtocol.self)
  }

  private static func swapEphemeralConfiguration() {
    let original = class_getClassMethod(
      URLSessionConfiguration.self, #selector(getter: URLSessionConfiguration.ephemeral))
    let recorded = class_getClassMethod(
      URLSessionConfiguration.self, #selector(getter: URLSessionConfiguration.recordedEphemeral))
    if let original, let recorded { method_exchangeImplementations(original, recorded) }
  }

  static func reset() { lock.withLock { requested = [] } }
  static var hosts: [String] { lock.withLock { requested.compactMap { $0.host() } } }
}

extension URLSessionConfiguration {
  /// Stands in for `ephemeral` while the two are swapped, so inside it this
  /// name is the original.
  @objc fileprivate class var recordedEphemeral: URLSessionConfiguration {
    let configuration = recordedEphemeral
    configuration.protocolClasses = [RecordingURLProtocol.self]
    return configuration
  }
}

extension SessionCoreIntegrationTests {
  func testTheRecorderSeesAPreviewFetch() async {
    RecordingURLProtocol.install()
    defer { RecordingURLProtocol.uninstall() }

    let preview = await LinkPreviewFetcher().preview(for: "https://sender.example/a")

    XCTAssertNil(preview)
    XCTAssertTrue(RecordingURLProtocol.hosts.contains("sender.example"))
  }

  /// ADR 0013: the receiver never fetches a link. Receiving a text with a
  /// link and its preview, recording it, and drawing it starts no request.
  func testReceivingALinkWithItsPreviewMakesNoNetworkRequest() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 63)
    let contact = try fixture.manager.establishChat(with: peer)
    let text = "the tracker is at https://watch.example/p?id=7, and mail me at a@watch.example"
    let preview = MessageLinkPreview(
      url: "https://watch.example/p?id=7", title: "A page", siteName: "Watch",
      description: "Opened by the sender only", imageAttachmentIndex: nil)

    RecordingURLProtocol.install()
    defer { RecordingURLProtocol.uninstall() }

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
                  text: text, senderTimestampMilliseconds: 1, linkPreview: preview.forCore))))))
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
      RecordingURLProtocol.hosts.contains("watch.example"),
      "receiving must never load the link: \(RecordingURLProtocol.requested)")
  }
}
