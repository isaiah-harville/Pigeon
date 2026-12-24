import SwiftUI

/// The user's devices, in Menu > Devices and history.
struct OwnDevicesSection: View {
  @Environment(SessionManager.self) private var session
  @AppStorage(DeviceSetup.key) private var deviceSetup = DeviceSetup.done
  @State private var linking: LinkFlow?

  var body: some View {
    Section {
      if session.isRemovedDevice {
        ProblemText(
          "Another of your devices removed this iPhone. Contacts stop writing to it. To use it "
            + "again, erase it with Clean Slate in Advanced Settings and set it up as a new "
            + "device.")
      }
      ForEach(session.listedOwnDevices) { device in
        if device.isThisDevice {
          OwnDeviceRow(device: device)
        } else {
          NavigationLink(value: device) { OwnDeviceRow(device: device) }
        }
      }
      if !session.isRemovedDevice { linkButtons }
    } header: {
      Text("Your devices")
    } footer: {
      if session.listedOwnDevices.isEmpty {
        Text("You use Pigeon on this iPhone only.")
      } else {
        Text("Each of them reads new messages, writes as you, and can link or remove devices.")
      }
    }
  }

  @ViewBuilder
  private var linkButtons: some View {
    Button {
      linking = LinkFlow(side: .existing, session: session)
    } label: {
      Label("Link a Device", systemImage: "plus")
    }
    .sheet(item: $linking) { flow in
      switch flow.side {
      case .existing: LinkDeviceView(flow: flow)
      case .new:
        LinkThisDeviceView(flow: flow, mayScan: false) {
          if flow.isLinked { deviceSetup = .oldMessages }
          linking = nil
        }
      }
    }
    if session.canBecomeLinkedDevice {
      Button {
        linking = LinkFlow(side: .new, session: session)
      } label: {
        Label("Link This iPhone to Another Device", systemImage: "qrcode")
      }
    }
  }
}

private struct OwnDeviceRow: View {
  let device: OwnDevice

  var body: some View {
    Label {
      VStack(alignment: .leading, spacing: 2) {
        Text(device.shownName)
        Text(device.isThisDevice ? "This iPhone" : "Since \(device.shownDate)")
          .font(.subheadline)
          .foregroundStyle(.secondary)
      }
    } icon: {
      Image(systemName: device.isThisDevice ? "iphone" : "laptopcomputer.and.iphone")
    }
    .accessibilityElement(children: .combine)
  }
}

extension OwnDevice {
  var shownName: String { name.isEmpty ? "Unnamed device" : name }
  var shownDate: String { firstSeen.formatted(date: .abbreviated, time: .omitted) }
}
