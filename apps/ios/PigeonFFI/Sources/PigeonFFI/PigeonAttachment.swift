import Foundation
import PigeonClientSDK
import SwiftProtobuf

/// An attachment pointer as it rides in a message. The core validated it
/// where it entered, so the fields are well formed; the name, type,
/// dimensions, and thumbnail are still the sender's claims.
public struct PigeonAttachmentPointer: Equatable, Sendable {
  /// The encoded `AttachmentPointer`, which `PigeonAttachmentOpener` reads.
  public let encoded: Data
  public let relayURL: String
  public let chunkLocators: [Data]
  public let size: UInt64
  public let mediaType: String
  public let fileName: String?
  public let width: UInt32
  public let height: UInt32
  public let durationMilliseconds: UInt32
  public let thumbnail: Data

  let proto: Pigeon_Wire_V1_AttachmentPointer

  public init(encoded: Data) throws {
    self.init(proto: try Pigeon_Wire_V1_AttachmentPointer(serializedBytes: encoded))
  }

  init(proto: Pigeon_Wire_V1_AttachmentPointer) {
    self.proto = proto
    encoded = (try? proto.serializedData()) ?? Data()
    relayURL = proto.relayURL
    chunkLocators = proto.chunkLocators
    size = proto.size
    mediaType = proto.mediaType
    fileName = proto.fileName.nilIfEmpty
    width = proto.width
    height = proto.height
    durationMilliseconds = proto.durationMs
    thumbnail = proto.thumbnail
  }
}

public typealias PigeonAttachmentSealer = FfiAttachmentSealer
public typealias PigeonAttachmentOpener = FfiAttachmentOpener

extension FfiClient {
  /// Signs a `put_group` for the blob named `locator` with this member's
  /// group capability. Key access and the transcript stay in Rust.
  public func groupBlobPutAuthorization(
    groupID: Data, locator: Data, readers: UInt32
  ) throws -> BlobPutAuthorizationView {
    try signGroupBlobPut(groupId: groupID, locator: locator, readers: readers)
  }
}
