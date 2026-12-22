// Separate from the lock cue: every chat is end-to-end encrypted, including with
// contacts added from a pasted code, so the lock says nothing about who is on the
// other end. This badge does.

import SwiftUI

struct VerifiedBadge: View {
  let verified: Bool
  var font: Font = .caption

  var body: some View {
    Image(systemName: verified ? "checkmark.shield.fill" : "exclamationmark.shield.fill")
      .font(font)
      .foregroundStyle(verified ? Color.green : Color.orange)
      .accessibilityLabel(verified ? "Verified in person" : "Not verified in person")
  }
}

#Preview {
  VStack(alignment: .leading, spacing: 12) {
    HStack {
      Text("Ada").font(.headline)
      VerifiedBadge(verified: true)
    }
    HStack {
      Text("Grace").font(.headline)
      VerifiedBadge(verified: false)
    }
  }
  .padding()
}
