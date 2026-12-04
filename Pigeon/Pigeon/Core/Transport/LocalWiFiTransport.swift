//  An open local link: any nearby Pigeon peer is accepted. Confidentiality,
//  authentication, and ordering come from the Olm session and identity binding
//  above this layer. The Multipeer session is still encrypted (`.required`) and
//  advertises a random per-launch name with no discovery info, so the local
//  network sees neither the device name nor readable content.

import Foundation
import MultipeerConnectivity

@MainActor
final class LocalWiFiTransport: NSObject, Transport {

  /// Bonjour allows at most 15 lowercase letters, digits, or hyphens. Must match
  /// the `NSBonjourServices` Info.plist entries.
  static let serviceType = "pigeon-mesh"

  let kind: TransportKind? = .localWiFi
  private(set) var status: TransportStatus = .idle
  private(set) var connectedPeerCount = 0
  private(set) var log: [String] = []
  private var isEnabled: Bool { connectivityGate.isEnabled }

  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  private let localName: String

  nonisolated(unsafe) private let session: MCSession
  nonisolated(unsafe) private let advertiser: MCNearbyServiceAdvertiser
  nonisolated(unsafe) private let browser: MCNearbyServiceBrowser
  nonisolated private let connectivityGate: TransportGate

  override convenience init() {
    self.init(enabled: true)
  }

  init(enabled: Bool) {
    connectivityGate = TransportGate(enabled: enabled)
    localName = "P-" + UUID().uuidString.prefix(8)
    let peerID = MCPeerID(displayName: localName)
    session = MCSession(peer: peerID, securityIdentity: nil, encryptionPreference: .required)
    advertiser = MCNearbyServiceAdvertiser(
      peer: peerID, discoveryInfo: nil, serviceType: Self.serviceType)
    browser = MCNearbyServiceBrowser(peer: peerID, serviceType: Self.serviceType)
    super.init()
    session.delegate = self
    advertiser.delegate = self
    browser.delegate = self
    if enabled {
      advertiser.startAdvertisingPeer()
      browser.startBrowsingForPeers()
      status = .scanning
      note(.wifiReady)
    }
  }

  deinit {
    advertiser.stopAdvertisingPeer()
    browser.stopBrowsingForPeers()
    session.disconnect()
  }

  func broadcast(_ message: Data, to _: Data?) {
    guard isEnabled else { return }
    let peers = session.connectedPeers
    guard !peers.isEmpty else { return }
    do {
      try session.send(message, toPeers: peers, with: .reliable)
      note(.transportBroadcast)
    } catch {
      note(.wifiSendFailed)
    }
  }

  func refreshConnections() {
    guard isEnabled else { return }
    browser.stopBrowsingForPeers()
    browser.startBrowsingForPeers()
    advertiser.startAdvertisingPeer()
    status = .scanning
    note(.transportRefresh)
  }

  func setEnabled(_ enabled: Bool) {
    guard isEnabled != enabled else { return }
    connectivityGate.setEnabled(enabled)
    if enabled {
      advertiser.startAdvertisingPeer()
      browser.startBrowsingForPeers()
      status = .scanning
    } else {
      advertiser.stopAdvertisingPeer()
      browser.stopBrowsingForPeers()
      session.disconnect()
      connectedPeerCount = 0
      status = .idle
    }
  }

  nonisolated static func shouldInvite(myName: String, peerName: String) -> Bool {
    myName < peerName
  }

  private func note(_ event: DiagnosticEvent) {
    DiagnosticLog.record(event, in: &log, limit: 200)
  }

  private func deliver(_ data: Data, from name: String) {
    guard isEnabled else { return }
    note(.transportReceived)
    _ = onMessage?(data, "wifi:\(name)")
  }

  private func handleStateChange(connectedCount: Int, peer _: String, connected: Bool) {
    guard isEnabled else { return }
    connectedPeerCount = connectedCount
    if connected {
      note(.peerConnected)
      onConnectivity?()
    } else {
      note(.peerDisconnected)
    }
  }
}

extension LocalWiFiTransport: MCSessionDelegate {
  nonisolated func session(
    _ session: MCSession, peer peerID: MCPeerID, didChange state: MCSessionState
  ) {
    let count = session.connectedPeers.count
    let name = peerID.displayName
    let connected = state == .connected
    let settled = state != .connecting
    Task { @MainActor in
      if settled { self.handleStateChange(connectedCount: count, peer: name, connected: connected) }
    }
  }

  nonisolated func session(_: MCSession, didReceive data: Data, fromPeer peerID: MCPeerID) {
    let name = peerID.displayName
    Task { @MainActor in self.deliver(data, from: name) }
  }

  nonisolated func session(
    _: MCSession, didReceive _: InputStream, withName _: String, fromPeer _: MCPeerID
  ) {}
  nonisolated func session(
    _: MCSession, didStartReceivingResourceWithName _: String, fromPeer _: MCPeerID,
    with _: Progress
  ) {}
  nonisolated func session(
    _: MCSession, didFinishReceivingResourceWithName _: String, fromPeer _: MCPeerID,
    at _: URL?, withError _: Error?
  ) {}
}

extension LocalWiFiTransport: MCNearbyServiceAdvertiserDelegate {
  nonisolated func advertiser(
    _: MCNearbyServiceAdvertiser, didReceiveInvitationFromPeer _: MCPeerID,
    withContext _: Data?, invitationHandler: @escaping (Bool, MCSession?) -> Void
  ) {
    if !connectivityGate.performIfEnabled({ invitationHandler(true, session) }) {
      invitationHandler(false, nil)
    }
  }
}

extension LocalWiFiTransport: MCNearbyServiceBrowserDelegate {
  // The `[String: String]?` discovery info is imposed by the delegate protocol.
  // swiftlint:disable discouraged_optional_collection
  nonisolated func browser(
    _ browser: MCNearbyServiceBrowser, foundPeer peerID: MCPeerID,
    withDiscoveryInfo _: [String: String]?
  ) {
    // swiftlint:enable discouraged_optional_collection
    guard Self.shouldInvite(myName: localName, peerName: peerID.displayName) else { return }
    connectivityGate.performIfEnabled {
      browser.invitePeer(peerID, to: session, withContext: nil, timeout: 15)
    }
  }

  nonisolated func browser(_: MCNearbyServiceBrowser, lostPeer _: MCPeerID) {}
}
