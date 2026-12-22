// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// What a chat carries besides plain texts, between two SDK clients over the
/// harness relay. Skipped without it, as `LiveRelayTests` is.
final class LiveContentTests: XCTestCase {
  func testRepliesReactionsAndNoticesReachTheContactTyped() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let ada = try Host(name: "Ada", home: home, relays: [relay], relayCA: relayCA)
    let bob = try Host(name: "Bob", home: home, relays: [relay], relayCA: relayCA)
    _ = try ada.client.addContact(card: bob.client.cardQrPayload(), mutual: true)
    _ = try bob.client.addContact(card: ada.client.cardQrPayload(), mutual: true)
    try await ada.goOnline()
    try await bob.goOnline()
    let client = ada.client
    let bobId = bob.memberId

    let preview = LinkPreview(
      url: "https://pigeon.example/docs", title: "Pigeon docs", siteName: "Pigeon", description: "")
    // --8<-- [start:content]
    let replyId = try client.sendMessage(
      memberId: bobId, text: "read https://pigeon.example/docs",
      linkPreview: preview, replyQuote: "where are the docs?")
    _ = try client.sendReaction(memberId: bobId, messageId: replyId, reaction: "🕊️")
    _ = try client.setEphemeral(memberId: bobId, enabled: true)
    let noticeId = try client.sendScreenshotNotice(memberId: bobId)
    // --8<-- [end:content]

    try await bob.expect("the reply") { body in
      guard case .message(_, let id, _, _, _, let quote, let shown, _) = body else { return false }
      return id == replyId && quote == "where are the docs?" && shown == preview
    }
    try await bob.expect("the reaction") { body in
      guard case .reaction(_, let id, let reaction) = body else { return false }
      return id == replyId && reaction == "🕊️"
    }
    try await bob.expect("the ephemeral chat") { body in
      if case .ephemeralChanged(_, let enabled) = body { return enabled }
      return false
    }
    try await bob.expect("the screenshot notice") { body in
      if case .screenshotNotice(_, let id) = body { return id == noticeId }
      return false
    }
  }
}
