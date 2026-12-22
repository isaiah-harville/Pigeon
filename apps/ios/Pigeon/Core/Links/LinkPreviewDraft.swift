import Foundation
import Observation
import PigeonFFI

/// The preview a composer will send with its draft. It follows the first
/// previewable link in the draft, fetches once the typing pauses, and stays
/// removed for that link once the sender removes it.
@MainActor
@Observable
final class LinkPreviewDraft {
  enum State: Equatable {
    case idle
    case loading(link: String)
    case ready(MessageLinkPreview)
    case unavailable(link: String)
    case removed(link: String)

    var link: String? {
      switch self {
      case .idle: nil
      case .loading(let link), .unavailable(let link), .removed(let link): link
      case .ready(let preview): preview.url
      }
    }
  }

  typealias Fetch = @Sendable (String) async -> MessageLinkPreview?

  private(set) var state = State.idle
  @ObservationIgnored private let fetch: Fetch
  @ObservationIgnored private let isEnabled: () -> Bool
  @ObservationIgnored private let debounce: Duration
  @ObservationIgnored private var task: Task<Void, Never>?

  init(fetch: @escaping Fetch, isEnabled: @escaping () -> Bool, debounce: Duration) {
    self.fetch = fetch
    self.isEnabled = isEnabled
    self.debounce = debounce
  }

  static func live() -> LinkPreviewDraft {
    let fetcher = LinkPreviewFetcher()
    return LinkPreviewDraft(
      fetch: { await fetcher.preview(for: $0) },
      isEnabled: { LinkPreviewSettings.isEnabled },
      debounce: .milliseconds(600))
  }

  func update(for text: String) {
    guard isEnabled(), let link = MessageLinks.previewCandidate(in: text) else {
      reset()
      return
    }
    guard state.link != link else { return }
    task?.cancel()
    state = .loading(link: link)
    task = Task { [weak self, fetch, debounce] in
      try? await Task.sleep(for: debounce)
      guard !Task.isCancelled else { return }
      let preview = await fetch(link)
      guard !Task.isCancelled, let self, self.state == .loading(link: link) else { return }
      self.state = preview.map(State.ready) ?? .unavailable(link: link)
    }
  }

  func remove() {
    guard let link = state.link else { return }
    task?.cancel()
    state = .removed(link: link)
  }

  /// The preview to send with `text`, if it is ready and still describes the
  /// text's first previewable link.
  func preview(for text: String) -> MessageLinkPreview? {
    guard isEnabled(), case .ready(let preview) = state,
      MessageLinks.previewCandidate(in: text) == preview.url
    else { return nil }
    return preview
  }

  func reset() {
    task?.cancel()
    task = nil
    state = .idle
  }
}
