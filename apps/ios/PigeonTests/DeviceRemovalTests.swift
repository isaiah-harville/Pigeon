import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Removing one of the user's devices.
extension SessionEngineTests {
  private func device(_ byte: UInt8) -> Data {
    Data(repeating: byte, count: HistoryMessageRef.memberIDBytes)
  }

  /// This phone linked an iPad, which linked a laptop, which linked a watch.
  private func linkThree(to alice: Fixture) {
    let ids = [alice.manager.memberID, device(1), device(2), device(3)]
    alice.state.linkedDevices = zip(ids, ["Phone", "iPad", "Laptop", "Watch"]).enumerated().map {
      index, device in
      LinkedDevice(
        device: device.0.hexEncoded, name: device.1,
        linkedBy: index == 0 ? nil : ids[index - 1].hexEncoded, isThisDevice: index == 0)
    }
    alice.manager.absorbEngineEvents()
  }

  func testRemovingADeviceTakesWhatItLinkedUnlessTheUserKeepsIt() async throws {
    let alice = try await makeFixture()
    linkThree(to: alice)
    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    let linked = alice.manager.devicesLinked(through: iPad)
    XCTAssertEqual(linked.map(\.name), ["Laptop", "Watch"])
    XCTAssertEqual(
      try alice.manager.removeOwnDevice(iPad, keeping: [linked[0]]),
      DeviceRemoval(alsoRemoved: ["Watch"]))
    XCTAssertEqual(alice.manager.listedOwnDevices.map(\.name), ["Phone", "Laptop"])
    XCTAssertThrowsError(try alice.manager.removeOwnDevice(iPad, keeping: []))
  }

  /// The old phone linked this one, which linked an iPad.
  func testRemovingAnOldPhoneAsksAboutWhatThisOneLinked() async throws {
    let alice = try await makeFixture()
    let old = device(1)
    alice.state.linkedDevices = [
      LinkedDevice(device: old.hexEncoded, name: "Old", linkedBy: nil, isThisDevice: false),
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "Phone", linkedBy: old.hexEncoded,
        isThisDevice: true),
      LinkedDevice(
        device: device(2).hexEncoded, name: "iPad", linkedBy: alice.manager.memberID.hexEncoded,
        isThisDevice: false),
    ]
    alice.manager.absorbEngineEvents()
    let oldPhone = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    let linked = alice.manager.devicesLinked(through: oldPhone)
    XCTAssertEqual(linked.map(\.name), ["iPad"])
    XCTAssertEqual(
      try alice.manager.removeOwnDevice(oldPhone, keeping: linked), DeviceRemoval())
    XCTAssertEqual(alice.manager.listedOwnDevices.map(\.name), ["Phone", "iPad"])
    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    XCTAssertEqual(alice.manager.devicesLinked(through: iPad), [])
  }

  func testTheUserHearsWhoGoesOnWritingAndWhichGroupsItStaysIn() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkThree(to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    for name in ["Mine", "Theirs"] {
      try await alice.manager.createGroup(name: name, memberIDs: [bob.id], relayURL: relay)
    }
    for index in alice.state.groups.indices {
      alice.state.groups[index].members.append(device(1).hexEncoded)
      if alice.state.groups[index].name == "Theirs" {
        alice.state.groups[index].owner = device(1).hexEncoded
      }
    }
    alice.state.contactsNotReadingLinks = [bob.id.hexEncoded]
    alice.manager.absorbEngineEvents()

    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    XCTAssertEqual(alice.manager.groupsStuck(with: [iPad]).map(\.name), ["Theirs"])
    let ids = Dictionary(uniqueKeysWithValues: alice.manager.groups.map { ($0.name, $0.groupID) })
    let (mine, theirs) = (try XCTUnwrap(ids["Mine"]), try XCTUnwrap(ids["Theirs"]))
    XCTAssertEqual(
      try alice.manager.removeOwnDevice(iPad, keeping: []),
      DeviceRemoval(
        alsoRemoved: ["Laptop", "Watch"], notTold: ["Bob"], ownedGroups: [theirs],
        otherGroups: [mine], sharedGroups: alice.manager.groups.map(\.groupID)))
  }

  /// A group that holds people takes the iPad out, and this phone is its owner then.
  func testNoGroupIsNamedWhereThisPhoneSharesTheOwnersRole() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkThree(to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    try await alice.manager.createGroup(name: "Birds", memberIDs: [bob.id], relayURL: relay)
    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    let devices = [device(1).hexEncoded, alice.manager.memberID.hexEncoded]
    alice.state.groups[0].members.append(devices[0])
    alice.state.groups[0].owner = devices[0]
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.groupsStuck(with: [iPad]).map(\.name), ["Birds"])

    alice.manager.linksDevices = true
    let old = alice.state.groups[0].groupId
    alice.state.groupUpgrades[old] = .fake(.upgraded)
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.groupsStuck(with: [iPad]), [])
    alice.state.groupUpgrades = [:]

    alice.state.groups[0].persons = [
      GroupPerson(
        personId: Self.person.hexEncoded, account: nil, devices: devices, missing: [],
        isOwner: true,
        isAdmin: true, isConfirmed: true)
    ]
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.groupsStuck(with: [iPad]), [])
  }

  /// The lost iPad may have begun the upgrade, which this phone can start again.
  func testAGroupThatIsBeingReplacedCanStillLeaveItsOwnerBehind() async throws {
    let alice = try await makeFixture()
    alice.manager.linksDevices = true
    let bob = try await addPeer("Bob", to: alice)
    linkThree(to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    try await alice.manager.createGroup(name: "Birds", memberIDs: [bob.id], relayURL: relay)
    alice.state.groups[0].members.append(device(1).hexEncoded)
    alice.state.groups[0].owner = device(1).hexEncoded
    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)

    let steps: [(GroupUpgradeStep, Bool)] = [
      (.ready, true), (.started, true), (.notAllowed, false),
    ]
    for (step, canLeave) in steps {
      alice.state.groupUpgrades[alice.state.groups[0].groupId] = .fake(step)
      alice.manager.absorbEngineEvents()
      let stuck = alice.manager.groupsStuck(with: [iPad])
      XCTAssertEqual(stuck.map(\.canLeaveOwnerBehind), [canLeave])
    }
  }

  /// A closed group has no invite links left, and one that holds people drops the device.
  func testOnlyOpenGroupsAreNamedForTheirInviteLinks() async throws {
    let alice = try await makeFixture()
    alice.manager.linksDevices = true
    let bob = try await addPeer("Bob", to: alice)
    linkThree(to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    for name in ["Open", "Replaced", "Without it"] {
      try await alice.manager.createGroup(name: name, memberIDs: [bob.id], relayURL: relay)
    }
    for index in alice.state.groups.indices where alice.state.groups[index].name != "Without it" {
      alice.state.groups[index].members.append(device(1).hexEncoded)
      if alice.state.groups[index].name == "Replaced" {
        alice.state.groupUpgrades[alice.state.groups[index].groupId] = .fake(.upgraded)
      }
    }
    alice.manager.absorbEngineEvents()
    let iPad = try XCTUnwrap(alice.manager.otherOwnDevices.first)
    let removal = try alice.manager.removeOwnDevice(iPad, keeping: [])
    let named = alice.manager.groups.filter { removal.sharedGroups.contains($0.groupID) }
    XCTAssertEqual(named.map(\.name), ["Open"])
  }

  func testANewGroupStartsWithTheContactsOfTheOldOneAndNamesTheRest() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    let carol = try await addPeer("Carol", to: alice)
    linkThree(to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    try await alice.manager.createGroup(name: "Birds", memberIDs: [bob.id], relayURL: relay)
    let stranger = device(9)
    alice.state.groups[0].members += [device(1).hexEncoded, stranger.hexEncoded]
    alice.manager.absorbEngineEvents()

    let birds = try XCTUnwrap(alice.manager.groups.first)
    XCTAssertEqual(
      alice.manager.newGroupDraft(from: birds, adding: carol.id),
      NewGroupDraft(
        id: birds.groupID, name: "Birds", members: [bob.id, carol.id],
        missing: ["Member 090909"]))
    alice.manager.blockGroupMember(stranger)
    XCTAssertEqual(alice.manager.newGroupDraft(from: birds, adding: nil).missing, [])
  }

  func testAPhoneThatWasRemovedSaysSo() async throws {
    let alice = try await makeFixture()
    XCTAssertFalse(alice.manager.isRemovedDevice)
    linkThree(to: alice)
    XCTAssertFalse(alice.manager.isRemovedDevice)
    alice.state.linkedDevices = []
    alice.manager.absorbEngineEvents()
    XCTAssertTrue(alice.manager.isRemovedDevice)
    let after = try await alice.relaunched()
    XCTAssertTrue(after.isRemovedDevice)
  }

  func testLinkingStaysHidden() async throws {
    let alice = try await makeFixture()
    XCTAssertFalse(alice.manager.linksDevices)
    XCTAssertFalse(alice.state.readsLinkedDevices)
    let flow = LinkFlow(side: .existing, session: alice.manager)
    flow.scan("new")
    XCTAssertEqual(flow.problem, .failed)
    XCTAssertEqual(alice.state.linkCalls, [])
  }
}

