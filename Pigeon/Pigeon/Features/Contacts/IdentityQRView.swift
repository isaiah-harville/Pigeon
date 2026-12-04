import SwiftUI

struct IdentityQRView: View {
  @Environment(SessionManager.self) private var session

  @State private var showRename = false
  @State private var editedName = ""
  @State private var qrImage: CGImage?

  var body: some View {
    content
      .navigationTitle("My Identity")
      .maxBrightness()
      .onAppear { regenerateQR() }
      .onChange(of: session.myName) { regenerateQR() }
      .onChange(of: session.relayURLs) { regenerateQR() }
      .alert("Your Name", isPresented: $showRename) {
        TextField("Name", text: $editedName)
        Button("Cancel", role: .cancel) {}
        Button("Save") { saveName() }
      } message: {
        Text("This name is shared in your QR code.")
      }
  }

  private var content: some View {
    ScrollView {
      VStack(spacing: 16) {
        qrCodeImage
        nameButton
        shareButton
        trustHint
      }
      .padding()
    }
  }

  @ViewBuilder
  private var qrCodeImage: some View {
    Group {
      if let qrImage {
        Image(decorative: qrImage, scale: 1.0)
          .interpolation(.none)
          .resizable()
          .scaledToFit()
      } else {
        ProgressView()
      }
    }
    .frame(maxWidth: 280, maxHeight: 280)
    .padding()
  }

  private var nameButton: some View {
    Button {
      editedName = session.myName
      showRename = true
    } label: {
      HStack(spacing: 6) {
        Text(session.myName).font(.title3.weight(.semibold))
        Image(systemName: "pencil").font(.footnote).foregroundStyle(.secondary)
      }
    }
    .buttonStyle(.plain)
  }

  @ViewBuilder
  private var shareButton: some View {
    if let shareURL = session.myCard?.shareURL {
      ShareLink(
        item: shareURL,
        subject: Text("My Pigeon contact"),
        message: Text(
          "Add me in Pigeon, then send me your contact link too. "
            + "We should compare safety numbers before trusting the chat.")
      ) {
        Label("Share Contact Link", systemImage: "square.and.arrow.up")
      }
      .buttonStyle(.borderedProminent)
      .buttonBorderShape(.capsule)
    }
  }

  private var trustHint: some View {
    Text(trustHintText)
      .font(.footnote)
      .foregroundStyle(.secondary)
      .multilineTextAlignment(.center)
      .padding(.horizontal)
  }

  private var trustHintText: String {
    """
    Scan in person, or exchange contact links from anywhere. Shared-link contacts \
    remain unverified until you compare safety numbers over a trusted channel.
    """
  }

  private func saveName() {
    let trimmed = editedName.trimmingCharacters(in: .whitespacesAndNewlines)
    if !trimmed.isEmpty { session.setMyName(trimmed) }
  }

  private func regenerateQR() {
    qrImage = session.myCard.flatMap { QRCode.cgImage(from: $0.encoded()) }
  }
}
