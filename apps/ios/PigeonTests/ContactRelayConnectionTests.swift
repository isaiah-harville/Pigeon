import CryptoKit
import Foundation
import Network
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// Connecting to a contact's relay shows it this device's IP address. These
/// run the real engine, whose only relays are ports on this machine.
extension SessionEngineTests {
  private func realSession(_ seed: Data, _ store: EncryptedStore) async throws -> SessionManager {
    let manager = SessionManager(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: seed)), background: nil
    ) { session, store in
      let provider = session.makeCoreIdentityProvider(session.identity)
      session.coreIdentityProvider = provider
      return try await EngineLauncher(
        session: session, store: store, identity: provider
      ).open()
    }
    manager.useSeededScopedKeys(seed)
    try await manager.attachStore(store)
    return manager
  }

  func testTheEngineTakesTheLongestMessageTheComposerAllowsAndNoMore() async throws {
    ConnectivitySettings.setEnabled(false)
    let manager = try await realSession(randomSeed(), try makeLocked().store)
    defer { manager.releaseEngine() }
    let card = try PigeonContactCard(
      rootPublicKey: MLDSA65.PrivateKey().publicKey.rawRepresentation, name: "Bob",
      relayURLs: [RelaySettings.recommendedURL.absoluteString])
    XCTAssertTrue(manager.addContact(ContactCard(card: card), admission: .verifiedInPerson))
    let engine = try XCTUnwrap(manager.engine)
    let member = try XCTUnwrap(manager.contacts.first).id.hexEncoded
    let longest = String(repeating: "a", count: MessageText.maximumBytes)
    XCTAssertNoThrow(try engine.sendText(memberId: member, text: longest, id: nil))
    XCTAssertThrowsError(try engine.sendText(memberId: member, text: longest + "a", id: nil)) {
      XCTAssertEqual(($0 as? MessagingError)?.isPermanent, true)
    }
  }

  func testAContactsRelayIsReachedToSendAndNeverWhileConnectivityIsOff() async throws {
    let (own, theirs) = (try await CountingRelay.start(), try await CountingRelay.start())
    RelaySettings.setEntries([
      RelayEntry(url: own.url, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    ConnectivitySettings.setEnabled(false)
    let store = try makeLocked().store
    let manager = try await realSession(randomSeed(), store)
    defer {
      manager.releaseEngine()
      own.stop()
      theirs.stop()
    }
    let card = try PigeonContactCard(
      rootPublicKey: MLDSA65.PrivateKey().publicKey.rawRepresentation, name: "Bob",
      relayURLs: [theirs.url.absoluteString])
    XCTAssertTrue(
      manager.addContact(ContactCard(card: card), admission: .outgoingRequest))
    let contact = try XCTUnwrap(manager.contacts.first)
    manager.openConversation(.direct(contact.id))
    manager.setPreferredRelay(theirs.url, for: contact)
    manager.setAppActive(true)
    await manager.refreshChats()
    manager.send("hello", to: contact)
    try await Task.sleep(for: .seconds(1))
    XCTAssertEqual(own.connectionCount, 0)
    XCTAssertEqual(theirs.connectionCount, 0)

    manager.setConnectivityEnabled(true)
    try await own.waitForConnection()
    try await theirs.waitForConnection()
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
