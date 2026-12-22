import XCTest

@testable import Pigeon

final class GroupInviteLinkTests: XCTestCase {
  func testTicketStaysInFragmentAndRoundTripsWithoutQueryParameters() throws {
    let ticket = Data((0..<256).map(UInt8.init))
    let url = try XCTUnwrap(GroupInviteLink.url(for: ticket))
    XCTAssertEqual(url.host, "pigeonwire.app")
    XCTAssertEqual(url.path, "/group")
    XCTAssertNil(URLComponents(url: url, resolvingAgainstBaseURL: false)?.query)
    XCTAssertEqual(GroupInviteLink.ticketBytes(from: url.absoluteString), ticket)
  }

  func testATicketAtTheCoreLimitRoundTripsAndALargerOneIsRefused() throws {
    let largest = Data(repeating: 0xa5, count: GroupInviteLink.maximumTicketBytes)
    let url = try XCTUnwrap(GroupInviteLink.url(for: largest))
    XCTAssertLessThanOrEqual(url.absoluteString.utf8.count, GroupInviteLink.maximumLinkBytes)
    XCTAssertEqual(GroupInviteLink.ticketBytes(from: url.absoluteString), largest)
    XCTAssertNil(GroupInviteLink.url(for: largest + Data([0])))
  }

  func testRejectsForeignHostsAndTicketInQuery() {
    let ticket = Data([1, 2, 3])
    let url = GroupInviteLink.url(for: ticket)!.absoluteString
    XCTAssertNil(
      GroupInviteLink.ticketBytes(
        from: url.replacingOccurrences(
          of: "pigeonwire.app", with: "attacker.example")))
    XCTAssertNil(GroupInviteLink.ticketBytes(from: "https://pigeonwire.app/group?ticket=AQID"))
    XCTAssertNil(GroupInviteLink.ticketBytes(from: "https://pigeonwire.app/group#ticket=AQID&x=1"))
    XCTAssertNil(GroupInviteLink.ticketBytes(from: "https://pigeonwire.app/group#ticket=%%%%"))
  }
}
