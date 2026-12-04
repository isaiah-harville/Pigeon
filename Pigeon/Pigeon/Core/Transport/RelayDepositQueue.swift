import Foundation

extension RelayTransport {

  struct DepositQueue: Equatable {
    struct Deposit: Equatable {
      let requestID: String
      let recipient: Data
      let message: Data
    }

    private let bound: Int
    private(set) var deposits: [Deposit] = []

    init(bound: Int) { self.bound = max(1, bound) }

    var isEmpty: Bool { deposits.isEmpty }
    var count: Int { deposits.count }

    /// Evicts the oldest deposit past the bound so an unreachable recipient
    /// can't grow the queue without limit.
    mutating func enqueue(_ deposit: Deposit) {
      deposits.append(deposit)
      if deposits.count > bound {
        deposits.removeFirst(deposits.count - bound)
      }
    }

    /// The relay's envelope ID is not our request ID.
    @discardableResult
    mutating func acknowledge(requestID: String) -> Bool {
      guard let index = deposits.firstIndex(where: { $0.requestID == requestID }) else {
        return false
      }
      deposits.remove(at: index)
      return true
    }

    /// A socket write alone never removes a deposit; only `acknowledge` does.
    mutating func flush(_ send: (Deposit) -> Bool) {
      for deposit in deposits { _ = send(deposit) }
    }
  }
}
