import CoreBluetooth

enum BluetoothConstants {
  static let service = CBUUID(string: "9E7B0001-8F2A-4C3D-9A1B-2E5F7C8D0A10")

  static let inbound = CBUUID(string: "9E7B0002-8F2A-4C3D-9A1B-2E5F7C8D0A10")

  static let outbound = CBUUID(string: "9E7B0003-8F2A-4C3D-9A1B-2E5F7C8D0A10")

  /// Per-fragment payload floor in bytes. It stays under the minimum BLE ATT
  /// payload so a fragment fits in one write or notification on any link.
  static let maxFragmentPayload = 150

  /// Per-fragment payload ceiling in bytes. The negotiated-MTU budget is clamped
  /// here so a fragment stays within one BLE notification PDU (iOS negotiates ATT
  /// MTUs up to about 517 bytes).
  static let maxFragmentPayloadCeiling = 503

  /// Bytes the `pigeon-mesh` fragmenter prepends to every fragment payload
  /// (`version‖messageID‖index‖count`). Mirrors `HEADER_SIZE` in
  /// `pigeon-mesh/src/fragment.rs` — a stable, versioned wire constant — and is
  /// subtracted from a link's negotiated value length to get the usable payload.
  static let fragmentHeaderSize = 7
}
