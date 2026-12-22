import Foundation
import XCTest

@testable import PigeonFFI

final class PigeonOutboundRoutingTests: XCTestCase {
  private let coordinationID = Data(repeating: 2, count: 32)
  private let locator = Data(repeating: 9, count: 32)
  private let largestGroup: UInt32 = 128

  func testOnlyGroupRelayKindsBecomeRelayActions() {
    let kinds: [PigeonCoreOutboundKind] = [
      .unspecified, .pairwise, .groupJoinRequest, .groupJoinMaterial, .groupWelcome,
      .groupInviteRequest, .groupInviteReply, .groupInviteMaterial, .groupWelcomeFetch,
      .unknown(99),
    ]
    for kind in kinds {
      XCTAssertThrowsError(
        try item(kind, payload: Data([1])).relayAction(), "\(kind)")
    }
  }

  func testGroupRelayItemsNeedAFullDestinationAndAPayload() throws {
    let valid: [(PigeonCoreOutboundKind, Data)] = try [
      (.groupMessage, Data([1])),
      (.groupRelayRegistration, registration().serializedData()),
      (.groupRelayControl, control().serializedData()),
      (.groupCoordinator, submission().serializedData()),
      (.groupWelcomeDrop, welcomeDrop().serializedData()),
    ]
    for (kind, payload) in valid {
      XCTAssertNoThrow(try item(kind, payload: payload).relayAction(), "\(kind)")
      XCTAssertThrowsError(
        try item(kind, destination: Data(repeating: 2, count: 31), payload: payload)
          .relayAction(), "\(kind)")
      XCTAssertThrowsError(try item(kind, payload: Data()).relayAction(), "\(kind)")
      if kind != .groupMessage {
        XCTAssertThrowsError(
          try item(kind, payload: Data([0xFF, 0xFF])).relayAction(), "\(kind)")
      }
    }
  }

  func testARegistrationMustBeWellFormedForItsGroup() throws {
    let broken: [(inout Pigeon_Wire_V1_GroupRelayRegistration) -> Void] = [
      { $0.version = 1 },
      { $0.coordinationID = Data(repeating: 3, count: 32) },
      { $0.signature = Data(repeating: 3, count: pigeonSignatureBytes - 1) },
      { $0.permanentControllerPublicKey = Data(repeating: 1, count: 32) },
      { $0.capabilities = [] },
      { $0.capabilities[0].capabilityID = Data(repeating: 6, count: 31) },
      { $0.capabilities[0].publicKey = Data(repeating: 1, count: 32) },
    ]
    for (index, breakIt) in broken.enumerated() {
      var value = registration()
      breakIt(&value)
      XCTAssertThrowsError(
        try item(.groupRelayRegistration, payload: value.serializedData()).relayAction(),
        "case \(index)")
    }
  }

  func testAControlMayRevokeEveryCapabilityButMustBeWellFormed() throws {
    var revoke = control()
    revoke.kind = .revokeAll
    revoke.capabilities = []
    guard
      case .control(let routed) = try item(
        .groupRelayControl, payload: revoke.serializedData()
      ).relayAction()
    else { return XCTFail("a revoke-all control is a relay control") }
    XCTAssertEqual(routed.kind, .revokeAll)
    XCTAssertEqual(routed.capabilities, [])

    var grant = control()
    grant.kind = .grant
    guard
      case .control(let unknown) = try item(
        .groupRelayControl, payload: grant.serializedData()
      ).relayAction()
    else { return XCTFail("a control of a kind the app does not send still routes") }
    XCTAssertEqual(unknown.kind, .unknown(Pigeon_Wire_V1_GroupRelayControlKind.grant.rawValue))

    let broken: [(inout Pigeon_Wire_V1_GroupRelayControl) -> Void] = [
      { $0.version = 1 },
      { $0.coordinationID = Data(repeating: 3, count: 32) },
      { $0.permanentControllerPublicKey = Data(repeating: 1, count: 32) },
      { $0.capabilities[0].capabilityID = Data(repeating: 6, count: 31) },
    ]
    for (index, breakIt) in broken.enumerated() {
      var value = control()
      breakIt(&value)
      XCTAssertThrowsError(
        try item(.groupRelayControl, payload: value.serializedData()).relayAction(),
        "case \(index)")
    }
  }

  func testACoordinatorItemIsAFetchOnlyWhenItReadsAsAValidOne() throws {
    var single = fetch()
    single.throughEpoch = single.fromEpoch
    XCTAssertEqual(
      try item(.groupCoordinator, payload: single.serializedData()).relayAction(),
      .coordinatorFetch(
        PigeonGroupCoordinatorFetch(
          coordinationID: coordinationID, groupID: single.groupID,
          fromEpoch: 8, throughEpoch: 8)))

    var inverted = fetch()
    inverted.fromEpoch = 11
    var oldVersion = submission()
    oldVersion.version = 1
    var empty = submission()
    empty.candidate = Data()
    for payload in try [
      inverted.serializedData(), oldVersion.serializedData(), empty.serializedData(),
    ] {
      XCTAssertThrowsError(try item(.groupCoordinator, payload: payload).relayAction())
    }
  }

