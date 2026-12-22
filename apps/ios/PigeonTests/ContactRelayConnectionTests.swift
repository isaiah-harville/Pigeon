import Foundation
import Network
import PigeonFFI
import XCTest

@testable import Pigeon

/// Connecting to a contact's relay shows it this device's IP address, so the
/// app connects there only to send.
extension SessionCoreIntegrationTests {
  private static let settingKeys = [
    "pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped",
    "pigeon.connectivity.enabled",
  ]
  private static let ownRelay = URL(string: "wss://own.relay.invalid/ws")!

  /// Runs `body` with an established chat whose contact reads `relay`, a port
  /// that counts connections, and with nothing left to send.
  private func withIdleChat(
    _ body: (SessionManager, EncryptedStore, Contact, CountingRelay) async throws -> Void
  ) async throws {
    let saved = Self.settingKeys.map { UserDefaults.standard.object(forKey: $0) }
    UserDefaults.standard.removeObject(forKey: "pigeon.relay.dropped")
    ConnectivitySettings.setEnabled(true)
    RelaySettings.setEntries([
      RelayEntry(url: Self.ownRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let relay = try await CountingRelay.start()
    let fixture = try makeFixture()
    let manager = SessionManager(identity: fixture.manager.identity)
    defer {
      manager.relay?.setEnabled(false)
      manager.disconnectRelays()
      relay.stop()
      wipeStoreFamily(fixture.store)
      for (key, value) in zip(Self.settingKeys, saved) {
        UserDefaults.standard.set(value, forKey: key)
      }
    }
    manager.useSeededScopedKeys(Data(repeating: 23, count: 32))
    try manager.attachStore(fixture.store)
    let contact = try manager.establishChat(
      with: try makeCorePeer(seedByte: 92, relayURLs: [relay.url.absoluteString]))
    try takePending(manager)
    try await body(manager, fixture.store, contact, relay)
  }

  /// Tells the core a relay stored everything it has waiting.
  private func takePending(_ manager: SessionManager) throws {
    for item in try XCTUnwrap(manager.coreClient).stateSnapshot().pendingOutbound {
      XCTAssertTrue(manager.acknowledgeCoreOutbound(item.id))
    }
  }

  func testAnOpenOrListedChatOpensNoConnectionToTheContactsRelay() async throws {
    try await withIdleChat { manager, store, contact, relay in
      manager.setAppActive(true)
      XCTAssertEqual(manager.chatContacts.map(\.id), [contact.id], "the chat is listed")
      manager.openConversation(.direct(contact.id))
      manager.setPreferredRelay(relay.url, for: contact)
      await manager.refreshChats()

      let relaunched = SessionManager(identity: manager.identity)
      defer {
        relaunched.relay?.setEnabled(false)
        relaunched.disconnectRelays()
      }
      relaunched.useSeededScopedKeys(Data(repeating: 23, count: 32))
      try relaunched.attachStore(store)
      try await Task.sleep(for: .seconds(1))

      XCTAssertEqual(relay.connectionCount, 0)
      for session in [manager, relaunched] {
        XCTAssertEqual(session.relay.map { Set($0.connections.keys) }, [Self.ownRelay])
        XCTAssertEqual(try session.livePairwiseRelay.openRelays, [])
      }
    }
  }

  func testSendingConnectsToTheContactsRelayUntilItHasTheMessage() async throws {
    try await withIdleChat { manager, _, contact, relay in
      XCTAssertEqual(relay.connectionCount, 0)

      manager.send("hello", to: contact)

      try await relay.waitForConnection()
      XCTAssertEqual(try manager.livePairwiseRelay.openRelays, [relay.url])
      try takePending(manager)
      XCTAssertEqual(try manager.livePairwiseRelay.openRelays, [])
    }
  }
}

/// A local port that counts the connections made to it and closes each one.
@MainActor
private final class CountingRelay {
  let url: URL
  private(set) var connectionCount = 0
  private let listener: NWListener

  private init(listener: NWListener, port: NWEndpoint.Port) throws {
    self.listener = listener
    url = try XCTUnwrap(URL(string: "wss://127.0.0.1:\(port.rawValue)/ws"))
  }

  static func start() async throws -> CountingRelay {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
    let listener = try NWListener(using: parameters)
    let (accepted, continuation) = AsyncStream<Void>.makeStream()
    listener.newConnectionHandler = { connection in
      connection.cancel()
      continuation.yield()
    }
    listener.start(queue: .global())
    let deadline = ContinuousClock.now + .seconds(5)
    while (listener.port ?? .any) == .any, .now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    let port = try XCTUnwrap(listener.port)
    let relay = try CountingRelay(listener: listener, port: port)
    Task { [weak relay] in
      for await _ in accepted { relay?.connectionCount += 1 }
    }
    return relay
  }

  func waitForConnection() async throws {
    let deadline = ContinuousClock.now + .seconds(10)
    while connectionCount == 0, .now < deadline { try await Task.sleep(for: .milliseconds(20)) }
    XCTAssertGreaterThan(connectionCount, 0, "nothing connected")
  }

  func stop() { listener.cancel() }
}
