import SwiftUI

/// The quick reactions at the top of a message's context menu. Choosing the
/// reaction already set removes it.
struct QuickReactions: View {
  private static let reactions = ["👍", "❤️", "😂"]

  let onReact: (String) -> Void

  var body: some View {
    ControlGroup {
      ForEach(Self.reactions, id: \.self) { reaction in
        Button {
          onReact(reaction)
        } label: {
          Text(reaction)
            .font(.title3)
        }
      }
    }
  }
}
