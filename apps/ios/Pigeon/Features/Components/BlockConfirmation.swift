import SwiftUI

enum BlockConfirmation {
  static func consequence(name: String, deletesFrom devices: String) -> String {
    "\(name) can't message you or start a new chat with you, and your chat with them is "
      + "deleted from \(devices). You stay in any groups you share. Unblock them from Menu > "
      + "Advanced Settings > Blocked Contacts."
  }
}

extension View {
  /// Asks before blocking, since blocking deletes the chat.
  func blockConfirmation(
    name: String, deletesFrom devices: String, isPresented: Binding<Bool>,
    onBlock: @escaping () -> Void
  ) -> some View {
    confirmationDialog("Block \(name)?", isPresented: isPresented, titleVisibility: .visible) {
      Button("Block", role: .destructive, action: onBlock)
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(BlockConfirmation.consequence(name: name, deletesFrom: devices))
    }
  }
}
