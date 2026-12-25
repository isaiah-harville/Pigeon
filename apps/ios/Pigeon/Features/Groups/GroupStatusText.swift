import Foundation

extension SessionManager {
  func groupStatusText(_ status: GroupStatusEvent) -> String {
    switch status {
    case .created(let owner): return "\(groupMemberName(owner)) created the group"
    case .memberAdded(let actor, let subject):
      return "\(groupMemberName(actor)) added \(subjectName(subject, of: actor))"
    case .memberRemoved(let actor, let subject):
      return "\(groupMemberName(actor)) removed \(subjectName(subject, of: actor))"
    case .memberLeft(_, let subject): return "\(groupMemberName(subject)) left the group"
    case .adminPromoted(let actor, let subject):
      return "\(groupMemberName(actor)) made \(subjectName(subject, of: actor)) an admin"
    case .adminDemoted(let actor, let subject):
      return "\(groupMemberName(actor)) removed \(subjectName(subject, of: actor)) as admin"
    case .nameChanged(let actor, let name):
      return "\(groupMemberName(actor)) changed the group name to \(name)"
    case .meshChanged(let actor, let enabled):
      return "\(groupMemberName(actor)) turned local mesh \(enabled ? "on" : "off")"
    case .relayChanged(let actor, _): return "\(groupMemberName(actor)) changed the group relay"
    case .dissolved(let actor): return "\(groupMemberName(actor)) dissolved the group"
    case .inviteeNotAdded(let subject, let reason) where GroupStatusEvent.isAppTooOld(reason):
      return
        "\(groupMemberName(subject)) could not be added. Their Pigeon is too old for this group."
    case .inviteeNotAdded(let subject, let reason):
      return "\(groupMemberName(subject)) could not be added: \(reason)"
    case .deviceChanged(let device, let joined):
      let (name, isMine) = (groupMemberName(device), isMine(device))
      if joined {
        return isMine ? "You joined on another device" : "\(name) joined on another device"
      }
      return isMine
        ? "One of your devices left the group" : "One of \(name)’s devices left the group"
    case .deviceNotAdded(let device):
      return isMine(device)
        ? "The group is full, so one of your devices is not in it"
        : "The group is full, so one of \(groupMemberName(device))’s devices is not in it"
    }
  }

  /// A group of devices lists each of a person's devices.
  private func subjectName(_ subject: Data, of actor: Data) -> String {
    guard isMine(subject) else {
      let isSamePerson = currentChatID(subject) == currentChatID(actor)
      return isSamePerson ? "their other device" : groupMemberName(subject)
    }
    guard isMine(actor) else { return "you" }
    return subject == myID ? "this device" : "your other device"
  }
}
