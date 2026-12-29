import SwiftUI

struct Rim: View {
    let card: Card
    let size: CGFloat
    var body: some View {
        let width = max(2, size * 0.085)
        ZStack {
            Circle().stroke(.secondary.opacity(0.23), lineWidth: width)
            if let fraction = card.fraction {
                Circle().trim(from: 0, to: fraction)
                    .stroke(card.tint, style: .init(lineWidth: width, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            if card.offline {
                Image(systemName: "wifi.slash").font(.system(size: size * 0.39))
            } else if size > 50 {
                Text(card.remaining).font(.system(size: size * 0.245, weight: .semibold, design: .rounded))
                    .minimumScaleFactor(0.7).lineLimit(1).padding(width)
            } else {
                Text(card.provider.prefix(1)).font(.system(size: size * 0.5, weight: .bold, design: .rounded))
            }
        }
        .frame(width: size, height: size)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(card.provider + " · " + card.phase)
        .accessibilityValue(card.remaining)
    }
}

extension Card {
    var tint: Color {
        switch tone {
        case "offline": .secondary
        case "waiting": .orange
        case "working": .mint
        default: Color(uiColor: .init { traits in
            if traits.userInterfaceStyle == .dark { return .systemCyan }
            return .init(red: 0.01, green: 0.48, blue: 0.53, alpha: 1)
        })
        }
    }
}
