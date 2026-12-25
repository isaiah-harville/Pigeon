import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Who a group's member list shows, and what an admin can do to them.
extension SessionEngineTests {
  private static func id(_ byte: UInt8) -> Data {
    Data(repeating: byte, count: HistoryMessageRef.memberIDBytes)
  }

  private static func member(
    _ role: GroupMember.Role, _ devices: [Data], isConfirmed: Bool = true
  ) -> GroupMember {
    GroupMember(
      id: Data([UInt8(devices.count)]) + (devices.first ?? Data()).prefix(31), devices: devices,
      expectedDevices: 0, role: role, isConfirmed: isConfirmed)
  }

  /// Admins are named by all of their devices, in both kinds of group.
  private static func group(people: [GroupMember], holdsPeople: Bool = true) -> ChatGroup {
    ChatGroup(
      groupID: Data(repeating: 9, count: 32), name: "Birds", relayURL: "",
      owner: people.first { $0.role == .owner }?.devices.first ?? Data(),
      admins: people.filter { $0.role != .member }.flatMap(\.devices),
      members: people.flatMap(\.devices), people: holdsPeople ? people : [], pendingInvitees: [],
      epoch: 1, dissolved: false, isLeaving: false)
  }

  func testAnAdminActsOnPeopleButNotOnTheOwnerOrThemselves() {
    let owner = Self.member(.owner, [Self.id(1), Self.id(2)])
    let me = Self.member(.admin, [Self.id(3), Self.id(4)])
    let admin = Self.member(.admin, [Self.id(5)])
    let plain = Self.member(.member, [Self.id(6), Self.id(7)])
    let group = Self.group(people: [owner, me, admin, plain])

    func actions(_ member: GroupMember, by device: UInt8) -> [GroupMemberAction] {
      group.actions(on: member, by: Self.id(device), smallest: 1)
    }
    XCTAssertEqual(actions(owner, by: 4), [])
    XCTAssertEqual(actions(me, by: 4), [])
    XCTAssertEqual(actions(admin, by: 4), [.demote, .remove])
    XCTAssertEqual(actions(plain, by: 4), [.promote, .remove])
    XCTAssertEqual(actions(plain, by: 2), [.promote, .remove], "the owner's other device")
    XCTAssertEqual(actions(admin, by: 6), [])
    XCTAssertTrue(group.isOwned(by: Self.id(2)))
    XCTAssertFalse(group.isOwned(by: Self.id(3)))
  }

  func testNobodyIsTakenOutOfTheSmallestGroup() {
    let people = (1...3).map { Self.member($0 == 1 ? .owner : .member, [Self.id($0)]) }
    let group = Self.group(people: people, holdsPeople: false)
    XCTAssertEqual(group.roster.map(\.devices), people.map(\.devices))
    XCTAssertEqual(
      group.actions(on: group.roster[1], by: Self.id(1), smallest: 3), [.promote])
    XCTAssertEqual(
      group.actions(on: group.roster[1], by: Self.id(1), smallest: 1), [.promote, .remove])
  }

  func testAPersonIsOneMemberWithTheirDevicesBelow() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    let tablet = try await addPeer("Bob's tablet", to: alice)
    let relay = try XCTUnwrap(URL(string: "https://relay.example"))
    try await alice.manager.createGroup(
      name: "Birds", memberIDs: [bob.id, tablet.id], relayURL: relay)
    alice.state.link([bob.id.hexEncoded, tablet.id.hexEncoded], as: Self.person.hexEncoded)
    let me = alice.manager.memberID
    alice.state.groups[0].persons = [
      GroupPerson(
        personId: "01", account: nil, devices: [me.hexEncoded], missing: [], isOwner: true,
        isAdmin: true, isConfirmed: true),
      GroupPerson(
        personId: Self.person.hexEncoded, account: nil,
        devices: [bob.id.hexEncoded, tablet.id.hexEncoded], missing: ["0a"], isOwner: false,
        isAdmin: false, isConfirmed: false),
    ]
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(
      alice.manager.groupStatusText(.memberAdded(actor: bob.id, subject: tablet.id)),
      "Bob added their other device")

