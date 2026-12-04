import PigeonFFI
import SwiftUI

struct AddContactView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss

  @State private var pasted: String
  @State private var error: String?
  @State private var showManualEntry: Bool
  @State private var showingMyQR = false
  @State private var showingMyFingerprint = false
  @State private var addedName: String?
  @State private var addedRemotely = false
  @State private var didShowMyCode = false
  @State private var addedContactID: Data?
  @State private var canOfferMessageRequest = false

  private let onOpenMessageRequest: (Data) -> Void

  init() {
    self.init(initialCode: "") { _ in }
  }

  init(onOpenMessageRequest: @escaping (Data) -> Void) {
    self.init(initialCode: "", onOpenMessageRequest: onOpenMessageRequest)
  }

  init(initialCode: String) {
    self.init(initialCode: initialCode) { _ in }
  }

  init(initialCode: String, onOpenMessageRequest: @escaping (Data) -> Void) {
    _pasted = State(initialValue: initialCode)
    _showManualEntry = State(initialValue: !initialCode.isEmpty)
    self.onOpenMessageRequest = onOpenMessageRequest
  }

  private var isComplete: Bool { addedName != nil && (didShowMyCode || addedRemotely) }

  var body: some View {
    NavigationStack {
      content
        .navigationTitle("Add Contact")
        .navigationBarTitleDisplayMode(.inline)
        .maxBrightness(while: showingMyQR)
        .toolbar {
          ToolbarItem(placement: .cancellationAction) {
            Button(addedName == nil ? "Cancel" : "Done") { dismiss() }
          }
        }
    }
  }

  private var content: some View {
    ScrollView {
      VStack(spacing: 24) {
        scanPanel
        scannerHint
        errorLabel
        manualEntry
      }
      .padding()
    }
  }

  private var scannerHint: some View {
    Text(scannerHintText)
      .font(.callout)
      .foregroundStyle(.secondary)
      .multilineTextAlignment(.center)
      .padding(.horizontal)
  }

  private var scannerHintText: String {
    if let addedName {
      if addedRemotely {
        return "Added \(addedName). Send them your contact link so they can add you back."
      }
      return isComplete
        ? "Added \(addedName). You're all set."
        : "Have \(addedName) scan your QR, or send them a message request."
    }
    return showingMyQR
      ? "Have the other person scan this QR code to add you."
      : "Scan someone nearby, or exchange contact links if they're far away."
  }

  @ViewBuilder
  private var errorLabel: some View {
    if let error {
      Label(error, systemImage: "exclamationmark.triangle.fill")
        .font(.footnote)
        .foregroundStyle(.red)
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
    }
  }

  private var scanPanel: some View {
    VStack(spacing: 12) {
      scannerFrame
      if !isComplete { scanToggleButton }
      if canOfferMessageRequest, showingMyQR, let addedContactID {
        Button {
          guard session.beginMessageRequest(to: addedContactID) else {
            error = "Couldn't start a message request."
            return
          }
          onOpenMessageRequest(addedContactID)
        } label: {
          Label("Send Message Request", systemImage: "paperplane.fill")
        }
        .buttonStyle(.borderedProminent)
        .buttonBorderShape(.capsule)
      }
    }
  }

  private var scannerFrame: some View {
    ZStack {
      if isComplete {
        completionView
      } else if showingMyQR {
        myQRCode
      } else {
        QRScanner { code in handle(code, verifiedInPerson: true) }
        ScannerReticle()
      }
    }
    .aspectRatio(1, contentMode: .fit)
    .frame(maxWidth: 340)
    .background(showingMyQR || isComplete ? Color(.systemBackground) : .black)
    .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
    .overlay(
      RoundedRectangle(cornerRadius: 28, style: .continuous)
        .strokeBorder(.tint.opacity(0.25), lineWidth: 1)
    )
    .shadow(color: .black.opacity(0.15), radius: 12, y: 6)
  }

  private var scanToggleButton: some View {
    Button {
      withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
        showingMyQR.toggle()
        if showingMyQR { didShowMyCode = true }
      }
    } label: {
      Label(showingMyQR ? "Scan Contact QR" : "Show My QR", systemImage: "qrcode")
    }
    .buttonStyle(.bordered)
    .buttonBorderShape(.capsule)
  }

  private var completionView: some View {
    VStack(spacing: 16) {
      Image(systemName: "checkmark.circle.fill")
        .font(.system(size: 72))
        .foregroundStyle(.green)
      Text("Added \(addedName ?? "")")
        .font(.headline)
    }
  }

  private var myQRCode: some View {
    QRCode.image(from: session.myCard?.encoded() ?? "")
      .padding(24)
  }

  private var manualEntry: some View {
    DisclosureGroup(manualEntryTitle, isExpanded: $showManualEntry) {
      if showingMyFingerprint {
        myFingerprint
      } else {
        manualEntryFields
      }
    }
    .tint(.secondary)
    .padding()
    .background(.fill.quaternary, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
  }

  private var manualEntryTitle: String {
    showingMyFingerprint ? "My fingerprint" : "Add someone remotely"
  }

  private var manualEntryFields: some View {
    RemoteContactExchangeView(
      code: $pasted,
      myShareURL: session.myCard?.shareURL,
      onAdd: {
        // A shared code was not compared face to face, so the contact stays unverified.
        handle(pasted, verifiedInPerson: false)
      },
      onShowFingerprint: {
        withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
          showingMyFingerprint = true
          didShowMyCode = true
        }
      }
    )
    .padding(.top, 4)
  }

  private var myFingerprint: some View {
    VStack(spacing: 12) {
      Text(session.myFingerprint)
        .font(.callout.monospaced())
        .multilineTextAlignment(.center)
        .textSelection(.enabled)
      Button {
        withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
          showingMyFingerprint = false
        }
      } label: {
        Label("Enter Contact Code", systemImage: "keyboard")
          .frame(maxWidth: .infinity)
      }
      .buttonStyle(.bordered)
    }
    .padding(.top, 4)
  }
}

extension AddContactView {
  private func handle(_ code: String, verifiedInPerson: Bool) {
    guard let card = ContactCard(scanned: code) else {
      error = "That isn't a valid Pigeon contact code."
      return
    }
    let name = card.name.isEmpty ? "Unnamed" : card.name
    let wasAlreadyKnown = session.contacts.contains { $0.id == card.bundle.identityKey }
    if session.addContact(
      card.bundle, name: name, relayURLs: card.relayURLs,
      prekeys: ContactPrekeyBundles(
        chat: card.prekeyBundle, control: card.pairwiseControlPrekeyBundle),
      admission: verifiedInPerson ? .verifiedInPerson : .outgoingRequest)
    {
      error = nil
      pasted = ""
      withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
        addedName = name
        addedContactID = card.bundle.identityKey
        canOfferMessageRequest = verifiedInPerson && !wasAlreadyKnown
        addedRemotely = !verifiedInPerson
        showingMyFingerprint = false
        showingMyQR = verifiedInPerson && !didShowMyCode
        if !verifiedInPerson { showManualEntry = true }
      }
    } else {
      error = "Couldn't add this contact (invalid binding, or it's your own code)."
    }
  }
}
