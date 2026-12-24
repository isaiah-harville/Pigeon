import SwiftUI
import UIKit

/// Shows a new recovery key once and asks the user to type it back. The key
/// lives in this view only.
struct NewRecoveryKeyView: View {
  @Environment(\.dismiss) private var dismiss
  let history: CloudHistory

  @State private var key: String?
  @State private var failure: String?
  @State private var isWritten = false

  var body: some View {
    NavigationStack {
      Group {
        if let key {
          ShownRecoveryKey(key: key) { isWritten = true }
            .navigationDestination(isPresented: $isWritten) {
              TypedRecoveryKey(action: "Use This Key") { typed in
                try history.confirmRecoveryKey(typed: typed)
                dismiss()
              }
              .navigationTitle("Type it back")
            }
        } else if let failure {
          ContentUnavailableView(failure, systemImage: "key.slash")
        } else {
          ProgressView()
        }
      }
      .navigationTitle("Recovery key")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
      }
    }
    .interactiveDismissDisabled()
    .onAppear(perform: make)
    .onDisappear { history.followRecovery() }
  }

  private func make() {
    guard key == nil else { return }
    do {
      key = try history.makeRecoveryKey()
    } catch {
      failure = "Pigeon could not make a key. Try again."
    }
  }
}

private struct ShownRecoveryKey: View {
  let key: String
  let onWritten: () -> Void

  @State private var isCopied = false
  @State private var isInScreenshot = false

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 20) {
        Text("Write this key down")
          .font(.title2.bold())
        Text(
          "It is the only way to get your messages back if you lose all your devices. We can't "
            + "recover it for you, and Pigeon won't show it again."
        )
        .foregroundStyle(.secondary)
        RecoveryKeyText(key: key)
        if isInScreenshot {
          ProblemText("Your key is in that screenshot. Delete it, or cancel and make a new key.")
        }
        Button(action: copy) {
          Label(isCopied ? "Copied for One Minute" : "Copy", systemImage: "doc.on.doc")
        }
        .accessibilityHint("Other apps on this iPhone can read what you copy")
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding()
    }
    .safeAreaInset(edge: .bottom) {
      Button(action: onWritten) {
        Text("I Wrote It Down").frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
      .controlSize(.large)
      .padding()
      .background(.bar)
    }
    .onReceive(
      NotificationCenter.default.publisher(for: UIApplication.userDidTakeScreenshotNotification)
    ) { _ in isInScreenshot = true }
  }

  private func copy() {
    RecoveryKeyPasteboard.copy(key, to: .general, now: Date())
    isCopied = true
  }
}

enum RecoveryKeyPasteboard {
  static let lifetime: TimeInterval = 60

  /// The copy stays on this device and goes by itself.
  static func copy(_ key: String, to pasteboard: UIPasteboard, now: Date) {
    pasteboard.setItems(
      [[UIPasteboard.typeAutomatic: key]],
      options: [.localOnly: true, .expirationDate: now.addingTimeInterval(lifetime)])
  }
}

/// The groups of four, laid out so that none breaks across two lines.
private struct RecoveryKeyText: View {
  let key: String

  private var groups: [String] {
    key.split { !$0.isLetter && !$0.isNumber }.map(String.init)
  }

  var body: some View {
    LazyVGrid(
      columns: [GridItem(.adaptive(minimum: width), spacing: 12, alignment: .leading)],
      alignment: .leading, spacing: 10
    ) {
      ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
        Text(group).font(.title3.monospaced()).fixedSize()
      }
    }
    .padding()
    .background(.fill.tertiary, in: RoundedRectangle(cornerRadius: 14))
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("Recovery key")
    .accessibilityValue(groups.map(Self.spelled).joined(separator: ", "))
  }

  @ScaledMetric(relativeTo: .title3) private var width: CGFloat = 58

  private static func spelled(_ group: String) -> String {
    group.map(String.init).joined(separator: " ")
  }
}

/// Where the user types a recovery key.
struct TypedRecoveryKey: View {
  let action: String
  let onSubmit: (String) async throws -> Void

  @State private var typed = ""
  @State private var failure: String?
  @State private var isWorking = false
  @FocusState private var isFocused: Bool

  var body: some View {
    Form {
      Section {
        TextField("Recovery key", text: $typed, axis: .vertical)
          .font(.body.monospaced())
          .lineLimit(3...8)
          .textInputAutocapitalization(.characters)
          .autocorrectionDisabled()
          .keyboardType(.asciiCapable)
          .focused($isFocused)
        if let failure { ProblemText(failure) }
      } footer: {
        Text("Spaces and dashes don't matter.")
      }
      Section {
        Button {
          Task { await submit() }
        } label: {
          HStack {
            Text(action)
            Spacer()
            if isWorking { ProgressView() }
          }
        }
        .disabled(typed.isEmpty || isWorking)
      }
    }
    .navigationBarTitleDisplayMode(.inline)
    .onAppear { isFocused = true }
    .onChange(of: typed) { failure = nil }
    .onDisappear { typed = "" }
  }

  private func submit() async {
    isWorking = true
    defer { isWorking = false }
    do {
      try await onSubmit(typed)
    } catch CloudHistory.RecoveryKeyError.notThatKey(let reason) {
      failure = reason
    } catch {
      failure = "That did not work. Check your connection and try again."
    }
  }
}
