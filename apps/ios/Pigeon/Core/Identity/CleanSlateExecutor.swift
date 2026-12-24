import CryptoKit
import Darwin
import Foundation

enum CleanSlateError: Error {
  case wipeFailed
  case identityRotationFailed(any Error)
  case vaultRotationFailed(cause: (any Error)? = nil)
  case recoveryStateFailed(cause: (any Error)? = nil)
  case serviceRestartFailed(cause: (any Error)? = nil)
  case notDeletedFromICloud
}

/// What a Clean Slate erases.
enum CleanSlateScope {
  case phone
  case phoneAndICloud
}

enum CleanSlateExecutor {
  static func run(
    wipe: () -> Bool,
    rotateIdentity: () throws -> Void,
    rotateVault: () throws -> Void
  ) throws {
    guard wipe() else { throw CleanSlateError.wipeFailed }
    do {
      try rotateIdentity()
    } catch {
      throw CleanSlateError.identityRotationFailed(error)
    }
    do {
      try rotateVault()
    } catch {
      throw CleanSlateError.vaultRotationFailed(cause: error)
    }
  }
}

/// Durable intent for an authenticated Clean Slate operation. It is set before
/// the first deletion and cleared only after data and both trust roots rotate.
/// A crash therefore resumes the reset instead of starting an ambiguous graph.
struct CleanSlateRecovery {
  private static let pendingMarker = Data("pending-v1".utf8)
  private static let cleanupMarker = Data("cleanup-v1".utf8)
  private static let identityStageAccount = "clean-slate.identity.target"
  private static let vaultStageAccount = "clean-slate.vault.target"

  private let url: URL?
  private let identityStage: any KeyStore
  private let vaultStage: any KeyStore

  init() {
    let base = try? FileManager.default.url(
      for: .applicationSupportDirectory,
      in: .userDomainMask,
      appropriateFor: nil,
      create: true)
    self.url = base?.appendingPathComponent("pigeon.clean-slate")
    self.identityStage = KeychainStore(account: Self.identityStageAccount)
    self.vaultStage = KeychainStore(account: Self.vaultStageAccount)
  }

  init(url: URL, identityStage: any KeyStore, vaultStage: any KeyStore) {
    self.url = url
    self.identityStage = identityStage
    self.vaultStage = vaultStage
  }

  var isPending: Bool {
    guard let url else { return false }
    return FileManager.default.fileExists(atPath: url.path)
  }

  func begin() throws {
    if isPending {
      guard try markerData() == Self.pendingMarker else {
        throw CleanSlateError.recoveryStateFailed()
      }
      _ = try targets()
      return
    }
    guard let url else { throw CleanSlateError.recoveryStateFailed() }
    try identityStage.delete()
    try vaultStage.delete()
    try identityStage.set(Self.randomKey(), accessibility: .whenUnlocked)
    try vaultStage.set(Self.randomKey(), accessibility: .whenUnlocked)
    do {
      try Self.pendingMarker.write(
        to: url,
        options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      try Self.synchronize(url)
    } catch {
      try? identityStage.delete()
      try? vaultStage.delete()
      throw CleanSlateError.recoveryStateFailed(cause: error)
    }
  }

  func finish() throws {
    guard let url else { throw CleanSlateError.recoveryStateFailed() }
    try Self.cleanupMarker.write(
      to: url,
      options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    try Self.synchronize(url)
    _ = try finishCleanupIfNeeded()
  }

  /// Completes only the post-promotion secret cleanup. A durable cleanup marker
  /// lets a retry remove staging items without rotating either trust root again.
  @discardableResult
  func finishCleanupIfNeeded() throws -> Bool {
    guard isPending, try markerData() == Self.cleanupMarker else { return false }
    try identityStage.delete()
    try vaultStage.delete()
    guard try identityStage.get() == nil, try vaultStage.get() == nil else {
      throw CleanSlateError.recoveryStateFailed()
    }
    guard let url else { throw CleanSlateError.recoveryStateFailed() }
    try FileManager.default.removeItem(at: url)
    try Self.synchronizeDirectory(url.deletingLastPathComponent())
    return true
  }

  func targets() throws -> (identitySeed: Data, vaultKey: Data) {
    guard let identitySeed = try identityStage.get(), identitySeed.count == 32,
      let vaultKey = try vaultStage.get(), vaultKey.count == 32
    else { throw CleanSlateError.recoveryStateFailed() }
    return (identitySeed, vaultKey)
  }

  private static func randomKey() -> Data {
    SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
  }

  private func markerData() throws -> Data {
    guard let url else { throw CleanSlateError.recoveryStateFailed() }
    return try Data(contentsOf: url)
  }

  private static func synchronize(_ url: URL) throws {
    let handle = try FileHandle(forWritingTo: url)
    try handle.synchronize()
    try handle.close()
    try synchronizeDirectory(url.deletingLastPathComponent())
  }

  private static func synchronizeDirectory(_ url: URL) throws {
    let descriptor = open(url.path, O_RDONLY)
    guard descriptor >= 0 else { throw CleanSlateError.recoveryStateFailed() }
    defer { close(descriptor) }
    guard fsync(descriptor) == 0 else { throw CleanSlateError.recoveryStateFailed() }
  }
}
