import SwiftUI

struct ContentView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.openURL) private var openURL
  @AppStorage(DeviceSetup.key) private var deviceSetup = DeviceSetup.done
  @AppStorage("pigeon.appearance") private var appearanceValue = AppAppearance.system.rawValue

  @Binding var pendingContactCode: String?
  @Binding var pendingGroupInviteCode: String?
  @State private var showContactImport = false
  @State private var showGroupInvite = false
  @State private var unusualLink: URL?

  var body: some View {
    content
      .environment(\.openURL, OpenURLAction(handler: route))
      .alert(
        "Open this link?", isPresented: unusualLinkShown, presenting: unusualLink
      ) { url in
        Button("Open") { openURL(url) }
        Button("Cancel", role: .cancel) {}
      } message: { url in
        Text(
          "\(LinkHost.display(url).host) uses characters that can make it look like "
            + "another site's address.")
      }
      .preferredColorScheme(appearance.colorScheme)
      .safeAreaInset(edge: .top) {
        VStack(spacing: 0) {
          if !session.isPersistenceHealthy {
            storageErrorView
          }
          if let banner = session.banner {
            bannerView(banner)
              .transition(.move(edge: .top).combined(with: .opacity))
          }
        }
      }
      .animation(.spring(duration: 0.3), value: session.banner)
      .onAppear(perform: presentContactImportIfReady)
      .onChange(of: pendingContactCode) { presentContactImportIfReady() }
      .onChange(of: session.isUnlocked) { presentContactImportIfReady() }
      .onChange(of: session.myName) { presentContactImportIfReady() }
      .onChange(of: linksFirst) {
        presentContactImportIfReady()
        presentGroupInviteIfReady()
      }
      .onChange(of: pendingGroupInviteCode) { presentGroupInviteIfReady() }
      .onChange(of: session.isUnlocked) { presentGroupInviteIfReady() }
      .onChange(of: session.myName) { presentGroupInviteIfReady() }
      .sheet(isPresented: $showContactImport, onDismiss: clearPendingContactCode) {
        AddContactView(initialCode: pendingContactCode ?? "")
          .id(pendingContactCode)
      }
      .sheet(isPresented: $showGroupInvite, onDismiss: clearPendingGroupInviteCode) {
        JoinGroupView(initialCode: pendingGroupInviteCode ?? "") { link in
          (try? session.requestGroupInviteJoin(link)) != nil
        }
        .id(pendingGroupInviteCode)
      }
  }

  private var asksForOldMessages: Bool {
    session.cloudHistory?.asksForOldMessages == true
      || (deviceSetup == .oldMessages && session.linksDevices && !session.isRemovedDevice)
  }

  @ViewBuilder
  private var content: some View {
    if !session.isUnlocked {
      UnlockView()
    } else if session.myName.isEmpty {
      OnboardingNameView()
    } else if linksFirst {
      LinkSetupView(session: session) { deviceSetup = $0 ? .oldMessages : .done }
    } else if asksForOldMessages {
      OldMessagesView(history: session.cloudHistory) {
        session.cloudHistory?.stopAskingForOldMessages()
        deviceSetup = .done
      }
    } else {
      ChatsListView()
    }
  }

  private func bannerView(_ banner: SessionManager.InAppBanner) -> some View {
    HStack(spacing: 10) {
      Image(systemName: "bubble.left.fill").foregroundStyle(.tint)
      VStack(alignment: .leading, spacing: 1) {
        Text(banner.title).font(.subheadline.weight(.semibold))
        Text(banner.body).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
      }
      Spacer()
    }
    .padding(.horizontal, 14)
    .padding(.vertical, 10)
    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14))
    .shadow(radius: 8, y: 2)
    .padding(.horizontal)
    .onTapGesture { session.dismissBanner() }
  }

  private var storageErrorView: some View {
    VStack(alignment: .leading, spacing: 4) {
      Label("Storage error", systemImage: "externaldrive.badge.exclamationmark")
        .font(.headline)
      Text(
        "Messaging is paused to protect your encryption state. "
          + "Close and reopen Pigeon after checking available storage."
      )
      .font(.subheadline)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding()
    .background(.red.opacity(0.15))
    .accessibilityAddTraits(.isStaticText)
  }

  private var appearance: AppAppearance {
    AppAppearance(rawValue: appearanceValue) ?? .system
  }

  /// A link to a contact or a group waits, because a phone that has some can't
  /// always join another.
  private var linksFirst: Bool { deviceSetup == .link && session.linksDevices }

  private var isReady: Bool { session.isUnlocked && !session.myName.isEmpty && !linksFirst }

  private func presentContactImportIfReady() {
    guard pendingContactCode != nil, isReady else { return }
    showContactImport = true
  }

  private func clearPendingContactCode() {
    pendingContactCode = nil
  }

  private func presentGroupInviteIfReady() {
    guard pendingGroupInviteCode != nil, isReady else { return }
    showGroupInvite = true
  }

  private func clearPendingGroupInviteCode() {
    pendingGroupInviteCode = nil
  }

  /// Pigeon's own links open in the app, and a link whose host has Unicode or
  /// punycode labels asks first. Everything else opens as usual.
  private func route(_ url: URL) -> OpenURLAction.Result {
    switch PigeonLink(url) {
    case .contact:
      pendingContactCode = url.absoluteString
      return .handled
    case .groupInvite:
      pendingGroupInviteCode = url.absoluteString
      return .handled
    case nil:
      guard LinkHost.display(url).isUnusual else { return .systemAction }
      unusualLink = url
      return .handled
    }
  }

  private var unusualLinkShown: Binding<Bool> {
    Binding(get: { unusualLink != nil }, set: { if !$0 { unusualLink = nil } })
  }
}

enum AppAppearance: String, CaseIterable, Identifiable {
  case system
  case light
  case dark

  var id: String { rawValue }

  var label: String {
    switch self {
    case .system: return "System"
    case .light: return "Light"
    case .dark: return "Dark"
    }
  }

  var colorScheme: ColorScheme? {
    switch self {
    case .system: return nil
    case .light: return .light
    case .dark: return .dark
    }
  }
}
