import SwiftUI

/// The chat menu's relay choices: which of the contact's relays to use, and
/// which of ours to recommend.
struct ChatRelayMenuSections: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  var body: some View {
    if !session.advertisedRelays(for: contact).isEmpty {
      Section("Relay Selection") {
        RelayPicker(contact: contact)
      }
    }
    if contact.requestState == .none, !session.relayURLs.isEmpty {
      Section("Share Relay") {
        ForEach(session.relayURLs, id: \.self) { url in
          Button {
            session.shareRelay(url, with: contact)
          } label: {
            Label(url.host ?? url.absoluteString, systemImage: "square.and.arrow.up")
          }
        }
      }
    }
  }
}
