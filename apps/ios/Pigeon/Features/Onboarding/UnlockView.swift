import PigeonClientSDK
import SwiftUI

struct UnlockView: View {
  @Environment(Vault.self) private var vault
  @Environment(SessionManager.self) private var session

  @State private var unlocking = false
  @State private var error: String?

  var body: some View {
    content
      .padding()
  }

  private var content: some View {
    VStack(spacing: 24) {
      Spacer()
      Image(systemName: "lock.shield")
        .font(.system(size: 64))
        .foregroundStyle(.tint)
      Text("Pigeon")
        .font(.largeTitle.bold())
      Text(explanation)
        .font(.callout)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
        .padding(.horizontal)

      Button {
        unlock()
      } label: {
        Label("Unlock", systemImage: "faceid")
          .frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
      .disabled(unlocking)
      .padding(.horizontal, 40)

      if session.isMovingToEngine { movingNotice }
      if let error {
        Text(error).font(.footnote).foregroundStyle(.red)
      }
      Spacer()
    }
  }

  private var movingNotice: some View {
    VStack(spacing: 8) {
      ProgressView()
      Text(
        """
        Updating how Pigeon stores your chats. This happens once and can take a moment. \
        Your identity, contacts, and messages stay on this phone.
        """
      )
      .font(.footnote)
      .foregroundStyle(.secondary)
      .multilineTextAlignment(.center)
    }
    .padding(.horizontal)
  }

  private var explanation: String {
    """
    Your messages are stored encrypted on this device. Unlock with Face ID or \
    Touch ID to continue.
    """
  }

  private func unlock() {
    unlocking = true
    error = nil
    Task {
      do {
        try await vault.unlock()
        guard let key = vault.key else { throw VaultError.authenticationFailed }
        try await session.attachStore(EncryptedStore(key: key))
      } catch {
        let isFull = await Task.detached {
          UnlockFailure.storageIsFull(near: FileManager.default.temporaryDirectory)
        }.value
        self.error = UnlockFailure.message(for: error, storageIsFull: isFull)
      }
      unlocking = false
    }
  }
}
