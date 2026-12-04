import CoreBluetooth
import Foundation
import PigeonFFI

@MainActor
@Observable
final class PeerTransport: NSObject, Transport {

  let kind: TransportKind? = .bluetooth
  var status: TransportStatus = .idle
  private(set) var connectedPeerCount = 0
  private(set) var log: [String] = []
  private(set) var isEnabled: Bool

  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  @ObservationIgnored private var centralRef: CBCentralManager?
  @ObservationIgnored private var peripheralManagerRef: CBPeripheralManager?

  var central: CBCentralManager {
    guard let centralRef else {
      preconditionFailure("CBCentralManager used before initialization")
    }
    return centralRef
  }

  var peripheralManager: CBPeripheralManager {
    guard let peripheralManagerRef else {
      preconditionFailure("CBPeripheralManager used before initialization")
    }
    return peripheralManagerRef
  }

  var outboundCharacteristic: CBMutableCharacteristic?
  var subscribedCentrals: [CBCentral] = []

  var peripherals: [UUID: CBPeripheral] = [:]
  var inboundCharacteristics: [UUID: CBCharacteristic] = [:]

  private var fragmenter = Fragmenter()
  var reassembly = ReassemblyPool()
  private var sweepTimer: Timer?
  private var pendingNotifications: [Data] = []
  var didAddService = false

  override convenience init() {
    self.init(enabled: true)
  }

  init(enabled: Bool) {
    isEnabled = enabled
    super.init()
    // Restore identifiers let iOS relaunch the app in the background for a BLE
    // event after termination.
    centralRef = CBCentralManager(
      delegate: self,
      queue: nil,
      options: [CBCentralManagerOptionRestoreIdentifierKey: "com.isaiah-harville.Pigeon.central"])
    peripheralManagerRef = CBPeripheralManager(
      delegate: self,
      queue: nil,
      options: [
        CBPeripheralManagerOptionRestoreIdentifierKey: "com.isaiah-harville.Pigeon.peripheral"
      ])
    if enabled { startSweepTimer() }
  }

  private func startSweepTimer() {
    guard sweepTimer == nil else { return }
    sweepTimer = Timer.scheduledTimer(withTimeInterval: 5.0, repeats: true) { [weak self] _ in
      guard let self else { return }
      Task { @MainActor in self.sweep() }
    }
  }

  private func sweep() {
    guard isEnabled else { return }
    guard central.state == .poweredOn else { return }
    startScanningIfReady()
    for peripheral in peripherals.values
    where peripheral.state != .connected && peripheral.state != .connecting {
      central.connect(peripheral, options: nil)
    }
  }

  func broadcast(_ message: Data) {
    broadcast(message, to: nil)
  }

  func broadcast(_ message: Data, to _: Data?) {
    guard isEnabled else { return }
    let fragments: [Fragment]
    do {
      fragments = try fragmenter.fragment(
        message, maxPayloadPerFragment: fragmentPayloadBudget())
    } catch {
      note(.fragmentationFailed)
      return
    }

    var writeTargets = 0
    var notified = false
    for fragment in fragments {
      let bytes = fragment.encoded()

      for (id, peripheral) in peripherals where peripheral.state == .connected {
        if let characteristic = inboundCharacteristics[id] {
          peripheral.writeValue(bytes, for: characteristic, type: .withResponse)
          writeTargets += 1
        }
      }

      // `updateValue` fails when the transmit queue is full, so notifications
      // are queued and resent from `peripheralManagerIsReady`.
      if outboundCharacteristic != nil, !subscribedCentrals.isEmpty {
        enqueueNotification(bytes)
        notified = true
      }
    }
    let paths = writeTargets > 0 || notified
    note(paths ? .transportBroadcast : .transportNoPath)
  }

  func refreshConnections() {
    guard isEnabled else { return }
    guard central.state == .poweredOn else { return }
    central.stopScan()
    startScanningIfReady()
    sweep()
    for peripheral in peripherals.values where peripheral.state == .connected {
      peripheral.discoverServices([BluetoothConstants.service])
    }
    note(.transportRefresh)
  }

  func setEnabled(_ enabled: Bool) {
    guard isEnabled != enabled else { return }
    isEnabled = enabled
    if enabled {
      startSweepTimer()
      installPeripheralServiceIfReady()
      startScanningIfReady()
      sweep()
    } else {
      sweepTimer?.invalidate()
      sweepTimer = nil
      central.stopScan()
      for peripheral in peripherals.values {
        central.cancelPeripheralConnection(peripheral)
      }
      peripheralManager.stopAdvertising()
      peripheralManager.removeAllServices()
      didAddService = false
      outboundCharacteristic = nil
      subscribedCentrals.removeAll()
      inboundCharacteristics.removeAll()
      pendingNotifications.removeAll()
      connectedPeerCount = 0
      status = .idle
    }
  }

  private func fragmentPayloadBudget() -> Int {
    var lengths: [Int] = []
    for (id, peripheral) in peripherals
    where peripheral.state == .connected && inboundCharacteristics[id] != nil {
      lengths.append(peripheral.maximumWriteValueLength(for: .withResponse))
    }
    for central in subscribedCentrals {
      lengths.append(central.maximumUpdateValueLength)
    }
    return Self.fragmentPayloadBudget(smallestNegotiatedLength: lengths.min())
  }

  static func fragmentPayloadBudget(smallestNegotiatedLength: Int?) -> Int {
    guard let length = smallestNegotiatedLength else {
      return BluetoothConstants.maxFragmentPayload
    }
    let usable = length - BluetoothConstants.fragmentHeaderSize
    return min(
      max(usable, BluetoothConstants.maxFragmentPayload),
      BluetoothConstants.maxFragmentPayloadCeiling)
  }

  func note(_ event: DiagnosticEvent) {
    DiagnosticLog.record(event, in: &log, limit: 200)
  }

  func updateConnectedCount() {
    connectedPeerCount = peripherals.values.filter { $0.state == .connected }.count
  }

  private func enqueueNotification(_ bytes: Data) {
    pendingNotifications.append(bytes)
    flushNotifications()
  }

  func flushNotifications() {
    guard let characteristic = outboundCharacteristic else { return }
    while let next = pendingNotifications.first {
      if peripheralManager.updateValue(next, for: characteristic, onSubscribedCentrals: nil) {
        pendingNotifications.removeFirst()
      } else {
        break
      }
    }
  }

  func receive(_ data: Data, from source: UUID) {
    guard isEnabled else { return }
    do {
      let fragment = try Fragment(decoding: data)
      if let message = try reassembly.ingest(fragment, from: source) {
        note(.transportReceived)
        _ = onMessage?(message, source.uuidString)
      }
    } catch {
      note(.malformedFragment)
    }
  }

  func startScanningIfReady() {
    guard isEnabled else { return }
    guard central.state == .poweredOn else { return }
    central.scanForPeripherals(
      withServices: [BluetoothConstants.service],
      options: [CBCentralManagerScanOptionAllowDuplicatesKey: false])
    status = .scanning
    note(.transportScanning)
  }
}