@MainActor
final class RemovedDeviceKeyTests: CloudHistoryTestCase {
  func testHistoryGetsANewKeyOnceICloudCanBeReached() async throws {
    let phone = try await phone().launch()
    phone.send("hello", to: try addBob(to: phone))
    try await iCloud(phone).turnOn()
    XCTAssertEqual(try keys.allKeys().count, 1)

    await cloud.fail(with: .Unavailable(message: "no network"))
    XCTAssertTrue(try iCloud(phone).needsNewKey())
    try await iCloud(phone).sync()
    XCTAssertNotNil(try iCloud(phone).settings.needsNewKeySince)

    await cloud.fail(with: nil)
    try await iCloud(phone).sync()
    XCTAssertNil(try iCloud(phone).settings.needsNewKeySince)
    XCTAssertEqual(try keys.allKeys().count, 2)
  }

  /// iCloud works, and only its keychain does not.
  func testNothingIsSentUnderTheOldKey() async throws {
    let phone = try await phone().launch()
    let bob = try addBob(to: phone)
    try await iCloud(phone).turnOn()
    phone.send("before", to: bob)
    try await iCloud(phone).sync()
    let sent = await cloud.journal.count

    keys.refuseNewKeys(true)
    XCTAssertTrue(try iCloud(phone).needsNewKey())
    phone.send("after", to: bob)
    try await iCloud(phone).sync()
    let held = await cloud.journal.count
    XCTAssertEqual(held, sent)

    keys.refuseNewKeys(false)
    try await iCloud(phone).sync()
    let all = await cloud.journal.count
    XCTAssertGreaterThan(all, sent)
    XCTAssertEqual(try keys.allKeys().count, 2)
  }

  /// Another of the user's devices may have it on.
  func testAPhoneThatTurnsHistoryOnLaterMakesANewKey() async throws {
    let ada = try phone()
    let before = try await ada.launch()
    XCTAssertTrue(try iCloud(before).needsNewKey())
    before.releaseEngine()
    let after = try await ada.launch()
    try await iCloud(after).turnOn()
    XCTAssertNil(try iCloud(after).settings.needsNewKeySince)
    XCTAssertFalse(try keys.allKeys().isEmpty)
  }
}
