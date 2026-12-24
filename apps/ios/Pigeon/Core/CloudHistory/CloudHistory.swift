import Foundation
import PigeonClientSDK

/// Keeps the user's sealed history in step with their other devices, once they
/// turn it on. It works beside messaging: whatever goes wrong here is shown in
/// Devices and history, and chats go on.
@MainActor
@Observable
final class CloudHistory {
  nonisolated struct Settings: Codable, Equatable {
    enum Mode: String, Codable {
      case off
      case on
      /// The user asked to delete the copy, and it may not all be gone yet.
      case deleting
    }

    var mode = Mode.off
    var lastSynced: Date?
    var mayHoldCopy = false
    /// Another device may have emptied iCloud while this phone did not sync.
    var sendsAllAgain = false
    /// Other devices may hold what this phone sent, and take in its deletions.
    var wasOn = false
    var asksForOldMessages = false
    /// When the user removed a device that still has the key.
    var needsNewKeySince: Date?

    mutating func become(_ mode: Mode, mayHoldCopy: Bool) {
      if mode == .off { sendsAllAgain = true }
      if mode == .on { wasOn = true }
      (self.mode, self.mayHoldCopy, lastSynced) = (mode, mayHoldCopy, nil)
    }
  }

  /// What the user should read, or decide.
  enum Problem: Equatable {
    case signedOut
    case waitingForKeys
    case full
    case otherAccount
    /// The copy to delete is not in the account this phone is signed in to.
    case copyInOtherAccount
    case connectionsOff
    case erased
    case notDeletedYet
    case settingNotRead
    case settingNotSaved
    /// Messages still sync, but the phone has no room to copy its files.
    case phoneFull
    case failed
  }

  nonisolated static let settingsSuffix = ".cloud-history"

  private(set) var settings = Settings()
  private(set) var isSyncing = false
  var problem: Problem?
  var recovery: RecoveryStatus?
  /// Nil when no file is waiting.
  var files: FileProgress?
  /// Files that this phone cannot read, or that history no longer lists.
  var skippedFiles: Set<String> = []

  @ObservationIgnored let cloud: HistoryCloud
  @ObservationIgnored var freeBytes = CloudHistory.freeBytesOnPhone
  @ObservationIgnored private(set) var client: MessagingClient?
  @ObservationIgnored private(set) weak var session: SessionManager?
  @ObservationIgnored private var file: EncryptedStore?
  @ObservationIgnored private(set) var gate: HistoryGate?
  @ObservationIgnored private let quiet: Duration
  @ObservationIgnored private var isAskedAgain = false
  @ObservationIgnored private var isDeleting = false
  @ObservationIgnored private var isWatching = false
  @ObservationIgnored private var failures = 0
  /// A sync that stopped early may have brought messages without saying so.
  @ObservationIgnored private var mayHoldUnshown = false
  @ObservationIgnored private var changes: Task<Void, Never>?
  @ObservationIgnored private var retry: Task<Void, Never>?
  @ObservationIgnored private var accountChanges: Task<Void, Never>?

  /// `quiet` is how long to collect changes before they are sent together.
  init(_ cloud: HistoryCloud, quiet: Duration) {
    self.cloud = cloud
    self.quiet = quiet
  }

  var mode: Settings.Mode { settings.mode }
  private var mayConnect: Bool { session?.mayConnect == true }

  /// Reads what the user chose. A setting that does not open counts as off.
  func load(beside store: EncryptedStore) {
    let file = store.companion(suffix: Self.settingsSuffix)
    self.file = file
    do {
      settings = try file.load(Settings.self) ?? Settings()
      problem = nil
    } catch {
      settings = Settings(mayHoldCopy: true, sendsAllAgain: true, wasOn: true)
      problem = .settingNotRead
    }
  }

  func start(_ engine: any MessagingClientProtocol, in session: SessionManager) {
    self.session = session
    client = engine as? MessagingClient
    followRecovery()
    accountChanges = Task { [weak self] in
      let changes = NotificationCenter.default.notifications(named: HistoryCloud.accountChanged)
      for await _ in changes { self?.resume() }
    }
    resume()
  }

  func stop() {
    for task in [changes, retry, accountChanges] { task?.cancel() }
    (changes, retry, accountChanges) = (nil, nil, nil)
    closeGate()
    client = nil
    isWatching = false
  }

