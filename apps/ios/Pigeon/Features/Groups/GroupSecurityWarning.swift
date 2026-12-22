import SwiftUI

/// A security warning the core raised for a group, with its code and evidence.
struct GroupSecurityWarning: View {
  let code: UInt32
  let evidenceID: Data

  var body: some View {
    Label {
      VStack(alignment: .leading, spacing: 2) {
        Text("Group security warning").font(.callout.weight(.bold))
        Text("Code \(code) · evidence \(evidenceID.prefix(6).hexEncoded)")
          .font(.caption.monospaced())
      }
    } icon: {
      Image(systemName: "exclamationmark.shield.fill")
    }
    .foregroundStyle(.red)
    .padding(10)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(.red.opacity(0.1), in: RoundedRectangle(cornerRadius: 12))
  }
}
