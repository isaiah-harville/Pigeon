// SFSafariViewController runs out of process and shares nothing with the app, so the
// app never handles web content itself.

import SafariServices
import SwiftUI

enum DocsLink {
  static let site = URL(string: "https://docs.pigeonwire.app/")!
  static let hostARelay = URL(string: "https://docs.pigeonwire.app/host-a-relay/")!
}

struct DocsBrowser: UIViewControllerRepresentable {
  let url: URL

  func makeUIViewController(context _: Context) -> SFSafariViewController {
    let configuration = SFSafariViewController.Configuration()
    configuration.entersReaderIfAvailable = false
    let controller = SFSafariViewController(url: url, configuration: configuration)
    controller.dismissButtonStyle = .done
    return controller
  }

  func updateUIViewController(_: SFSafariViewController, context _: Context) {}
}

extension View {
  func docsBrowser(_ url: URL, isPresented: Binding<Bool>) -> some View {
    sheet(isPresented: isPresented) {
      DocsBrowser(url: url)
        .ignoresSafeArea()
    }
  }
}