  /// Goes on after the app opened, came to the front, or may connect again.
  func resume() {
    guard mayConnect else {
      closeGate()
      if mode != .off { problem = .connectionsOff }
      return
    }
    if problem == .connectionsOff { problem = nil }
    switch mode {
    case .off: return
    case .on: Task { await sync() }
    case .deleting: Task { await finishDeleting() }
    }
  }

  /// Sends what the chats say now, once they are quiet for a moment.
  func chatsChanged() {
    guard mode == .on, changes == nil, client != nil else { return }
    changes = Task { [weak self, quiet] in
      guard (try? await Task.sleep(for: quiet)) != nil else { return }
      self?.changes = nil
      await self?.sync()
    }
  }

  /// Whether a silent push was about history. iOS ends an app that takes longer
  /// than 30 seconds to answer, so a long sync goes on after the answer.
  func received(_ push: [AnyHashable: Any]) async -> Bool {
    guard cloud.isChange(push) else { return false }
    Task { await sync() }
    let deadline = ContinuousClock.now + .seconds(20)
    repeat {
      guard (try? await Task.sleep(for: .milliseconds(50))) != nil else { return true }
    } while isSyncing && ContinuousClock.now < deadline
    return true
  }
}

extension CloudHistory {
  func turnOn() async {
    guard save({ $0.become(.on, mayHoldCopy: true) }) else { return }
    problem = nil
    await sync()
  }

  /// Leaves the copy in iCloud for the user's other devices.
  func stopSyncing() {
    let mayHoldCopy = settings.mayHoldCopy && problem != .erased
    guard save({ $0.become(.off, mayHoldCopy: mayHoldCopy) }) else { return }
    problem = nil
    files = nil
    recovery = nil
    leaveCloud()
  }

  /// Deletes the copy for all of the user's devices. The wish is on disk first,
  /// so a deletion that was cut short goes on at the next launch.
  func deleteCopy() async {
    guard save({ $0.mode = .deleting }) else { return }
    problem = nil
    closeGate()
    await finishDeleting()
  }

  /// The user agreed to upload to another Apple Account, or once more.
  func uploadAgain() async {
    guard mode == .on, let client = connected() else { return }
    do {
      try await startAgain(client)
      problem = nil
    } catch {
      problem = .failed
      return
    }
    await sync()
  }

  /// The engine sends everything again by itself after it emptied iCloud.
  private func copyIsGone(_ settings: inout Settings) {
    settings.become(.off, mayHoldCopy: false)
    settings.sendsAllAgain = false
  }

  private func startAgain(_ client: MessagingClient) async throws {
    try await client.restartHistoryStore()
    guard !settings.sendsAllAgain || save({ $0.sendsAllAgain = false }) else {
      throw HistoryError.saveFailed
    }
  }

  /// Takes in what other devices wrote and sends what this phone has. It does
  /// not end with the task that asked for it.
  func sync() async {
    await Task {
      isAskedAgain = true
      guard !isSyncing else { return }
      isSyncing = true
      defer { isSyncing = false }
      while isAskedAgain, mode == .on, let client = connected() {
        isAskedAgain = false
        guard await exchange(with: client) || isAskedAgain else { return }
      }
    }.value
  }

  /// Whether this phone and iCloud hold the same now.
  private func exchange(with client: MessagingClient) async -> Bool {
    do {
      try await changeKey(of: client)
      repeat {
        guard try await exchangeEntries(with: client) else { return false }
        await watch()
      } while try await keepSomeFiles(with: client)
      if settings.sendsAllAgain, isSyncing(with: client) {
        try await startAgain(client)
        isAskedAgain = true
      }
      return true
    } catch MessagingError.Closed {
      return false
    } catch {
      mayHoldUnshown = true
      problem = .failed
      tryLater()
      return false
    }
  }

  /// Nothing is sent before it, because the removed device could open that. A
  /// store that refuses a new key refuses entries too, and the sync says why.
  private func changeKey(of client: MessagingClient) async throws {
    while let since = settings.needsNewKeySince {
      do {
        try await client.rotateHistoryKey()
      } catch MessagingError.Refused {
        return
      }
      let isMet = settings.needsNewKeySince == since
      guard !isMet || save({ $0.needsNewKeySince = nil }) else { return }
    }
  }

  /// A removed device must not open what the user writes from here on, also if
  /// iCloud history is off or can't be reached now. Another device may have
  /// turned it on, and this one would use the same key. False if the note was
  /// not saved.
  func needsNewKey() -> Bool {
    save { $0.needsNewKeySince = Date() }
  }

