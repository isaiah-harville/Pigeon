import Foundation
import PigeonClientSDK

extension MeshPacket {
  /// Decodes a packet from wire bytes, throwing on malformed input.
  public init(decoding data: Data) throws { self = try decodeMeshPacket(data: data) }
  public func encoded() -> Data { encodeMeshPacket(packet: self) }
}

extension SessionEnvelope {
  public init(decoding data: Data) throws { self = try decodeSessionEnvelope(data: data) }
  public func encoded() -> Data { encodeSessionEnvelope(envelope: self) }

  /// The envelope's tag. The binding names this field `kind`; the app reads
  /// `type`, so expose both spellings.
  public var type: EnvelopeType { kind }

  /// The sender field every client writes: `pigeon_mesh`'s
  /// `envelope::ANONYMOUS_SENDER`. The header travels in the clear, so a
  /// sender there would tell a relay who wrote to whom.
  public static let anonymousSender = Data(count: 32)

  /// An envelope with the anonymous sender, the only kind a client sends.
  public static func anonymous(type: EnvelopeType, recipient: Data, payload: Data)
    -> SessionEnvelope
  {
    SessionEnvelope(kind: type, sender: anonymousSender, recipient: recipient, payload: payload)
  }
}
