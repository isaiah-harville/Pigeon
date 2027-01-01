import PigeonClientSDK
import XCTest

@testable import Pigeon

/// The steps of a link as the screens show them.
extension SessionEngineTests {
  private static let iPad = String(repeating: "1d", count: HistoryMessageRef.memberIDBytes)

  private func makeLinking() async throws -> Fixture {
    let alice = try makeLocked()
    alice.manager.linksDevices = true
    try await alice.manager.attachStore(alice.store)
    XCTAssertTrue(alice.state.readsLinkedDevices)
    return alice
  }

  private func answer(_ step: PigeonClientSDK.LinkStep, on alice: Fixture) {
    alice.state.pendingLink = PendingLink(
      device: Self.iPad, name: "iPad", step: step, expiresAtMs: .max / 2)
    alice.manager.absorbEngineEvents()
  }

  func testTheOldDeviceLinksOnlyAfterTheCodeAndFaceID() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .existing, session: alice.manager)
    flow.scan("a contact card")
    XCTAssertEqual(flow.step, .ready)
    XCTAssertEqual(flow.problem, .refused("that is not the code a new device shows"))
    flow.scan("new")
    XCTAssertEqual(flow.step, .connecting)
    answer(.showCode(code: "123"), on: alice)
    XCTAssertEqual(flow.step, .showCode("123"))
    await flow.confirm {}
    answer(.confirm, on: alice)
    XCTAssertEqual(flow.step, .confirm(name: "iPad"))
    await flow.confirm { throw VaultError.authenticationFailed }
    XCTAssertEqual(flow.problem, .notConfirmed)
    XCTAssertEqual(alice.state.linkCalls, ["scan"])
    await flow.confirm {}
    XCTAssertEqual(flow.step, .linked(name: "iPad"))
    XCTAssertEqual(alice.state.linkCalls, ["scan", "confirm \(Self.iPad)"])
    XCTAssertEqual(alice.manager.ownDevices.map(\.name), ["iPad"])
  }

  /// Someone else's device may answer while Face ID is on screen.
  func testFaceIDCoversOnlyTheDeviceThatWasNamed() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .existing, session: alice.manager)
    flow.scan("new")
    answer(.confirm, on: alice)
    await flow.confirm {
      alice.state.pendingLink = PendingLink(
        device: "other", name: "iPad", step: .confirm, expiresAtMs: .max / 2)
      alice.manager.absorbEngineEvents()
    }
    XCTAssertEqual(alice.state.linkCalls, ["scan"])
  }

  func testANewDeviceShowsItsCodeAndIsLinkedOnceTheListHasIt() async throws {
    let alice = try await makeLinking()
    XCTAssertTrue(alice.manager.canBecomeLinkedDevice)
    let flow = LinkFlow(side: .new, session: alice.manager)
    flow.showOffer()
    XCTAssertEqual(flow.step, .showOffer("new"))
    answer(.enterCode, on: alice)
    flow.enter(code: "999")
    XCTAssertEqual(flow.step, .enterCode)
    XCTAssertEqual(flow.problem, .refused("that is not the code"))
    flow.enter(code: "123")
    XCTAssertNil(flow.problem)
    answer(.finishing, on: alice)
    alice.state.pendingLink = nil
    alice.state.linkedDevices = [
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "iPhone", linkedBy: Self.iPad,
        isThisDevice: true)
    ]
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(flow.step, .linked(name: "iPhone"))
    XCTAssertFalse(alice.manager.canBecomeLinkedDevice)
  }

  /// The app was closed, or locked, in between.
  func testALinkUnderWayGoesOn() async throws {
    let alice = try await makeLinking()
    answer(.finishing, on: alice)
    let flow = LinkFlow(side: .new, session: alice.manager)
    flow.resume()
    XCTAssertEqual(flow.step, .finishing)
    XCTAssertEqual(alice.state.linkCalls, [], "the link is not replaced")

    alice.state.pendingLink = nil
    alice.state.linkedDevices = [
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "iPhone", linkedBy: Self.iPad,
        isThisDevice: true)
    ]
    let later = LinkFlow(side: .new, session: alice.manager)
    later.resume()
    XCTAssertEqual(later.step, .linked(name: "iPhone"))
  }

  /// The other device confirmed while the user was still being asked.
  func testCancelingTooLateLeavesTheDeviceLinked() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .new, session: alice.manager)
    flow.showOffer()
    answer(.finishing, on: alice)
    alice.state.linkedDevices = [
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "iPhone", linkedBy: Self.iPad,
        isThisDevice: true)
    ]
    XCTAssertFalse(flow.cancel())
    XCTAssertEqual(flow.step, .linked(name: "iPhone"))
  }

  /// The app was closed after this phone agreed, and the other may confirm.
  func testOpeningAndClosingAScreenLeavesAnAgreedLinkAlone() async throws {
    let alice = try await makeLinking()
    LinkFlow(side: .new, session: alice.manager).showOffer()
    answer(.finishing, on: alice)
    let untouched = LinkFlow(side: .existing, session: alice.manager)
    XCTAssertTrue(untouched.cancel())
    XCTAssertEqual(alice.state.pendingLink?.step, .finishing)

    let later = LinkFlow(side: .existing, session: alice.manager)
    later.goOn()
    XCTAssertEqual(later.step, .finishing)
  }

  func testTheOldDeviceIsDoneOnlyOnceARelayHasTheNotice() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .existing, session: alice.manager)
    flow.scan("new")
    answer(.confirm, on: alice)
    alice.state.linkedDevices = [
      LinkedDevice(device: Self.iPad, name: "iPad", linkedBy: nil, isThisDevice: false)
    ]
    answer(.finishing, on: alice)
    XCTAssertEqual(flow.step, .finishing)
    alice.state.pendingLink = nil
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(flow.step, .linked(name: "iPad"))
  }

  func testLeavingTheAppTakesTimeUntilTheOwnDevicesHaveTheirCopies() async throws {
    let alice = try await makeLinking()
    var running = 0
    alice.manager.sendingTime = SendingTime { _ in
      running += 1
      return { running -= 1 }
    }
    alice.manager.setAppActive(true)
    alice.manager.setAppActive(false)
    XCTAssertEqual(running, 0, "nothing waits")

    alice.state.hasCopiesToSend = true
    alice.manager.absorbEngineEvents()
    alice.manager.setAppActive(false)
    XCTAssertEqual(running, 1)
    alice.state.hasCopiesToSend = false
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(running, 0)

    alice.state.hasCopiesToSend = true
    alice.manager.setAppActive(false)
    alice.manager.setAppActive(true)
    XCTAssertEqual(running, 0, "the app is open again")
  }

  func testSendingTimeEndsWhenTheSystemSaysSo() {
    var expire: (@MainActor () -> Void)?
    var ended = 0
    let time = SendingTime { whenOver in
      expire = whenOver
      return { ended += 1 }
    }
    time.take()
    expire?()
    time.giveBack()
    XCTAssertEqual(ended, 1)

    time.take()
    time.giveBack()
    XCTAssertEqual(ended, 1, "iOS gave no more")
    time.renew()
    time.take()
    time.giveBack()
    XCTAssertEqual(ended, 2)
  }

  func testAFailedCancelIsNotHidden() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .new, session: alice.manager)
    flow.showOffer()
    answer(.finishing, on: alice)
    alice.state.readsLinkedDevices = false
    XCTAssertFalse(flow.cancel())
    XCTAssertEqual(flow.step, .finishing)
    XCTAssertEqual(flow.problem, .notCanceled)
  }

  func testALinkThatRanOutCanStartAgain() async throws {
    let alice = try await makeLinking()
    let flow = LinkFlow(side: .new, session: alice.manager)
    flow.scan("existing")
    XCTAssertEqual(flow.step, .connecting)
    alice.state.pendingLink = nil
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(flow.step, .ended)
    flow.cancel()
    XCTAssertEqual(flow.step, .ready)
    flow.showOffer()
    XCTAssertEqual(flow.step, .showOffer("new"))
  }

  func testAPhoneInUseIsNotOfferedToJoinAnother() async throws {
    let alice = try await makeLinking()
    _ = try await addPeer("Bob", to: alice)
    XCTAssertFalse(alice.manager.canBecomeLinkedDevice)
  }
}