  func testAWelcomeDropIsForOneToAFullGroupOfReaders() throws {
    for readers in [1, largestGroup] {
      var value = welcomeDrop()
      value.readers = readers
      XCTAssertEqual(
        try item(.groupWelcomeDrop, payload: value.serializedData()).relayAction(),
        .welcomeDeposit(
          PigeonGroupWelcomeDeposit(
            coordinationID: coordinationID, locator: locator, welcome: Data([4, 5]),
            readers: readers)))
    }
    let broken: [(inout Pigeon_Wire_V1_GroupWelcomeDrop) -> Void] = [
      { $0.version = 2 },
      { $0.locator = Data(repeating: 9, count: 31) },
      { $0.welcome = Data() },
      { $0.readers = 0 },
      { $0.readers = self.largestGroup + 1 },
    ]
    for (index, breakIt) in broken.enumerated() {
      var value = welcomeDrop()
      breakIt(&value)
      XCTAssertThrowsError(
        try item(.groupWelcomeDrop, payload: value.serializedData()).relayAction(),
        "case \(index)")
    }
  }

  func testAWelcomeFetchNamesALocatorAndNeedsNoPayload() throws {
    let fetch = try item(
      .groupWelcomeFetch, destination: locator, payload: Data(),
      relayURL: "wss://relay.example/group"
    ).welcomeFetch()
    XCTAssertEqual(fetch.locator, locator)
    XCTAssertEqual(fetch.relayURL, URL(string: "wss://relay.example/group"))

    XCTAssertThrowsError(
      try item(.groupWelcomeFetch, destination: Data(repeating: 9, count: 31), payload: Data())
        .welcomeFetch())
    XCTAssertThrowsError(
      try item(.groupWelcomeDrop, destination: locator, payload: Data([1])).welcomeFetch())
  }

  private func item(
    _ kind: PigeonCoreOutboundKind, destination: Data? = nil, payload: Data,
    relayURL: String = "https://relay.example"
  ) -> PigeonCoreOutboundItem {
    PigeonCoreOutboundItem(
      id: "item", kind: kind, relayURL: relayURL,
      destination: destination ?? coordinationID, payload: payload)
  }

  private func capability() -> Pigeon_Wire_V1_GroupRelayCapability {
    var value = Pigeon_Wire_V1_GroupRelayCapability()
    value.capabilityID = Data(repeating: 6, count: 32)
    value.publicKey = Data(repeating: 1, count: pigeonSigningPublicKeyBytes)
    value.canAppend = true
    value.canRead = true
    return value
  }

  private func registration() -> Pigeon_Wire_V1_GroupRelayRegistration {
    var value = Pigeon_Wire_V1_GroupRelayRegistration()
    value.version = 2
    value.coordinationID = coordinationID
    value.capabilities = [capability()]
    value.signature = Data(repeating: 3, count: pigeonSignatureBytes)
    value.permanentControllerPublicKey = Data(repeating: 1, count: pigeonSigningPublicKeyBytes)
    return value
  }

  private func control() -> Pigeon_Wire_V1_GroupRelayControl {
    var value = Pigeon_Wire_V1_GroupRelayControl()
    value.version = 2
    value.coordinationID = coordinationID
    value.kind = .replaceAll
    value.capabilities = [capability()]
    value.expectedGeneration = 4
    value.newGeneration = 5
    value.permanentControllerPublicKey = Data(repeating: 1, count: pigeonSigningPublicKeyBytes)
    return value
  }

  private func submission() -> Pigeon_Wire_V1_GroupCoordinatorSubmission {
    var value = Pigeon_Wire_V1_GroupCoordinatorSubmission()
    value.version = pigeonCoreProtocolVersion
    value.claimedBaseEpoch = 7
    value.candidate = Data([5, 6])
    return value
  }

  private func fetch() -> Pigeon_Wire_V1_GroupEpochFetch {
    var value = Pigeon_Wire_V1_GroupEpochFetch()
    value.version = pigeonCoreProtocolVersion
    value.groupID = Data(repeating: 7, count: 32)
    value.fromEpoch = 8
    value.throughEpoch = 10
    return value
  }

  private func welcomeDrop() -> Pigeon_Wire_V1_GroupWelcomeDrop {
    var value = Pigeon_Wire_V1_GroupWelcomeDrop()
    value.version = 1
    value.locator = locator
    value.welcome = Data([4, 5])
    value.readers = 2
    return value
  }
}
