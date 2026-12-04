import Foundation

extension Data {
  nonisolated var hexEncoded: String {
    map { String(format: "%02x", $0) }.joined()
  }
}
