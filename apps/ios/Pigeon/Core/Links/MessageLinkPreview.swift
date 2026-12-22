import Foundation

/// A preview of a link in a message's text, built by the sender and carried
/// inside the encrypted message. A receiver shows it as sent and never
/// fetches the link (ADR 0013).
nonisolated struct MessageLinkPreview: Equatable, Sendable, Codable {
  let url: String
  let title: String
  let siteName: String
  let description: String
  /// The index of the image attachment, in the same message, that holds the
  /// preview's image.
  let imageAttachmentIndex: UInt32?
}
