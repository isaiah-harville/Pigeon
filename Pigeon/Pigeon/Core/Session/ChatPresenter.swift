import Foundation

@MainActor
@Observable
final class ChatPresenter {

  var banner: InAppBanner?
  var activeChatID: Data?
  var isAppActive = true
  var onIncomingNotification: (() -> Void)?

  func setAppActive(_ active: Bool) { isAppActive = active }
  func dismissBanner() { banner = nil }

  func notifyIncoming(contactID: Data, title: String, body: String) {
    guard !(isAppActive && activeChatID == contactID) else { return }
    if isAppActive {
      showBanner(title: title, body: body)
    } else {
      onIncomingNotification?()
    }
  }

  func notifyLocal() { onIncomingNotification?() }

  func showBanner(title: String, body: String) {
    let banner = InAppBanner(title: title, body: body)
    self.banner = banner
    Task {
      try? await Task.sleep(for: .seconds(3))
      if self.banner == banner { self.banner = nil }
    }
  }

  struct InAppBanner: Equatable, Identifiable {
    let id = UUID()
    let title: String
    let body: String
  }
}
