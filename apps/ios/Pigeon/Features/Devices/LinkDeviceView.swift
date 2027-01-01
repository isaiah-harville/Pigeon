import SwiftUI

/// Links a new device to this one, which the user already has.
struct LinkDeviceView: View {
  @Environment(\.dismiss) private var dismiss
  let flow: LinkFlow

  var body: some View {
    NavigationStack {
      content
        .navigationTitle("Link a Device")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          if !flow.isLinked {
            ToolbarItem(placement: .cancellationAction) {
              Button(isFinishing ? "Close" : "Cancel", action: stop)
            }
          }
        }
    }
    .interactiveDismissDisabled()
    .onAppear(perform: flow.goOn)
  }

  @ViewBuilder
  private var content: some View {
    switch flow.step {
    case .ready:
      LinkScannerView(
        hint: "Open Pigeon on the new device, choose “I already use Pigeon”, and scan the code "
          + "it shows.",
        problem: flow.problem, onScan: flow.scan, onShowInstead: flow.showOffer)
    case .showOffer(let text):
      LinkOfferView(
        text: text,
        hint: "On the new device choose “I already use Pigeon”, then “Scan a Code Instead”.",
        problem: flow.problem
      ) { flow.cancel() }
    default: LinkStepView(flow: flow) { dismiss() }
    }
  }

  /// The device is linked by then, and hears of it also if the user leaves.
  private var isFinishing: Bool { flow.step == .finishing }

  private func stop() {
    let wasFinishing = isFinishing
    if flow.cancel() || wasFinishing { dismiss() }
  }
}
