import PigeonClientSDK
import UIKit

/// Old messages that one of the user's devices sends to another, without iCloud.
struct OldMessages: Equatable {
  /// Devices that want this one's messages.
  var approvals: [DeviceApproval] = []
  /// What this device shows while it waits, for each device it asked.
  var codes: [HistoryCode] = []
  var transfers: [HistoryTransfer] = []

  var unanswered: [DeviceApproval] { approvals.filter { $0.status == .waiting } }

  func transfer(_ direction: HistoryDirection, with device: String) -> HistoryTransfer? {
    transfers.first { $0.direction == direction && $0.device == device }
  }
}

extension SessionManager {
  private static let betweenReads: Duration = .seconds(1)

  /// Only an older device can have what this one lacks, and each sends it once.
  var canAskForOldMessages: Bool {
    ownDevices.contains { $0.isThisDevice && $0.isLinked }
      && ownDevices.prefix { !$0.isThisDevice }.contains { older in
        older.isLinked
          && oldMessages.transfer(.receiving, with: older.id.hexEncoded)?.isFinished != true
      }
  }

  func refreshOldMessages(from engine: any MessagingClientProtocol) throws {
    guard linksDevices else { return }
    let current = OldMessages(
      approvals: try engine.pendingApprovals(), codes: try engine.historyCodes(),
      transfers: try engine.historyTransfers())
    if oldMessages != current { oldMessages = current }
  }

  /// The other device asks the user before it sends anything.
  func askForOldMessages() -> Bool {
    let model = UIDevice.current.model
    let isAsked = command { try $0.askForOldMessages(name: myName, model: model) }
    absorbEngineEvents()
    return isAsked
  }

  /// `code` is the one that was on screen when the user said it matches. False
  /// if it is not the device's code any more.
  func approveOldMessages(for device: String, code: String) -> Bool {
    let isApproved = command { try $0.approveHistory(device: device, code: code) }
    absorbEngineEvents()
    return isApproved
  }

  func declineOldMessages(for device: String) -> Bool {
    let isDeclined = command { try $0.declineHistory(device: device) }
    absorbEngineEvents()
    return isDeclined
  }

  /// The client has filed them. They come in many parts, and each reading goes
  /// over all chats, so parts that come together are read together.
  func showOldMessages() {
    hasUnshownOldMessages = true
    guard oldMessagesReader == nil else { return }
    oldMessagesReader = Task { [weak self] in
      while let self, self.hasUnshownOldMessages {
        self.hasUnshownOldMessages = false
        do { try await self.showImportedHistory() } catch {
          self.note(self.isPersistenceHealthy ? .coreUnavailable : .persistenceFailed)
        }
        try? await Task.sleep(for: Self.betweenReads)
      }
      self?.oldMessagesReader = nil
    }
  }
}
