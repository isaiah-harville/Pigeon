import SwiftUI

/// Mute choices for a chat's menu: the durations while unmuted, Unmute while
/// muted.
struct MuteMenu: View {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID

  var body: some View {
    if let until = session.mutedUntil(conversation) {
      Button {
        session.unmute(conversation)
      } label: {
        Label("Unmute", systemImage: "bell")
        Text(MuteLabel.text(until: until, now: Date()))
      }
    } else {
      Menu {
        ForEach(MuteDuration.allCases) { duration in
          Button(duration.title) { session.mute(conversation, for: duration) }
        }
      } label: {
        Label("Mute", systemImage: "bell.slash")
      }
    }
  }
}

/// The Notifications row of a chat's settings form.
struct MuteSettingsSection: View {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID

  var body: some View {
    Section {
      if let until = session.mutedUntil(conversation) {
        LabeledContent {
          Button("Unmute") { session.unmute(conversation) }
        } label: {
          Label(MuteLabel.text(until: until, now: Date()), systemImage: "bell.slash.fill")
        }
      } else {
        Menu {
          ForEach(MuteDuration.allCases) { duration in
            Button(duration.title) { session.mute(conversation, for: duration) }
          }
        } label: {
          Label("Mute", systemImage: "bell.slash")
        }
      }
    } header: {
      Text("Notifications")
    } footer: {
      Text(
        "No sound or banner; unread messages still count. While Pigeon is closed, "
          + "any message shows a generic alert.")
    }
  }
}

enum MuteLabel {
  static func text(until: Date, now: Date) -> String {
    guard until != .distantFuture else { return "Muted" }
    let time = until.formatted(date: .omitted, time: .shortened)
    if Calendar.current.isDate(until, inSameDayAs: now) { return "Muted until \(time)" }
    return "Muted until \(until.formatted(date: .abbreviated, time: .shortened))"
  }
}
