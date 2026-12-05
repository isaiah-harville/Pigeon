import Foundation

/// A preview of a link in a message's text, built by the sender and carried
/// inside the encrypted message. A receiver shows it as sent and never
/// fetches the link (ADR 0013).
public struct PigeonLinkPreview: Equatable, Sendable, Codable {
  public let url: String
  public let title: String
  public let siteName: String
  public let description: String
  /// The index of the image attachment, in the same message, that holds the
  /// preview's image.
  public let imageAttachmentIndex: UInt32?

  public init(
    url: String, title: String, siteName: String, description: String,
    imageAttachmentIndex: UInt32?
  ) {
    self.url = url
    self.title = title
    self.siteName = siteName
    self.description = description
    self.imageAttachmentIndex = imageAttachmentIndex
  }

  init(proto: Pigeon_Wire_V1_LinkPreview) {
    self.init(
      url: proto.url, title: proto.title, siteName: proto.siteName,
      description: proto.description_p,
      imageAttachmentIndex: proto.hasImageAttachmentIndex ? proto.imageAttachmentIndex : nil)
  }

  var proto: Pigeon_Wire_V1_LinkPreview {
    var preview = Pigeon_Wire_V1_LinkPreview()
    preview.url = url
    preview.title = title
    preview.siteName = siteName
    preview.description_p = description
    if let imageAttachmentIndex { preview.imageAttachmentIndex = imageAttachmentIndex }
    return preview
  }
}
