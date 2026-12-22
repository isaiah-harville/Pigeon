import Foundation

/// Links travel through channels that mangle `+`, `/`, and `=`, so they carry
/// unpadded base64url.
nonisolated extension Data {
  var base64URLEncoded: String {
    base64EncodedString()
      .replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  /// Also decodes standard base64, which contains neither `-` nor `_`.
  init?(base64URLEncoded encoded: String) {
    var standard =
      encoded
      .replacingOccurrences(of: "-", with: "+")
      .replacingOccurrences(of: "_", with: "/")
    let remainder = standard.count % 4
    if remainder > 0 { standard += String(repeating: "=", count: 4 - remainder) }
    self.init(base64Encoded: standard)
  }
}
