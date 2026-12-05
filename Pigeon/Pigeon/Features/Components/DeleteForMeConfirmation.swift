import SwiftUI

extension View {
  /// Asks before deleting a message from this device only.
  func deleteForMeConfirmation(
    isPresented: Binding<Bool>, onDelete: @escaping () -> Void
  ) -> some View {
    confirmationDialog("Delete for Me?", isPresented: isPresented, titleVisibility: .visible) {
      Button("Delete for Me", role: .destructive, action: onDelete)
      Button("Cancel", role: .cancel) {}
    } message: {
      Text("This removes the message from this iPhone. Others in the chat keep their copy.")
    }
  }
}
