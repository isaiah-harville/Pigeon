import SwiftUI

/// A QR code that links a device. It is only ever shown, never shared.
struct LinkOfferView: View {
  let text: String
  let hint: String
  let problem: LinkFlow.Problem?
  let onScanInstead: (() -> Void)?

  var body: some View {
    ScrollView {
      VStack(spacing: 20) {
        QRCode.image(from: text)
          .frame(maxWidth: 300)
          .padding(12)
          .background(.white, in: RoundedRectangle(cornerRadius: 16))
          .accessibilityLabel("QR code for linking")
        Text(hint).font(.callout)
        Text("The code works once, for five minutes. Let nobody else scan it.")
          .font(.footnote)
          .foregroundStyle(.secondary)
        if let problem { ProblemText(problem.text) }
        if let onScanInstead { Button("Scan a Code Instead", action: onScanInstead) }
      }
      .multilineTextAlignment(.center)
      .padding(24)
      .frame(maxWidth: .infinity)
    }
    .maxBrightness()
  }
}

/// The camera of a linking screen. The scanner for contacts takes no code for
/// linking, and this one takes no contact.
struct LinkScannerView: View {
  let hint: String
  let problem: LinkFlow.Problem?
  let onScan: (String) -> Void
  let onShowInstead: () -> Void

  var body: some View {
    ScrollView {
      VStack(spacing: 20) {
        QRScanner(onScan: onScan)
          .aspectRatio(1, contentMode: .fit)
          .frame(maxWidth: 400)
          .clipShape(RoundedRectangle(cornerRadius: 20))
        Text(hint)
          .font(.callout)
          .foregroundStyle(.secondary)
          .multilineTextAlignment(.center)
        if let problem { ProblemText(problem.text) }
        Button("Show a Code Instead", action: onShowInstead)
      }
      .padding(24)
      .frame(maxWidth: .infinity)
    }
  }
}
