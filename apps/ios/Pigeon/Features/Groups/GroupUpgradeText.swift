import Foundation

/// What the app says about replacing an older group.
nonisolated enum GroupUpgradeText {
  static func question(waitingFor names: [String]) -> String {
    let promise =
      "A new group with the same name and people takes its place, and everyone's devices work in "
      + "it. Old messages stay in this one, and nobody can write here afterwards. Invite links "
      + "stop working."
    guard let waiting = waiting(for: names, limit: allNames) else { return promise }
    return promise + "\n\n" + waiting + " Until then, everyone goes on in this group."
  }

  /// Settings list everyone. A chat has room for a few names.
  static let allNames = Int.max
  static let namesInChat = 4

  private static func list(_ names: [String], limit: Int) -> String {
    guard names.count > limit else { return names.formatted() }
    return (names.prefix(limit - 1) + ["\(names.count - limit + 1) others"]).formatted()
  }

  static func waiting(for names: [String], limit: Int) -> String? {
    guard !names.isEmpty else { return nil }
    return
      "The new group waits for \(list(names, limit: limit)). Their Pigeon is too old for it or "
      + "has not answered yet."
  }

  static func leftOut(people: [String], devices: [String], limit: Int) -> String? {
    let left = people + devices
    return left.isEmpty ? nil : "Not in the new group: \(list(left, limit: limit))"
  }

  static func replaced(hasNewGroup: Bool) -> String {
    let note = "A new group took this one's place. Nobody can write here any more."
    guard !hasNewGroup else { return note }
    return note
      + " The new group shows up in your chats once this phone is in it. If that takes long, ask "
      + "an admin to add you."
  }

  static func started(by owner: String, isMine: Bool) -> String {
    let start = isMine ? "You are" : "\(owner) is"
    return start + " replacing this group with a new one. Until it is there, go on writing here."
  }
}
