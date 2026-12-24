// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import Foundation
import PigeonClientSDK

/// How history looks in CloudKit. Apple can read every name and field here
/// unless the user turned on Advanced Data Protection.
enum CloudRecord {
  static let entryType = "PigeonHistoryEntry"
  static let mediaType = "PigeonHistoryMedia"
  static let recoveryType = "PigeonHistoryRecovery"
  static let entryFields = [keyField, sealedField]
  private static let keyField = "key"
  private static let sealedField = "sealed"
  private static let fileField = "file"
  /// More than any sealed piece of an attachment.
  private static let maxMediaBytes = 2 * 1024 * 1024

  static func entryID(_ name: Data, in zone: CKRecordZone.ID) -> CKRecord.ID {
    CKRecord.ID(recordName: name.hex, zoneID: zone)
  }

  static func mediaID(_ id: Data, in zone: CKRecordZone.ID) -> CKRecord.ID {
    CKRecord.ID(recordName: "media-\(id.hex)", zoneID: zone)
  }

  static func record(of entry: HistoryEntry, in zone: CKRecordZone.ID) -> CKRecord {
    let record = CKRecord(recordType: entryType, recordID: entryID(entry.name, in: zone))
    record[keyField] = entry.keyId
    record[sealedField] = entry.bytes
    return record
  }

  /// `nil` for attachments, and for anything else no client put there.
  static func entry(_ record: CKRecord) -> HistoryEntry? {
    guard record.recordType == entryType,
      let name = Data(hex: record.recordID.recordName),
      let key = record[keyField] as? Data,
      let sealed = record[sealedField] as? Data
    else { return nil }
    return HistoryEntry(name: name, keyId: key, bytes: sealed)
  }

  static func record(of copy: RecoveryCopy, in zone: CKRecordZone.ID) -> CKRecord {
    let record = CKRecord(recordType: recoveryType, recordID: entryID(copy.name, in: zone))
    record[sealedField] = copy.bytes
    return record
  }

  static func recoveryCopy(_ record: CKRecord) -> RecoveryCopy? {
    guard record.recordType == recoveryType,
      let name = Data(hex: record.recordID.recordName),
      let sealed = record[sealedField] as? Data
    else { return nil }
    return RecoveryCopy(name: name, bytes: sealed)
  }

  static func record(ofMedia id: Data, at file: URL, in zone: CKRecordZone.ID) -> CKRecord {
    let record = CKRecord(recordType: mediaType, recordID: mediaID(id, in: zone))
    record[fileField] = CKAsset(fileURL: file)
    return record
  }

  static func media(in record: CKRecord) throws -> Data? {
    guard let file = (record[fileField] as? CKAsset)?.fileURL else { return nil }
    let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    return size > maxMediaBytes ? nil : try Data(contentsOf: file)
  }
}

/// Apple's guidelines for one request are 400 records and 2 MB. The server can
/// ask for less, and then the store splits the request.
enum CloudLimits {
  static let page = 100
  private static let records = 200
  private static let bytes = 1_500_000

  static func batches(of all: [CKRecord]) -> [[CKRecord]] {
    var batches: [[CKRecord]] = []
    var size = 0
    for record in all {
      let added = record.allKeys().reduce(0) { $0 + ((record[$1] as? Data)?.count ?? 0) }
      if let last = batches.last, last.count < records, size + added <= bytes {
        batches[batches.count - 1].append(record)
        size += added
      } else {
        batches.append([record])
        size = added
      }
    }
    return batches
  }
}
