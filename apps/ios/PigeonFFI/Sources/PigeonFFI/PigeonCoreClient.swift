import Foundation
import PigeonClientSDK
import SwiftProtobuf

/// The core that versions before 2.6 drove themselves. The app opens it once
/// more, to tell contacts what only it can still say, before the import ends it.
public typealias PigeonCoreClient = FfiClient

/// pigeon-core's `PROTOCOL_VERSION`.
let pigeonCoreProtocolVersion: UInt32 = 2

extension FfiClient {
  /// Queues the message that tells a contact this chat is on relays, and no
  /// longer on Bluetooth or local Wi-Fi.
  public func tellChatUsesRelays(memberID: Data, applicationID: String) throws {
    var command = Pigeon_Wire_V1_ClientCommand()
    command.commandID = "send-direct:\(applicationID.lowercased())"
    command.sendDirectApplication.recipientMemberID = memberID
    command.sendDirectApplication.application.applicationID = applicationID
    command.sendDirectApplication.application.transportState.mode = .relay
    _ = try execute(command)
  }

  func state() throws -> Pigeon_Wire_V1_ClientSnapshot {
    try Pigeon_Wire_V1_ClientSnapshot(serializedBytes: snapshot())
  }

  func execute(_ command: Pigeon_Wire_V1_ClientCommand) throws -> Pigeon_Wire_V1_ClientOutput {
    var command = command
    command.version = pigeonCoreProtocolVersion
    return try Pigeon_Wire_V1_ClientOutput(
      serializedBytes: execute(command: command.serializedData()))
  }
}
