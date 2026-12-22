import Foundation
import PigeonClientSDK
import PigeonFFI

nonisolated enum AttachmentTransferError: Error, Equatable {
  /// No relay stored every chunk, or the network failed.
  case uploadFailed
  /// The relay could not be reached or broke the protocol.
  case fetchFailed
  /// A blob did not match its locator or did not open.
  case verificationFailed
  /// The relay no longer has a blob.
  case missing
  /// Fetched and verified, but sealing it to disk failed.
  case saveFailed
}

/// Signs a `put_group` for a locator with this member's group capability.
typealias BlobPutAuthorizer = @MainActor @Sendable (Data) throws -> BlobPutAuthorizationView

/// Where an upload's blobs go.
nonisolated enum AttachmentUploadScope: Sendable {
  /// A contact's mailbox, on the first of their card relays that stores
  /// every chunk.
  case mailbox(recipient: Data, relays: [String])
  /// The group relay, each put signed with this member's capability.
  case group(relayURL: String, readers: UInt32, authorize: BlobPutAuthorizer)

  var relays: [String] {
    switch self {
    case .mailbox(_, let relays): relays
    case .group(let relayURL, _, _): [relayURL]
    }
  }
}

/// An attachment whose chunks are all stored on `relayURL`. The sealer
/// builds its pointer, so the thumbnail can still shrink to fit a message.
nonisolated struct UploadedAttachment: @unchecked Sendable {
  let sealer: PigeonAttachmentSealer
  let relayURL: String
}

/// Moves attachments between the media store and relays over blob protocol
/// 1, a chunk at a time.
nonisolated struct AttachmentTransfer: Sendable {
  let store: MediaStore
  let session: URLSession
  let progress: @Sendable (Double) -> Void

  /// Seals attachment `id` and stores every chunk on the first relay in
  /// `scope` that takes them all.
  func upload(id: String, scope: AttachmentUploadScope) async throws -> UploadedAttachment {
    guard let size = try? store.info(id).size,
      let sealer = try? PigeonAttachmentSealer(size: size)
    else { throw AttachmentTransferError.uploadFailed }
    for relayURL in scope.relays {
      try Task.checkCancellation()
      let link: BlobRelayLink
      do {
        link = try await BlobRelayLink.open(relayURL: relayURL, session: session)
      } catch {
        continue
      }
      defer { link.close() }
      if (try? await storeChunks(id, sealer: sealer, over: link, scope: scope)) == true {
        return UploadedAttachment(sealer: sealer, relayURL: relayURL)
      }
    }
    throw AttachmentTransferError.uploadFailed
  }

  /// Whether the relay stored every chunk. A refusal means another relay may
  /// take the attachment; a broken connection throws.
  private func storeChunks(
    _ id: String, sealer: PigeonAttachmentSealer, over link: BlobRelayLink,
    scope: AttachmentUploadScope
  ) async throws -> Bool {
    let count = sealer.chunkCount()
    for index in 0..<count {
      try Task.checkCancellation()
      let chunk = try sealer.seal(index: index, plaintext: try store.segment(id, index: Int(index)))
      let outcome: BlobRelayLink.PutOutcome
      switch scope {
      case .mailbox(let recipient, _):
        outcome = try await link.putMailbox(
          locator: chunk.locator, recipient: recipient, blob: chunk.blob)
      case .group(_, let readers, let authorize):
        let authorization = try await authorize(chunk.locator)
        outcome = try await link.putGroup(
          locator: chunk.locator, authorization: authorization, readers: readers,
          blob: chunk.blob)
      }
      guard outcome == .stored else { return false }
      progress(Double(index + 1) / Double(count))
    }
    return true
  }

  /// Fetches, verifies, and opens `pointer`'s blobs into a temporary file,
  /// then seals it into the media store as `id`. A partial file is never
  /// kept.
  func download(pointer: PigeonAttachmentPointer, id: String) async throws {
    guard let opener = try? PigeonAttachmentOpener(pointer: pointer.encoded) else {
      throw AttachmentTransferError.verificationFailed
    }
    let workspace = try Self.temporaryWorkspace()
    defer { try? FileManager.default.removeItem(at: workspace) }
    let plaintext = workspace.appendingPathComponent("incoming")
    guard
      FileManager.default.createFile(
        atPath: plaintext.path, contents: nil,
        attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]),
      let output = try? FileHandle(forWritingTo: plaintext)
    else { throw AttachmentTransferError.saveFailed }
    defer { try? output.close() }
    guard let link = try? await BlobRelayLink.open(relayURL: pointer.relayURL, session: session)
    else { throw AttachmentTransferError.fetchFailed }
    defer { link.close() }
    let locators = opener.locators()
    for (index, locator) in locators.enumerated() {
      try Task.checkCancellation()
      let chunk = try await fetchChunk(locator, index: index, over: link, opener: opener)
      guard (try? output.write(contentsOf: chunk)) != nil else {
        throw AttachmentTransferError.saveFailed
      }
      progress(Double(index + 1) / Double(locators.count))
    }
    do {
      try output.synchronize()
      try store.save(id, from: plaintext)
    } catch {
      throw AttachmentTransferError.saveFailed
    }
  }

  private func fetchChunk(
    _ locator: Data, index: Int, over link: BlobRelayLink, opener: PigeonAttachmentOpener
  ) async throws -> Data {
    let blob: Data?
    do {
      blob = try await link.get(locator: locator)
    } catch {
      throw AttachmentTransferError.fetchFailed
    }
    guard let blob else { throw AttachmentTransferError.missing }
    guard let chunk = try? opener.open(index: UInt32(index), blob: blob) else {
      throw AttachmentTransferError.verificationFailed
    }
    return chunk
  }

  private static func temporaryWorkspace() throws -> URL {
    let url = MediaPreparer.temporaryDirectories[1]
      .appendingPathComponent(UUID().uuidString, isDirectory: true)
    do {
      try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    } catch {
      throw AttachmentTransferError.saveFailed
    }
    return url
  }
}
