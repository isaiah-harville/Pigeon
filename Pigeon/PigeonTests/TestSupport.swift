import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class NoopTransport: Transport {
  var status: TransportStatus = .idle
  var connectedPeerCount = 0
  var log: [String] = []
  var onMessage: ((Data, String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  func broadcast(_: Data, to _: Data?) {}
}

@MainActor
final class RecordingTransport: Transport {
  let kind: TransportKind?
  var status: TransportStatus = .idle
  var connectedPeerCount = 0
  var log: [String] = []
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

  func disconnect(_ identity: Data) { online[identity] = nil }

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
  var log: [String] = []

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

func randomSeed() -> Data { Curve25519.Signing.PrivateKey().rawRepresentation }

func launchSession(seed: Data, key: SymmetricKey, file: String, bus: TestBus) throws
  -> SessionManager
{
  let identity = try IdentityManager(store: InMemoryKeyStore(seed: seed))
  let transport = BusTransport(identity: identity.publicKey.rawRepresentation, bus: bus)
  let manager = SessionManager(identity: identity, mesh: MeshService(transport: transport))
  try manager.attachStore(EncryptedStore(key: key, fileName: file))
  bus.connect(manager.myID, transport)
  return manager
}

func contactCard(_ manager: SessionManager) throws
  -> (PigeonIdentityBundle, ContactPrekeyBundles)
{
  let card = try XCTUnwrap(manager.myCard)
  return (
    card.bundle,
    ContactPrekeyBundles(
      chat: try XCTUnwrap(card.prekeyBundle),
      control: try XCTUnwrap(card.pairwiseControlPrekeyBundle))
  )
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
