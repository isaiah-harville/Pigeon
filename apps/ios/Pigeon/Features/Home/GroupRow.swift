import PigeonClientSDK
import PigeonFFI
import SwiftUI

struct GroupRow: View {
  @Environment(SessionManager.self) private var session
  let group: PigeonGroupState

  private var latest: GroupChatEntry? {
    session.groupConversations[group.groupID]?.visibleMessages.last
  }

  var body: some View {
    HStack(spacing: 14) {
      Avatar(mark: .group, seed: group.groupID, size: 52)
      VStack(alignment: .leading, spacing: 3) {
        HStack {
          Text(group.name).font(.headline).lineLimit(1)
          Spacer()
          if let date = latest?.date {
            Text(date, style: Calendar.current.isDateInToday(date) ? .time : .date)
              .font(.caption).foregroundStyle(.secondary)
          }
        }
        HStack(spacing: 5) {
          Image(systemName: "lock.shield.fill").font(.caption2).foregroundStyle(.green)
          Text(preview).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
          Spacer(minLength: 4)
          ChatRowBadges(conversation: .group(group.groupID))
        }
        if session.groupRelayCapacityLimited.contains(group.groupID) {
          Text("Relay full · retrying")
            .font(.caption).foregroundStyle(.orange)
        } else if session.pendingGroupRegistrationIDs.contains(group.groupID) {
          Text("Registering with relay")
            .font(.caption).foregroundStyle(.secondary)
        }
      }
    }
    .padding(.vertical, 2)
  }

  private var preview: String {
    guard let latest else { return "MLS encrypted · \(group.memberIdentities.count) members" }
    switch latest.content {
    case .message(let text, _):
      return (latest.mine ? "You: " : "")
        + session.groupMessageText(latest, text: latest.attachments.previewLine(text: text))
    case .deleted: return "You deleted this message"
    case .deletedForEveryone: return ChatMessage.deletedForEveryoneText
    case .status: return "Group membership updated"
    case .securityWarning: return "Security warning"
    }
  }
}
