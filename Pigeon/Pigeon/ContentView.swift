import SwiftUI

struct ContentView: View {
  @Environment(SessionManager.self) private var session
  @AppStorage("pigeon.appearance") private var appearanceValue = AppAppearance.system.rawValue

  @Binding var pendingContactCode: String?
  @Binding var pendingGroupInviteCode: String?
  @State private var showContactImport = false
  @State private var showGroupInvite = false

  var body: some View {
    content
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
      .onChange(of: pendingGroupInviteCode) { presentGroupInviteIfReady() }
      .onChange(of: session.isUnlocked) { presentGroupInviteIfReady() }
      .onChange(of: session.myName) { presentGroupInviteIfReady() }
      .sheet(isPresented: $showContactImport, onDismiss: clearPendingContactCode) {
        // SwiftUI reads `initialCode` only at construction, so the id forces a rebuild
        // when another link arrives while the sheet is open.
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

  @ViewBuilder
  private var content: some View {
    if !session.isUnlocked {
      UnlockView()
    } else if session.myName.isEmpty {
      OnboardingNameView()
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

  private func presentContactImportIfReady() {
    guard pendingContactCode != nil, session.isUnlocked, !session.myName.isEmpty else { return }
    showContactImport = true
  }

  private func clearPendingContactCode() {
    pendingContactCode = nil
  }

  private func presentGroupInviteIfReady() {
    guard pendingGroupInviteCode != nil, session.isUnlocked, !session.myName.isEmpty else { return }
    showGroupInvite = true
  }

  private func clearPendingGroupInviteCode() {
    pendingGroupInviteCode = nil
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
