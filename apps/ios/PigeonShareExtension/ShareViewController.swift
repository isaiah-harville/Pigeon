//  The share sheet entry point. It saves one web link or some text to the
//  app-group inbox for the app to place in a chat, and nothing more: no vault,
//  no Keychain, no core state, no network.

import SwiftUI
import UIKit
import UniformTypeIdentifiers

final class ShareViewController: UIViewController {
  private let model = ShareModel()

  override func viewDidLoad() {
    super.viewDidLoad()
    let host = UIHostingController(
      rootView: ShareConfirmationView(model: model) { [weak self] in
        self?.extensionContext?.completeRequest(returningItems: nil)
      })
    addChild(host)
    host.view.frame = view.bounds
    host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(host.view)
    host.didMove(toParent: self)

    let items = extensionContext?.inputItems.compactMap { $0 as? NSExtensionItem } ?? []
    Task { model.state = await Self.save(items) }
  }

  private static func save(_ items: [NSExtensionItem]) async -> ShareModel.State {
    guard let link = await sharedLink(in: items) else { return .unsupported }
    guard let inbox = SharedLinkInbox.shared else { return .failed }
    do {
      try inbox.put(link)
      return .saved(link)
    } catch {
      return .failed
    }
  }

  private static func sharedLink(in items: [NSExtensionItem]) async -> SharedLink? {
    var url: URL?
    var text: String?
    for provider in items.flatMap({ $0.attachments ?? [] }) {
      if url == nil, let found = await load(URL.self, UTType.url, from: provider) {
        url = found
      } else if text == nil, let found = await load(String.self, UTType.plainText, from: provider) {
        text = found
      }
    }
    return SharedLink(url: url, text: text ?? items.first?.attributedContentText?.string)
  }

  private static func load<T: Sendable>(_: T.Type, _ type: UTType, from provider: NSItemProvider)
    async
    -> T?
  {
    guard provider.hasItemConformingToTypeIdentifier(type.identifier) else { return nil }
    return await withCheckedContinuation { continuation in
      provider.loadItem(forTypeIdentifier: type.identifier) { item, _ in
        continuation.resume(returning: item as? T)
      }
    }
  }
}

@MainActor
@Observable
final class ShareModel {
  enum State {
    case loading
    case saved(SharedLink)
    case unsupported
    case failed
  }

  var state = State.loading

  var isLoading: Bool {
    if case .loading = state { return true }
    return false
  }
}

struct ShareConfirmationView: View {
  let model: ShareModel
  let done: () -> Void

  var body: some View {
    NavigationStack {
      content
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(.systemGroupedBackground))
        .navigationTitle("Pigeon")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .confirmationAction) {
            Button("Done", action: done)
              .disabled(model.isLoading)
          }
        }
    }
  }

  @ViewBuilder
  private var content: some View {
    switch model.state {
    case .loading:
      ProgressView()
    case .saved(let link):
      VStack(spacing: 16) {
        SharedLinkSummary(link: link)
          .padding(16)
          .frame(maxWidth: .infinity, alignment: .leading)
          .background(
            Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14))
        Label("Open Pigeon to choose a chat", systemImage: "bubble.left.and.text.bubble.right")
          .font(.subheadline)
          .foregroundStyle(.secondary)
        Spacer()
      }
      .padding(20)
    case .unsupported:
      ContentUnavailableView(
        "Nothing to share", systemImage: "link",
        description: Text("Pigeon can take one web link or some text."))
    case .failed:
      ContentUnavailableView(
        "Couldn't save", systemImage: "exclamationmark.triangle",
        description: Text("Pigeon could not save this share. Try again."))
    }
  }
}
