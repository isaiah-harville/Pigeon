import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// The SDK has a `Contact` too.
typealias Contact = Pigeon.Contact

/// A relay that every session in a test shares. It holds a mailbox's packets
/// until the session that owns it connects.
@MainActor
final class TestBus {
  private var online: [Data: BusRelay] = [:]
  private var mailboxes: [Data: [Data]] = [:]
  private(set) var dispositions: [TransportMessageDisposition] = []

  func connect(_ relay: BusRelay, mailbox: Data) {
    online[mailbox] = relay
    for packet in mailboxes.removeValue(forKey: mailbox) ?? [] {
      dispositions.append(relay.deliver(packet))
    }
    relay.session?.flushOnConnectivity()
  }

  func disconnect(_ session: SessionManager) {
    online = online.filter { $0.value.session !== session }
  }

  func deposit(_ packet: Data, for mailbox: Data) {
    if let relay = online[mailbox] {
      dispositions.append(relay.deliver(packet))
    } else {
      mailboxes[mailbox, default: []].append(packet)
    }
  }
}

/// One session's connection to a `TestBus`: it deposits what the core has
/// pending, in order, and tells the core each item is stored.
@MainActor
final class BusRelay: PairwiseDepositing {
  let bus: TestBus
  weak var session: SessionManager?
  var onEffectDelivered: ((String) -> Bool)?
  var cardRelays: (Data) -> [URL] = { _ in [] }
  private var deposited: Set<String> = []
  private var waiting: [PairwiseRelayEffect] = []
  private var isDepositing = false

  init(bus: TestBus) { self.bus = bus }

  func reconfigure(snapshot: PigeonCoreSnapshot) {
    let effects = PairwiseRelayTransport.deposits(for: snapshot, cardRelays: cardRelays)
    let deliverable = Set(effects.values.joined().map(\.id))
    for item in snapshot.pendingOutbound
    where deliverable.contains(item.id) && deposited.insert(item.id).inserted {
      waiting.append(
        PairwiseRelayEffect(
          id: item.id, recipient: item.destination, payload: item.payload,
          delivery: item.delivery))
    }
    guard !isDepositing else { return }
    isDepositing = true
    defer { isDepositing = false }
    while !waiting.isEmpty {
      let effect = waiting.removeFirst()
      let envelope = SessionEnvelope.anonymous(
        type: .pairwise, recipient: effect.recipient, payload: effect.payload)
      _ = onEffectDelivered?(effect.id)
      bus.deposit(relayMeshPacket(payload: envelope.encoded()).encoded(), for: effect.recipient)
    }
  }

  func disconnect() {}

  fileprivate func deliver(_ packet: Data) -> TransportMessageDisposition {
    session?.receive(packet) ?? .retryAfterRestart
  }
}

/// Records whether its session told it to disconnect.
@MainActor
final class RecordingRelay: PairwiseDepositing {
  var onEffectDelivered: ((String) -> Bool)?
  var cardRelays: (Data) -> [URL] = { _ in [] }
  private(set) var isConnected = true

  func reconfigure(snapshot _: PigeonCoreSnapshot) { isConnected = true }
  func disconnect() { isConnected = false }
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
    store: InMemoryKeyStore(seed: seed))
  let relay = BusRelay(bus: bus)
  let manager = SessionManager(identity: identity, relay: nil, pairwiseRelay: relay)
  relay.session = manager
  manager.useSeededScopedKeys(seed)
  try manager.attachStore(EncryptedStore(key: key, fileName: file))
  bus.connect(relay, mailbox: try XCTUnwrap(manager.myMailboxAddress))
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

  /// The relay connections of a session that opens real ones.
  var livePairwiseRelay: PairwiseRelayTransport {
    get throws { try XCTUnwrap(pairwiseRelay as? PairwiseRelayTransport) }
  }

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
  _ = store.mediaStore()?.wipe()
}

func wipeStoreFamily(_ key: SymmetricKey, _ file: String) {
  wipeStoreFamily(EncryptedStore(key: key, fileName: file))
}

func freshStore() -> EncryptedStore {
  let store = EncryptedStore(key: SymmetricKey(size: .bits256))
  wipeStoreFamily(store)
  return store
}