    let group = try XCTUnwrap(alice.manager.groups.first)
    XCTAssertEqual(alice.manager.peopleCount(in: group), 2)
    XCTAssertEqual(group.roster.map(alice.manager.name(of:)), ["You", "Bob"])
    XCTAssertEqual(group.roster.map(\.isConfirmed), [true, false])
    XCTAssertEqual(group.roster[1].expectedDevices, 1)
    XCTAssertEqual(alice.manager.listedDevices(of: group.roster[0]), [])
    XCTAssertEqual(
      alice.manager.listedDevices(of: group.roster[1]).map(\.name), ["Bob", "Bob's tablet"])
  }

  func testBlockingSomeoneWhoIsNoContactCoversEachOfTheirDevices() async throws {
    let alice = try await makeFixture()
    let stranger = Self.member(.member, [Self.id(1), Self.id(2)])
    XCTAssertEqual(
      alice.manager.listedDevices(of: stranger).map(\.name), ["Device 010101", "Device 020202"])
    alice.manager.blockGroupMember(stranger)
    XCTAssertTrue(stranger.devices.allSatisfy(alice.manager.isBlocked(memberID:)))
    alice.manager.unblockGroupMember(stranger)
    XCTAssertFalse(alice.manager.isBlocked(stranger))
  }

  func testANewGroupIsOfferedOnlyForAnAppThatIsTooOldAndOnlyWhileTheyAreOut() async throws {
    let alice = try await makeFixture()
    let tooOld = GroupStatusEvent.inviteeNotAdded(
      subject: Self.id(3), reason: "this member's app only knows groups of single devices, or")
    let other = GroupStatusEvent.inviteeNotAdded(subject: Self.id(3), reason: "the group is full")
    let without = Self.group(people: [Self.member(.owner, [Self.id(1)])])
    let with = Self.group(
      people: [Self.member(.owner, [Self.id(1)]), Self.member(.member, [Self.id(3)])])

    XCTAssertEqual(tooOld.inviteeWithOldApp(notIn: without), Self.id(3))
    XCTAssertNil(tooOld.inviteeWithOldApp(notIn: with))
    XCTAssertNil(other.inviteeWithOldApp(notIn: without))
    XCTAssertFalse(alice.manager.groupStatusText(tooOld).contains("single devices"))
    XCTAssertTrue(alice.manager.groupStatusText(other).contains("the group is full"))
  }

  func testANoticeTellsTheUsersOwnDevicesApart() async throws {
    let alice = try await makeFixture()
    let (me, tablet, bob) = (alice.manager.memberID, Self.id(1), Self.id(2))
    alice.state.linkedDevices = [
      LinkedDevice(device: me.hexEncoded, name: "Phone", linkedBy: nil, isThisDevice: true),
      LinkedDevice(
        device: tablet.hexEncoded, name: "Tablet", linkedBy: me.hexEncoded, isThisDevice: false),
    ]
    alice.manager.absorbEngineEvents()

    func text(_ status: GroupStatusEvent) -> String { alice.manager.groupStatusText(status) }
    XCTAssertEqual(text(.memberAdded(actor: me, subject: tablet)), "You added your other device")
    XCTAssertEqual(text(.memberAdded(actor: tablet, subject: me)), "You added this device")
    XCTAssertEqual(
      text(.adminPromoted(actor: me, subject: tablet)), "You made your other device an admin")
    XCTAssertTrue(text(.memberRemoved(actor: bob, subject: me)).hasSuffix(" removed you"))
    XCTAssertEqual(alice.manager.shownDevice(me), "this device")
    XCTAssertEqual(alice.manager.shownDevice(tablet), "your Tablet")
  }
}