  private func exchangeEntries(with client: MessagingClient) async throws -> Bool {
    var done: HistorySync
    repeat {
      done = try await client.syncHistory()
      try await show(done)
      guard isSyncing(with: client) else { return false }
    } while done.more
    return settle(done.state)
  }

  private func show(_ done: HistorySync) async throws {
    let isWorthALook = done.state == .current || done.state == .full
    mayHoldUnshown = mayHoldUnshown || done.imported > 0 || done.state != .current
    guard done.imported > 0 || (mayHoldUnshown && isWorthALook) else { return }
    try await session?.showImportedHistory()
    mayHoldUnshown = false
  }

  /// False once the user stopped, the app locked, or nothing may connect.
  func isSyncing(with client: MessagingClient) -> Bool {
    mode == .on && mayConnect && self.client === client
  }

  private func settle(_ state: HistorySyncState) -> Bool {
    followRecovery()
    switch state {
    case .current:
      problem = nil
      failures = 0
      return save { $0.lastSynced = Date() }
    case .locked: break
    case .signedOut: problem = .signedOut
    case .otherAccount: problem = .otherAccount
    case .erased: problem = .erased
    case .full: problem = .full
    case .waitingForKeys:
      problem = .waitingForKeys
      tryLater()
    case .busy(let milliseconds): tryLater(after: .milliseconds(milliseconds))
    case .unavailable: tryLater()
    }
    return false
  }

  private func watch() async {
    guard !isWatching else { return }
    isWatching = (try? await cloud.watch()) != nil
  }

  private func finishDeleting() async {
    await Task {
      guard mode == .deleting, !isDeleting, let client = connected() else { return }
      isDeleting = true
      defer { isDeleting = false }
      let gate = gate
      gate?.forgetRefusal()
      do {
        try await client.emptyHistoryStore()
        guard mode == .deleting, save(copyIsGone) else { return }
        problem = nil
        files = nil
        recovery = nil
        leaveCloud()
      } catch MessagingError.Closed {
        if self.client !== client { Task { await finishDeleting() } }
      } catch {
        guard mode == .deleting else { return }
        problem = Self.whyNotDeleted(error, refusal: gate?.refusal)
        tryLater()
      }
    }.value
  }

  private static func whyNotDeleted(_ error: any Error, refusal: HistoryStoreError?) -> Problem {
    guard case MessagingError.Refused = error else { return .notDeletedYet }
    switch refusal {
    case .SignedOut: return .signedOut
    case nil: return .copyInOtherAccount
    default: return .notDeletedYet
    }
  }
}

extension CloudHistory {
  private static let longestWait: Duration = .seconds(30 * 60)

  private func tryLater() {
    failures += 1
    tryLater(after: min(.seconds(15) * (1 << min(failures, 8)), Self.longestWait))
  }

  private func tryLater(after wait: Duration) {
    retry?.cancel()
    retry = Task { [weak self] in
      guard (try? await Task.sleep(for: wait)) != nil else { return }
      self?.retry = nil
      self?.resume()
    }
  }

  /// The client with this cloud as its store, or nil while nothing may connect.
  func connected() -> MessagingClient? {
    guard mayConnect, let client else {
      problem = .connectionsOff
      return nil
    }
    guard gate == nil else { return client }
    do {
      gate = try cloud.open(for: client)
      return client
    } catch {
      problem = .failed
      return nil
    }
  }

  func leaveCloud() {
    closeGate()
    retry?.cancel()
    do {
      try client?.useHistory(option: .thisDevice)
    } catch {
      problem = .failed
    }
  }

  private func closeGate() {
    gate?.close()
    gate = nil
  }

  func save(_ change: (inout Settings) -> Void) -> Bool {
    var next = settings
    change(&next)
    guard file?.save(next) == true else {
      problem = .settingNotSaved
      return false
    }
    settings = next
    return true
  }
}

extension SessionManager {
  /// Clean Slate erases the phone only after this, because the phone is what
  /// knows that a deletion is not finished.
  func deleteHistoryFromICloud() async throws {
    guard let cloudHistory else { return }
    await cloudHistory.deleteCopy()
    guard cloudHistory.mode == .off, !cloudHistory.settings.mayHoldCopy else {
      throw CleanSlateError.notDeletedFromICloud
    }
  }
}
