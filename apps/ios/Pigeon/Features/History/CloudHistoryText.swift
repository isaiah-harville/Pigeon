import Foundation

extension CloudHistory.Problem {
  var text: String {
    switch self {
    case .signedOut: "Sign in to iCloud in Settings to keep your history there."
    case .waitingForKeys:
      "Waiting for your key from iCloud Keychain. Check that Passwords & Keychain is on."
    case .full: "Your iCloud storage is full."
    case .otherAccount:
      "This iPhone is signed in to another Apple Account. Copy your history there?"
    case .copyInOtherAccount:
      "Your history is in another Apple Account. Sign in to that account to delete it."
    case .connectionsOff:
      "Pigeon can't connect, so your history does not sync. Check that Connectivity is on in "
        + "Menu > Advanced Settings."
    case .erased:
      "Your history was deleted from iCloud. Upload it again, or turn this off?"
    case .notDeletedYet:
      "Pigeon could not delete all of your history from iCloud yet. It will try again."
    case .settingNotRead:
      "Pigeon could not read this setting, so iCloud history is off. Your messages are safe."
    case .settingNotSaved: "Pigeon could not save this setting. Nothing changed."
    case .phoneFull:
      "This iPhone is nearly full, so some photos and files are not in iCloud yet. "
        + "Your messages are."
    case .failed: "Pigeon could not sync your history. It will try again."
    }
  }
}

extension CloudHistory.RecoveryKeyError {
  var text: String {
    switch self {
    case .notThatKey(let reason): reason
    case .noBackup: "There is no backup in this iCloud account."
    case .signedOut: "Sign in to iCloud in Settings first."
    case .failed: "That did not work. Check your connection and try again."
    }
  }
}

extension CloudHistory {
  static let whatItDoes = """
    Pigeon encrypts your messages on this phone and keeps a copy in your iCloud. Your other \
    devices with the same Apple Account can read them. Apple can't, and neither can we. \
    Anyone who can use one of those devices can.

    \(sharedAccount)
    """

  static let sharedAccount =
    "People who share one Apple Account would share one history, and could read each other's "
    + "messages."

  /// What the next sync copies, before the user agrees to it.
  static func sizeWarning(files: HistoryFileSize, freeBytes: UInt64?) -> String {
    let start = "Your messages go to iCloud, and to your other devices from there."
    guard files.inICloud > 0 else { return start }
    let size = Int64(clamping: files.inICloud).formatted(.byteCount(style: .file))
    let more = Int64(clamping: files.onPhone).formatted(.byteCount(style: .file))
    let places =
      " So do your photos and files. They take \(size) in iCloud"
      + (files.onPhone > 0 ? ", and \(more) more on this iPhone." : ".")
    let hasRoom =
      files.onPhone == 0 || (freeBytes.map { $0 >= reserve + files.onPhone } ?? true)
    return start + places
      + (hasRoom ? "" : " This iPhone does not have room for all of them, so some will wait.")
  }
}
