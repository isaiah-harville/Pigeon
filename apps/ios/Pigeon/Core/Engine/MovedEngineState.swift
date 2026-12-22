import Foundation

/// The engine another phone exported, sealed beside the store until the first
/// unlock on this one turns it into a vault.
nonisolated struct MovedEngineState: Codable {
  static let companionSuffix = ".moved"

  let state: Data
}
