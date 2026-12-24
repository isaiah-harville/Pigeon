import SwiftUI

/// Links this new device to one the user already has, before they add contacts.
struct LinkThisDeviceView: View {
  let flow: LinkFlow
  /// Scanning on a new device asks nothing there, so only the setup offers it.
  let mayScan: Bool
  let onDone: () -> Void

  @State private var scans = false
  @State private var asksToStop = false

  var body: some View {
    NavigationStack {
      content
        .navigationTitle("Link This iPhone")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          if !flow.isLinked {
            ToolbarItem(placement: .cancellationAction) {
              Button("Cancel", action: cancel)
            }
          }
        }
    }
    .interactiveDismissDisabled()
    .onAppear { flow.resume() }
    .confirmationDialog(
      "Stop linking?", isPresented: $asksToStop, titleVisibility: .visible
    ) {
      Button("Stop Linking", role: .destructive, action: stop)
      Button("Keep Waiting", role: .cancel) {}
    } message: {
      Text(
        "If your other device already lists this one, remove it there. To link this iPhone after "
          + "that, erase Pigeon on it first.")
    }
  }

  @ViewBuilder
  private var content: some View {
    switch flow.step {
    case .ready where scans:
      LinkScannerView(
        hint: "On your other device open Menu > Devices and history > Link a Device, then "
          + "choose “Show a Code Instead”.",
        problem: flow.problem, onScan: flow.scan, onShowInstead: showOffer)
    case .ready:
      LinkStepLayout(
        problem: flow.problem, systemImage: "qrcode", title: "Link this iPhone",
        text: "Show a code for your other device to scan."
      ) {
        Button("Show a Code", action: showOffer).buttonStyle(.borderedProminent)
      }
    case .showOffer(let text):
      LinkOfferView(
        text: text,
        hint: "On your other device open Menu > Devices and history > Link a Device, and scan "
          + "this code.",
        problem: flow.problem,
        onScanInstead: mayScan ? { scanInstead() } : nil)
    default: LinkStepView(flow: flow, onDone: onDone)
    }
  }

  private func scanInstead() {
    scans = flow.cancel()
  }

  private func showOffer() {
    scans = false
    flow.showOffer()
  }

  private func cancel() {
    if flow.step == .finishing { asksToStop = true } else { stop() }
  }

  private func stop() {
    if flow.cancel() { onDone() }
  }
}

/// The step of the setup that links. It stays while the first contacts arrive.
struct LinkSetupView: View {
  @State private var flow: LinkFlow
  /// Whether the device was linked.
  private let onDone: (Bool) -> Void

  init(session: SessionManager, onDone: @escaping (Bool) -> Void) {
    _flow = State(initialValue: LinkFlow(side: .new, session: session))
    self.onDone = onDone
  }

  var body: some View {
    LinkThisDeviceView(flow: flow, mayScan: true) { onDone(flow.isLinked) }
  }
}
