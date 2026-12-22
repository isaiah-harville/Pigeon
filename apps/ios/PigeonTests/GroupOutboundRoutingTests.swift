import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class GroupOutboundRoutingTests: XCTestCase {
  private let inbox = Data(repeating: 7, count: pigeonSigningPublicKeyBytes)

  func testAnInviteEnvelopeGoesToTheMailboxOfItsInboxKey() throws {
    for kind: PigeonCoreOutboundKind in [
      .groupInviteRequest, .groupInviteReply, .groupInviteMaterial,
    ] {
      let outbound = try XCTUnwrap(
        GroupInviteRelayTransport.Outbound(invite(kind, relayURL: "https://relay.example")),
        "\(kind)")
      XCTAssertEqual(
        outbound,
        .init(
          id: "invite", relayURL: URL(string: "https://relay.example")!,
          destination: try mailboxAddress(publicKey: inbox), ciphertext: Data([1, 2])))
      XCTAssertEqual(
        GroupInviteRelayTransport.endpoint(for: outbound.relayURL),
        URL(string: "wss://relay.example/ws"))
    }
  }

  func testAnInviteEnvelopeNeedsAnInboxKeyAndATLSRelay() {
    XCTAssertNil(GroupInviteRelayTransport.Outbound(invite(.groupMessage)))
    XCTAssertNil(
      GroupInviteRelayTransport.Outbound(
        PigeonCoreOutboundItem(
          id: "invite", kind: .groupInviteRequest, relayURL: "https://relay.example",
          destination: Data(repeating: 7, count: 32), payload: Data([1, 2]))))
    for relayURL in ["ws://relay.example", "https://user@relay.example", "https://"] {
      XCTAssertNil(
        GroupInviteRelayTransport.Outbound(invite(.groupInviteRequest, relayURL: relayURL))
          .flatMap { GroupInviteRelayTransport.endpoint(for: $0.relayURL) },
        relayURL)
    }
  }

  func testAWelcomeFetchReachesOnlyATLSGroupRelay() {
    let locator = Data(repeating: 9, count: 32)
    func endpoint(_ relayURL: String) -> URL? {
      let item = PigeonCoreOutboundItem(
        id: "fetch", kind: .groupWelcomeFetch, relayURL: relayURL, destination: locator,
        payload: Data())
      return (try? item.welcomeFetch()).flatMap { GroupRelayTransport.endpoint(for: $0.relayURL) }
    }
    XCTAssertEqual(endpoint("wss://relay.example"), URL(string: "wss://relay.example/group/ws"))
    for relayURL in ["ws://relay.example", "https://user@relay.example", "https://", ""] {
      XCTAssertNil(endpoint(relayURL), relayURL)
    }
  }

  private func invite(
    _ kind: PigeonCoreOutboundKind, relayURL: String = "https://relay.example"
  ) -> PigeonCoreOutboundItem {
    PigeonCoreOutboundItem(
      id: "invite", kind: kind, relayURL: relayURL, destination: inbox, payload: Data([1, 2]))
  }
}
