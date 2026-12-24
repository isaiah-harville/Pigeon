import SwiftUI

extension View {
  /// Asks before deleting a message from the user's own `devices` only.
  func deleteForMeConfirmation(
    from devices: String, isPresented: Binding<Bool>, onDelete: @escaping () -> Void
  ) -> some View {
    confirmationDialog("Delete for Me?", isPresented: isPresented, titleVisibility: .visible) {
      Button("Delete for Me", role: .destructive, action: onDelete)
      Button("Cancel", role: .cancel) {}
    } message: {
      Text("This removes the message from \(devices). Others in the chat keep their copy.")
    }
  }

  /// Asks before deleting a message for everyone in the chat.
  func deleteForEveryoneConfirmation(
    isPresented: Binding<Bool>, onDelete: @escaping () -> Void
  ) -> some View {
    confirmationDialog(
      "Delete for Everyone?", isPresented: isPresented, titleVisibility: .visible
    ) {
      Button("Delete for Everyone", role: .destructive, action: onDelete)
      Button("Cancel", role: .cancel) {}
    } message: {
      Text("Everyone in this chat will see \"\(ChatMessage.deletedForEveryoneText)\" instead.")
    }
  }
}
