import SwiftUI

/// A security warning the core raised for a group, with its code and evidence.
struct GroupSecurityWarning: View {
  let code: UInt32
  let evidenceID: Data
  let groupName: String

  /// The core's code for a device that joined and can no longer follow the group.
  static let missingChangesCode: UInt32 = 3

  private var advice: String? {
    guard code == Self.missingChangesCode else { return nil }
    return """
      You no longer get messages in \(groupName). Ask the group's owner to update Pigeon, \
      then remove you and add you again.
      """
  }

  var body: some View {
    Label {
      VStack(alignment: .leading, spacing: 2) {
        Text("Group security warning").font(.callout.weight(.bold))
        if let advice {
          Text(advice).font(.callout)
        }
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
