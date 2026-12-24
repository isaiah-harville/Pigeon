import PigeonClientSDK
import SwiftUI

/// Finds the backup that a recovery key opens, and restores it once the user
/// has seen from when it is.
struct RestoreWithKeyView: View {
  @Environment(\.dismiss) private var dismiss
  let history: CloudHistory

  @State private var found: FoundBackup?

  var body: some View {
    TypedRecoveryKey(action: "Find My Backup") { typed in
      let backup = try await history.findBackup(key: typed)
      found = FoundBackup(
        key: typed, date: backup.backedUpAtMs.map(Date.init(unixMilliseconds:)))
    }
    .navigationTitle("Recovery key")
    .navigationDestination(item: $found) { backup in
      FoundBackupView(history: history, backup: backup) { dismiss() }
    }
  }
}

private struct FoundBackup: Hashable {
  let key: String
  let date: Date?
}

private struct FoundBackupView: View {
  let history: CloudHistory
  let backup: FoundBackup
  let onRestored: () -> Void

  @State private var isRestoring = false
  @State private var failure: String?

  var body: some View {
    List {
      Section {
        LabeledContent("Last backup") {
          if let date = backup.date {
            Text(date, format: .dateTime.day().month().year().hour().minute())
          } else {
            Text("Date unknown")
          }
        }
      } footer: {
        Text(
          "This brings your old messages, photos, and files to this iPhone and keeps its history "
            + "in iCloud. It does not add your contacts back or mark anyone as verified.")
      }
      Section {
        restoreButton
        if let failure { ProblemText(failure) }
      }
    }
    .navigationTitle("Backup found")
    .navigationBarTitleDisplayMode(.inline)
    .navigationBarBackButtonHidden(isRestoring)
  }

  private var restoreButton: some View {
    Button {
      Task { await restore() }
    } label: {
      HStack {
        Text("Restore")
        Spacer()
        if isRestoring { ProgressView() }
      }
    }
    .disabled(isRestoring)
  }

  private func restore() async {
    isRestoring = true
    defer { isRestoring = false }
    do {
      try await history.restore(key: backup.key)
      onRestored()
    } catch {
      failure = (error as? CloudHistory.RecoveryKeyError ?? .failed).text
    }
  }
}
