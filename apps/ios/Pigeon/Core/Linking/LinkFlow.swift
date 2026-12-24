import Foundation
import PigeonClientSDK

/// Links one of the user's devices to another, on either of the two. The client
/// decides each step, and the screen shows the last one it named.
@MainActor
@Observable
final class LinkFlow: Identifiable {
  enum Side {
    /// The user sets this device up.
    case new
    /// This device is the user's already.
    case existing
  }

  enum Step: Equatable {
    case ready
    case showOffer(String)
    case connecting
    case showCode(String)
    case enterCode
    case confirm(name: String)
    case finishing
    case linked(name: String)
    /// Too late, too many wrong codes, or canceled on the other device.
    case ended
  }

  enum Problem: Error, Equatable {
    /// The client says why, in words for the user.
    case refused(String)
    case notConfirmed
    case failed
    case notCanceled
  }

  let side: Side
  private(set) var step = Step.ready
  private(set) var problem: Problem?
  var isLinked: Bool { if case .linked = step { true } else { false } }

  @ObservationIgnored private let session: SessionManager
  @ObservationIgnored private var offer: String?
  /// The other device, once the client knows it.
  @ObservationIgnored private var device: String?
  @ObservationIgnored private var deadline: Task<Void, Never>?

  init(side: Side, session: SessionManager) {
    self.side = side
    self.session = session
  }

  /// Shows a QR code for the other device to scan. A new one replaces the last.
  func showOffer() {
    start { engine in
      let made = side == .new ? try engine.offerLink() : try engine.offerLinkAsExisting()
      offer = made.text
    }
  }

  /// Goes on with a link that the other device already takes part in, as after
  /// a relaunch, or shows a new QR code.
  func resume() {
    goOn()
    guard step == .ready, let engine = session.engine else { return }
    if let own = try? engine.linkedDevices().first(where: \.isThisDevice) {
      step = .linked(name: DisplayName.sanitize(own.name))
    } else {
      showOffer()
    }
  }

  /// Shows a link that the other device already takes part in, if there is one.
  func goOn() {
    guard step == .ready else { return }
    session.linkFlow = self
    if let pending = try? session.engine?.pendingLink(), pending.device != nil { show(pending) }
  }

  /// `text` comes from this screen's own camera, and from nowhere else.
  func scan(_ text: String) {
    guard step == .ready else { return }
    start { engine in
      if side == .new {
        try engine.scanLinkAsNew(scanned: text)
      } else {
        try engine.scanLink(scanned: text)
      }
    }
  }

  func enter(code: String) { run { try $0.enterLinkCode(code: code) } }

  /// The user read what a linked device may do. `authorize` asks for Face ID or
  /// the passcode.
  func confirm(_ authorize: () async throws -> Void) async {
    guard case .confirm = step, let asked = device else { return }
    do {
      try await authorize()
    } catch {
      problem = .notConfirmed
      return
    }
    guard case .confirm = step, device == asked else { return }
    run { try $0.confirmLink(device: asked) }
  }

  /// False if the other device was faster, or nothing could be saved. The step
  /// then still says where the link is. A flow that started nothing ends nothing.
  @discardableResult
  func cancel() -> Bool {
    if step != .ready, let engine = session.engine {
      do {
        try engine.cancelLink()
        session.absorbEngineEvents()
        try finish(engine)
      } catch {
        problem = .notCanceled
        return false
      }
    }
    guard !isLinked else { return false }
    deadline?.cancel()
    reset()
    problem = nil
    return true
  }

  /// The client was given events, or time passed.
  func refresh() {
    guard step != .ready, step != .ended, !isLinked, let engine = session.engine else { return }
    do {
      if let pending = try engine.pendingLink() {
        show(pending)
      } else {
        try finish(engine)
      }
    } catch {
      problem = .failed
    }
  }

  private func show(_ pending: PendingLink) {
    device = pending.device ?? device
    let next = Step(pending, offer: offer)
    if next != step {
      step = next
      problem = nil
    }
    if next == .finishing {
      deadline?.cancel()
    } else {
      waitUntil(Date(unixMilliseconds: pending.expiresAtMs))
    }
  }

  private func finish(_ engine: any MessagingClientProtocol) throws {
    let linked = try engine.linkedDevices().first { linked in
      side == .new ? linked.isThisDevice : linked.device == device
    }
    deadline?.cancel()
    offer = nil
    step = linked.map { .linked(name: DisplayName.sanitize($0.name)) } ?? .ended
    problem = nil
  }

  private func reset() {
    (offer, device, step) = (nil, nil, .ready)
  }

  private func start(_ body: (any MessagingClientProtocol) throws -> Void) {
    session.linkFlow = self
    reset()
    step = .connecting
    if !run(body) { reset() }
  }

  @discardableResult
  private func run(_ body: (any MessagingClientProtocol) throws -> Void) -> Bool {
    var failure: Problem?
    do {
      guard let engine = session.engine, session.linksDevices, !session.isIdentityMoveFrozen,
        session.isPersistenceHealthy
      else { throw Problem.failed }
      try body(engine)
    } catch MessagingError.Refused(let message) {
      failure = .refused(message)
    } catch {
      failure = .failed
    }
    session.absorbEngineEvents()
    problem = nil
    refresh()
    if let failure { problem = failure }
    return failure == nil
  }

  private func waitUntil(_ end: Date) {
    deadline?.cancel()
    deadline = Task { [weak self] in
      let left = max(end.timeIntervalSinceNow, 0) + 0.5
      guard (try? await Task.sleep(for: .seconds(left))) != nil else { return }
      self?.refresh()
    }
  }
}

private extension LinkFlow.Step {
  init(_ pending: PendingLink, offer: String?) {
    switch pending.step {
    case .connecting:
      if pending.device == nil, let offer {
        self = .showOffer(offer)
      } else {
        self = .connecting
      }
    case .showCode(let code): self = .showCode(code)
    case .enterCode: self = .enterCode
    case .confirm: self = .confirm(name: DisplayName.sanitize(pending.name))
    case .finishing: self = .finishing
    }
  }
}

extension SessionManager {
  /// Two devices in use can't always be put together, so linking comes before
  /// the user adds contacts.
  var canBecomeLinkedDevice: Bool {
    linksDevices && listedOwnDevices.isEmpty && !isRemovedDevice && contacts.isEmpty
      && groups.isEmpty && blockedContacts.isEmpty
  }
}
