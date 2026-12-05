import Foundation

extension PigeonCoreOutboundItem {
  /// Each routable 1:1 item in `items`, in order, with the relays and nearby
  /// leg `pigeon_client::route` picks for every client. An item goes to every
  /// relay on its recipient's latest card; `cardRelays` returns those for a
  /// contact's member id, or none for a member id that is not a contact.
  public static func pairwiseDeliveries(
    _ items: [PigeonCoreOutboundItem],
    contacts: [PigeonPairwiseContactState] = [],
    cardRelays: (Data) -> [String] = { _ in [] }
  ) -> [RoutedPairwiseDelivery] {
    routePairwiseItems(
      items: items.map { item in
        RoutedPairwiseItem(
          id: item.id, kind: item.kind.wireValue, relayUrl: item.relayURL,
          destination: item.destination, payload: item.payload, localOnly: item.localOnly)
      },
      contacts: contacts.map { contact in
        RoutedPairwiseContact(
          mailboxAddress: contact.mailboxAddress, opened: !contact.identity.isEmpty,
          cardRelays: cardRelays(contact.memberID))
      })
  }
}
