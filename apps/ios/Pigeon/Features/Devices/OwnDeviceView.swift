import SwiftUI

/// One of the user's other devices, and how to remove it.
struct OwnDeviceView: View {
  @Environment(SessionManager.self) private var session
  @Environment(Vault.self) private var vault
  @Environment(\.dismiss) private var dismiss
  let device: OwnDevice

  @State private var kept: Set<Data> = []
  @State private var asksToRemove = false
  @State private var isRemoving = false
  @State private var error: String?
  @State private var removal: DeviceRemoval?

  private var linkedByIt: [OwnDevice] { session.devicesLinked(through: device) }
  private var leaving: [OwnDevice] { [device] + linkedByIt.filter { !kept.contains($0.id) } }
  private var ownedGroups: [ChatGroup] { session.groupsStuck(with: leaving) }

  var body: some View {
    List {
      if let removal {
        RemovedDeviceSections(removal: removal, syncsHistory: session.cloudHistory?.mode == .on)
        Button("Done") { dismiss() }
      } else {
        factsSection
        if !linkedByIt.isEmpty { keepSection }
        if !ownedGroups.isEmpty { ownedGroupsSection }
        removeSection
      }
    }
    .navigationTitle(device.shownName)
    .navigationBarTitleDisplayMode(.inline)
    .confirmationDialog(
      "Remove \(device.shownName)?", isPresented: $asksToRemove, titleVisibility: .visible
    ) {
      Button("Remove", role: .destructive) { Task { await remove() } }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "Your contacts stop sending to it. It keeps the messages it already has. It can't be "
          + "linked again until it is erased.")
    }
  }

  private var factsSection: some View {
    Section {
      LabeledContent("On this list since", value: device.shownDate)
      if let linker = session.ownDevices.first(where: { $0.id == device.linkedBy }) {
        LabeledContent("Linked by", value: linker.isThisDevice ? "This iPhone" : linker.shownName)
      }
    } footer: {
      Text("The name is what the device calls itself.")
    }
  }

  private var keepSection: some View {
    Section {
      ForEach(linkedByIt) { other in
        Toggle(isOn: keeps(other)) {
          Text(other.shownName)
          Text("Since \(other.shownDate)")
        }
      }
    } header: {
      Text("Linked with this device")
    } footer: {
      Text(
        "Turn on the ones that are still yours. The others are removed too, because whoever "
          + "had this device may have linked them.")
    }
  }

  private var ownedGroupsSection: some View {
    Section {
      ProblemText(
        "It stays in \(ownedGroups.map(\.name).formatted()) and keeps reading what is written "
          + "there. It owns the group, and nobody can take the owner out of an older group. "
          + "Make a new group without it.")
    }
  }

  private var removeSection: some View {
    Section {
      Button("Remove This Device", role: .destructive) { asksToRemove = true }
        .disabled(isRemoving)
    } footer: {
      if let error { Text(error).foregroundStyle(.red) }
    }
  }

  private func keeps(_ other: OwnDevice) -> Binding<Bool> {
    Binding(
      get: { kept.contains(other.id) },
      set: { if $0 { kept.insert(other.id) } else { kept.remove(other.id) } })
  }

  private func remove() async {
    isRemoving = true
    defer { isRemoving = false }
    error = nil
    let chosen = linkedByIt.filter { kept.contains($0.id) }
    do {
      try await vault.authorizeDestructiveAction(reason: "Remove one of your devices")
    } catch {
      self.error = "Use Face ID or your passcode to remove a device. Nothing changed."
      return
    }
    do {
      removal = try session.removeOwnDevice(device, keeping: chosen)
    } catch {
      self.error = "Pigeon could not remove the device. Try again."
    }
  }
}

private struct RemovedDeviceSections: View {
  let removal: DeviceRemoval
  let syncsHistory: Bool

  var body: some View {
    Section {
      Label("Removed", systemImage: "checkmark.circle.fill")
      if !removal.alsoRemoved.isEmpty {
        LabeledContent("Removed with it", value: removal.alsoRemoved.formatted())
      }
    } footer: {
      Text("Contacts stop writing to it as soon as their app hears of it.")
    }
    if !removal.ownedGroups.isEmpty {
      Section("Still reads these groups") {
        ForEach(removal.ownedGroups, id: \.self) { Text($0) }
        ProblemText(
          "It owns them, and nobody can take the owner out of an older group. Make a new group "
            + "without it.")
      }
    }
    if !removal.otherGroups.isEmpty {
      Section {
        ForEach(removal.otherGroups, id: \.self) { Text($0) }
      } header: {
        Text("Still in these groups for now")
      } footer: {
        Text(
          "Until an admin takes it out, it can read them. An admin's Pigeon may do that by itself. "
            + "Ask one, to be sure.")
      }
    }
    if !removal.notTold.isEmpty {
      Section {
        ForEach(removal.notTold, id: \.self) { Text($0) }
      } header: {
        Text("Tell these contacts yourself")
      } footer: {
        Text(
          "Their Pigeon is too old to follow the change and may go on writing to the removed "
            + "device. Tell them another way.")
      }
    }
    if syncsHistory {
      Section("iCloud") {
        Text(
          "Pigeon uses a new key for your history from here on. Remove the device from your "
            + "Apple Account in Settings too, or it can still get that key.")
      }
    }
  }
}
