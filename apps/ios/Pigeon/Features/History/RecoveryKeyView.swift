import PigeonClientSDK
import SwiftUI

/// The state of the recovery key, and what the user can do with it.
struct RecoveryKeyView: View {
  let history: CloudHistory

  @State private var makesKey = false
  @State private var asksToTurnOff = false
  @State private var failure: String?

  private var isOn: Bool { history.recovery?.phase == .on }

  var body: some View {
    List {
      aboutSection
      if let recovery = history.recovery { stateSection(recovery) }
      actionsSection
    }
    .navigationTitle("Recovery key")
    .navigationBarTitleDisplayMode(.inline)
    .sheet(isPresented: $makesKey) { NewRecoveryKeyView(history: history) }
    .onAppear { history.followRecovery() }
    .alert("Turn off the recovery key?", isPresented: $asksToTurnOff) {
      Button("Turn Off", role: .destructive, action: turnOff)
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "The key you wrote down will open nothing. If you lose all your devices and iCloud "
          + "Keychain, your messages are gone.")
    }
  }

  private var aboutSection: some View {
    Section {
      Text(
        """
        With this key you can read your old messages again after you lose all your devices. \
        You also need the Apple Account that holds them. Whoever has both can read your \
        messages, so keep the key somewhere safe.
        """
      )
      .font(.subheadline)
      .foregroundStyle(.secondary)
    }
  }

  private func stateSection(_ recovery: RecoveryStatus) -> some View {
    Section {
      if isOn {
        if let made = recovery.madeAtMs { LabeledContent("Made", value: Self.day(made)) }
        if let saved = recovery.backedUpAtMs {
          LabeledContent("Backed up", value: Self.day(saved))
        }
      }
      if let note = Self.note(recovery) { ProblemText(note) }
      if case .replacedElsewhere = recovery.phase {
        NavigationLink("Enter the New Key") { RestoreWithKeyView(history: history) }
      }
      if let failure { ProblemText(failure) }
    }
  }

  private var actionsSection: some View {
    Section {
      Button(isOn ? "Make a New Key" : "Make a Recovery Key") { makesKey = true }
      if isOn {
        Button("Turn Off Recovery Key", role: .destructive) { asksToTurnOff = true }
      }
    } footer: {
      if isOn {
        Text(
          "Make a new key if you lost this one or someone saw it. The old key then opens "
            + "nothing new.")
      }
    }
  }

  private func turnOff() {
    do {
      try history.turnOffRecoveryKey()
      failure = nil
    } catch {
      failure = "Pigeon could not turn off the recovery key. Try again."
    }
  }

  static func note(_ recovery: RecoveryStatus) -> String? {
    if recovery.needsSync {
      return "The last change has not reached iCloud yet. Until it does, an earlier key still "
        + "works, and a new one does not."
    }
    switch recovery.phase {
    case .replacedElsewhere: return "You made a new recovery key on another device. Enter it here."
    case .turnedOffElsewhere: return "You turned off the recovery key on another device."
    case .off, .on: break
    }
    guard recovery.awaitsConfirmation else { return nil }
    return "You did not type back the last key you were shown, so it opens nothing."
  }

  private static func day(_ milliseconds: Int64) -> String {
    Date(unixMilliseconds: milliseconds).formatted(date: .abbreviated, time: .omitted)
  }
}
