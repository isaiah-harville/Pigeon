import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class PairwiseRelayRoutingTests: XCTestCase {
  private let coreRelay = URL(string: "wss://first.relay.example/ws")!
  private let secondRelay = URL(string: "wss://second.relay.example/ws")!
  private let otherRelay = URL(string: "wss://other.relay.example/ws")!
  private let mailbox = Data(repeating: 7, count: 32)
  private let alice = Data(repeating: 1, count: 48)
  private let mallory = Data(repeating: 2, count: 48)
  private let carol = Data(repeating: 3, count: 48)

  func testAnItemGoesToEveryRelayOnTheContactsCard() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(items: [item("hello")], contacts: [opened(alice, mailbox: mailbox)]),
      cardRelays: relays([alice: [coreRelay, secondRelay]]))

    XCTAssertEqual(deposits[coreRelay]?.map(\.id), ["hello"])
    XCTAssertEqual(deposits[secondRelay]?.map(\.id), ["hello"])
    XCTAssertEqual(deposits.count, 2)
  }

  func testACardThatOnlyClaimsAnOpenedContactsMailboxDoesNotRedirectMail() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(
        items: [item("hello")],
        contacts: [unopened(mallory, mailbox: mailbox), opened(alice, mailbox: mailbox)]),
      cardRelays: relays([alice: [coreRelay, secondRelay], mallory: [otherRelay]]))

    XCTAssertEqual(Set(deposits.keys), [coreRelay, secondRelay])
  }

  func testTwoUnopenedCardsClaimingOneMailboxKeepTheRelayTheCoreNamed() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(
        items: [item("hello")],
        contacts: [unopened(carol, mailbox: mailbox), unopened(mallory, mailbox: mailbox)]),
      cardRelays: relays([carol: [secondRelay], mallory: [otherRelay]]))

    XCTAssertEqual(Array(deposits.keys), [coreRelay])
  }

  func testAnUnopenedCardRoutesItsOwnFirstContactToEveryRelayOnIt() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(items: [item("key-package")], contacts: [unopened(carol, mailbox: mailbox)]),
      cardRelays: relays([carol: [coreRelay, secondRelay]]))

    XCTAssertEqual(Set(deposits.keys), [coreRelay, secondRelay])
  }

  func testAnItemForAnUnknownMailboxKeepsTheRelayTheCoreNamed() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(items: [item("hello")], contacts: []), cardRelays: relays([:]))

    XCTAssertEqual(deposits[coreRelay]?.map(\.id), ["hello"])
    XCTAssertEqual(deposits.count, 1)
  }

  func testLocalOnlyItemsAndInvalidRelaysNeverReachARelay() {
    let local = PigeonCoreOutboundItem(
      id: "local", kind: .pairwise, relayURL: coreRelay.absoluteString,
      destination: mailbox, payload: Data([1]), localOnly: true)
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot(items: [local, item("hello")], contacts: [opened(alice, mailbox: mailbox)]),
      cardRelays: relays([alice: [URL(string: "https://not.a.relay/ws")!, secondRelay]]))

    XCTAssertEqual(deposits, [secondRelay: [effect("hello")]])
  }

  func testALateReceiptFromASecondRelayForAStoredItemIsSettled() {
    let now = ContinuousClock.now
    var first = PairwiseRelayDeliveryQueue()
    var second = PairwiseRelayDeliveryQueue()
    first.reconcile([effect("hello")])
    second.reconcile([effect("hello")])
    _ = first.next(now: now)
    _ = second.next(now: now)

    XCTAssertEqual(first.inFlightID(requestID: "hello"), "hello")
    first.confirm(id: "hello")
    second.reconcile([])

    XCTAssertNil(second.inFlightID(requestID: "hello"))
    XCTAssertTrue(second.hasSettled(requestID: "hello"))
    XCTAssertTrue(first.hasSettled(requestID: "hello"))
    XCTAssertNil(second.next(now: now), "the stored item is not deposited again")
    XCTAssertFalse(second.hasSettled(requestID: "never-sent"))
  }

  private func snapshot(
    items: [PigeonCoreOutboundItem], contacts: [PigeonPairwiseContactState]
  ) -> PigeonCoreSnapshot {
    PigeonCoreSnapshot(
      checkpointGeneration: 1, groups: [], pendingOutbound: items, pairwiseContacts: contacts)
  }

  private func item(_ id: String) -> PigeonCoreOutboundItem {
    PigeonCoreOutboundItem(
      id: id, kind: .pairwise, relayURL: coreRelay.absoluteString, destination: mailbox,
      payload: Data([1]))
  }

  private func effect(_ id: String) -> PairwiseRelayEffect {
    PairwiseRelayEffect(id: id, recipient: mailbox, payload: Data([1]))
  }

  private func opened(_ member: Data, mailbox: Data) -> PigeonPairwiseContactState {
    contact(member, identity: Data(repeating: 9, count: 1_952), mailbox: mailbox)
  }

  private func unopened(_ member: Data, mailbox: Data) -> PigeonPairwiseContactState {
    contact(member, identity: Data(), mailbox: mailbox)
  }

  private func contact(_ member: Data, identity: Data, mailbox: Data)
    -> PigeonPairwiseContactState
  {
    PigeonPairwiseContactState(
      identity: identity, memberID: member, relationship: .contact,
      introductionReceived: false, introductionSent: false, established: !identity.isEmpty,
      mailboxAddress: mailbox)
  }

  private func relays(_ byMember: [Data: [URL]]) -> (Data) -> [URL] {
    { byMember[$0] ?? [] }
  }
}
