import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class NoopTransport: Transport {
  var status: TransportStatus = .idle
  var connectedPeerCount = 0
  var onMessage: ((Data, String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  func broadcast(_: Data, to _: Data?) {}
}

@MainActor
final class RecordingTransport: Transport {
  let kind: TransportKind?
  var status: TransportStatus = .idle
  var connectedPeerCount = 0
  var onMessage: ((Data, String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?
  private(set) var sent: [Data] = []
  private(set) var refreshCount = 0
  private(set) var enabledValues: [Bool] = []

  init(kind: TransportKind? = nil) { self.kind = kind }
  func broadcast(_ message: Data, to _: Data?) { sent.append(message) }
  func refreshConnections() { refreshCount += 1 }
  func setEnabled(_ enabled: Bool) { enabledValues.append(enabled) }

  func deliver(_ bytes: Data) -> TransportMessageDisposition {
    onMessage?(bytes, "peer") ?? .retryAfterRestart
  }
}

@MainActor
final class TestBus {
  private var online: [Data: BusTransport] = [:]
  private var queue: [Data: [Data]] = [:]
  private(set) var dispositions: [TransportMessageDisposition] = []

  func connect(_ identity: Data, _ transport: BusTransport) {
    online[identity] = transport
    let pending = queue.removeValue(forKey: identity) ?? []
    for bytes in pending { dispositions.append(transport.deliver(bytes)) }
    transport.onConnectivity?()
  }

  /// Takes the transport offline under every address it was connected with.
  func disconnect(_ identity: Data) {
    guard let transport = online[identity] else { return }
    online = online.filter { $0.value !== transport }
  }

  func send(from sender: Data, _ bytes: Data, to recipient: Data?) {
    if let recipient {
      if let transport = online[recipient] {
        dispositions.append(transport.deliver(bytes))
      } else if recipient != sender {
        queue[recipient, default: []].append(bytes)
      }
    } else {
      for (identity, transport) in online where identity != sender {
        dispositions.append(transport.deliver(bytes))
      }
    }
  }
}

@MainActor
final class BusTransport: Transport {
  let identity: Data
  let bus: TestBus
  var onMessage: ((Data, String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?
  var status: TransportStatus { .idle }
  var connectedPeerCount: Int { 1 }

  init(identity: Data, bus: TestBus) {
    self.identity = identity
    self.bus = bus
  }

  func broadcast(_ message: Data, to recipient: Data?) {
    bus.send(from: identity, message, to: recipient)
  }

  func deliver(_ bytes: Data) -> TransportMessageDisposition {
    onMessage?(bytes, "test") ?? .retryAfterRestart
  }
}

final class InMemoryKeyStore: KeyStore {
  private var data: Data?
  init(seed: Data?) { self.data = seed }
  func get() throws -> Data? { data }
  func set(_ data: Data, accessibility: KeychainAccessibility) throws { self.data = data }
  func setAccessibility(_ accessibility: KeychainAccessibility) throws {}
  func delete() throws { data = nil }
}

func randomSeed() -> Data { SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) } }

func launchSession(seed: Data, key: SymmetricKey, file: String, bus: TestBus) throws
  -> SessionManager
{
  let identity = try IdentityManager(
    store: InMemoryKeyStore(seed: seed), postQuantumStore: InMemoryKeyStore(seed: seed))
  let transport = BusTransport(identity: identity.publicKey.rawRepresentation, bus: bus)
  let manager = SessionManager(identity: identity, mesh: MeshService(transport: transport))
  manager.useSeededScopedKeys(seed)
  try manager.attachStore(EncryptedStore(key: key, fileName: file))
  bus.connect(manager.myID, transport)
  bus.connect(try XCTUnwrap(manager.myMailboxAddress), transport)
  return manager
}

func contactCard(_ manager: SessionManager) throws -> ContactCard {
  try XCTUnwrap(manager.myCard)
}

/// Scoped keys derived from the session seed instead of the shared simulator
/// Keychain, so two sessions in one test hold distinct MLS keys and a
/// relaunched session gets its own back.
struct SeededScopedKeyStores: IdentityKeyStoreFactory {
  let seed: Data

  func makeStore(account: String) -> any KeyStore {
    InMemoryKeyStore(seed: Data(SHA256.hash(data: seed + Data(account.utf8))))
  }
}

extension SessionManager {
  /// The id other sessions know this one by.
  var memberID: Data { myMemberID! }

  func useSeededScopedKeys(_ seed: Data) {
    makeCoreIdentityProvider = { identity in
      CoreIdentityProvider(rootIdentity: identity, storeFactory: SeededScopedKeyStores(seed: seed))
    }
  }
}

func wipeStoreFamily(_ store: EncryptedStore) {
  store.wipe()
  store.companion(suffix: ".crypto").wipe()
  store.companion(suffix: ".transaction").wipe()
  store.companion(suffix: CoreCheckpointStore.companionSuffix).wipe()
}

func wipeStoreFamily(_ key: SymmetricKey, _ file: String) {
  wipeStoreFamily(EncryptedStore(key: key, fileName: file))
}

func freshStore() -> EncryptedStore {
  let store = EncryptedStore(key: SymmetricKey(size: .bits256))
  wipeStoreFamily(store)
  return store
}
