import Foundation
import PigeonClientSDK

/// One of the user's devices. It is kept after it was removed, because what it
/// sent is still the user's.
nonisolated struct OwnDevice: Identifiable, Equatable, Codable, Sendable {
  /// The device's member id.
  let id: Data
  var name: String
  var linkedBy: Data?
  let isThisDevice: Bool
  /// The client knows no date.
  let firstSeen: Date
  var isLinked: Bool
}

extension SessionManager {
  var otherOwnDevices: [OwnDevice] { ownDevices.filter { $0.isLinked && !$0.isThisDevice } }

  /// Whether the user is behind `member`, on this device or another.
  func isMine(_ member: Data) -> Bool {
    member == myID || ownDevices.contains { $0.id == member }
  }

  /// Whether this device sent `message`, and can tell what became of it.
  func isSentHere(_ message: ChatMessage) -> Bool {
    message.kept.map { $0.message.sender == myID.hexEncoded } ?? true
  }

  func refreshOwnDevices(from engine: any MessagingClientProtocol) throws {
    let current = try engine.linkedDevices()
    var updated = ownDevices
    for index in updated.indices { updated[index].isLinked = false }
    for device in current {
      guard let id = Data(hexEncoded: device.device) else { continue }
      let index =
        updated.firstIndex { $0.id == id }
        ?? {
          updated.append(OwnDevice(
            id: id, name: "", linkedBy: nil, isThisDevice: device.isThisDevice,
            firstSeen: Date(), isLinked: true))
          return updated.count - 1
        }()
      updated[index].name = DisplayName.sanitize(device.name)
      updated[index].linkedBy = device.linkedBy.flatMap(Data.init(hexEncoded:))
      updated[index].isLinked = true
    }
    guard updated != ownDevices else { return }
    ownDevices = updated
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// What a device calls itself. Nil for someone who has only one.
  func deviceName(of member: Data) -> String? {
    if let own = ownDevices.first(where: { $0.id == member }) {
      return own.name.isEmpty ? nil : own.name
    }
    return knownContact(member).flatMap { deviceName(of: member, in: $0.id) }
  }

  func deviceName(of member: Data, in person: Data) -> String? {
    guard person.isPersonID else { return nil }
    let person = try? engine?.person(personId: person.hexEncoded)
    let name = person?.devices.first { $0.memberId == member.hexEncoded }?.name ?? ""
    return name.isEmpty ? nil : DisplayName.sanitize(name)
  }

  /// How many people these devices belong to.
  func peopleCount(_ devices: some Sequence<Data>) -> Int {
    Set(devices.map { isMine($0) ? myID : currentChatID($0) }).count
  }
}
