import Foundation

extension MeshPacket {
  /// Decodes a packet from wire bytes, throwing on malformed input.
  public init(decoding data: Data) throws { self = try decodeMeshPacket(data: data) }
  public func encoded() -> Data { encodeMeshPacket(packet: self) }
  /// The packet to relay (one fewer hop), or `nil` at the hop limit.
  public func relayed() -> MeshPacket? { relayMeshPacket(packet: self) }
  /// A fresh random 16-byte packet id.
  public static func randomID() -> Data { meshPacketRandomId() }
}

extension Fragment {
  public init(decoding data: Data) throws { self = try decodeFragment(data: data) }
  public func encoded() -> Data { encodeFragment(fragment: self) }
}

extension SessionEnvelope {
  public init(decoding data: Data) throws { self = try decodeSessionEnvelope(data: data) }
  public func encoded() -> Data { encodeSessionEnvelope(envelope: self) }

  /// The envelope's tag. The binding names this field `kind`; the app reads
  /// `type`, so expose both spellings.
  public var type: EnvelopeType { kind }

  /// The sender field every client writes: `pigeon_mesh`'s
  /// `envelope::ANONYMOUS_SENDER`. The header travels in the clear, so a
  /// sender there would tell a relay or a nearby device who wrote to whom.
  public static let anonymousSender = Data(count: 32)

  /// An envelope with the anonymous sender, the only kind a client sends.
  public static func anonymous(type: EnvelopeType, recipient: Data, payload: Data)
    -> SessionEnvelope
  {
    SessionEnvelope(kind: type, sender: anonymousSender, recipient: recipient, payload: payload)
  }
}

extension MeshRouter {
  public func originate(_ payload: Data) -> MeshPacket { originate(payload: payload) }
  public func ingest(_ packet: MeshPacket) -> Reception { ingest(packet: packet) }
}

extension Fragmenter {
  /// Fragments `message` into pieces of at most `maxPayloadPerFragment` bytes
  /// (the negotiated usable MTU minus the fragment header).
  public func fragment(_ message: Data, maxPayloadPerFragment: Int) throws -> [Fragment] {
    try fragment(message: message, maxPayloadPerFragment: UInt32(maxPayloadPerFragment))
  }
}

extension Reassembler {
  /// Feeds one fragment from the link `source` in; returns the whole message
  /// once it completes.
  public func ingest(_ fragment: Fragment, from source: UUID) throws -> Data? {
    try ingest(source: source.uuidString, fragment: fragment)
  }

  public func drop(_ source: UUID) { dropSource(source: source.uuidString) }
}
