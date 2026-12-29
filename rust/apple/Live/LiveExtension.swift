import ActivityKit
import OSLog
import SwiftUI
import WidgetKit

private let dashboardURL = URL(string: "coderim-preview://dashboard")

@main
struct LiveExtension: WidgetBundle {
    var body: some Widget { CodeRimActivity() }
}

private struct CodeRimActivity: Widget {
    private func render(_ context: ActivityViewContext<CodeRimActivityAttributes>) -> Card? {
        do { return try Client.card(context.state, stale: context.isStale) }
        catch {
            Logger(subsystem: "dev.coderim.CodeRim.RustPreview.Mobile.live", category: "LiveActivity")
                .error("Failed to project activity state")
            return nil
        }
    }

    var body: some WidgetConfiguration {
        ActivityConfiguration(for: CodeRimActivityAttributes.self) { context in
            let card = render(context)
            VStack(alignment: .leading, spacing: 9) {
                if let card {
                    HStack {
                        ProviderTitle(card: card, binding: context.attributes.connectionID)
                        Spacer()
                        ComputerTitle(card: card, binding: context.attributes.connectionID)
                    }
                    Content(card: card, binding: context.attributes.connectionID)
                } else {
                    Label("CodeRim", systemImage: "wifi.slash")
                }
            }
            .foregroundStyle(.white).padding(16).activityBackgroundTint(.black)
            .activitySystemActionForegroundColor(.white).widgetURL(dashboardURL)
        } dynamicIsland: { context in
            let card = render(context)
            let binding = context.attributes.connectionID
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    if let card {
                        ProviderTitle(card: card, binding: binding, besideSensor: true).padding(.leading, 6)
                    }
                    else { Label("CodeRim", systemImage: "wifi.slash") }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    if let card { ComputerTitle(card: card, binding: binding).padding(.trailing, 8) }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    if let card {
                        Content(card: card, binding: binding).padding(.horizontal, 8)
                            .padding(.bottom, 3).dynamicTypeSize(...DynamicTypeSize.large)
                    }
                }
            } compactLeading: {
                if let card { Rim(card: card, size: 18) }
                else { Image(systemName: "wifi.slash") }
            } compactTrailing: {
                if let card {
                    Text(card.remaining).font(.caption.bold()).monospacedDigit().foregroundStyle(card.tint)
                } else { Text("—") }
            } minimal: {
                if let card { Rim(card: card, size: 18) }
                else { Image(systemName: "wifi.slash") }
            }
            .widgetURL(dashboardURL).keylineTint(card?.tint ?? .white)
        }
    }
}

private struct Action<Label: View>: View {
    let item: Card.Control
    let binding: String
    @ViewBuilder let label: () -> Label
    var body: some View {
        Button(intent: IslandNavigationIntent(connectionID: binding, selection: item.command)) { label() }
            .buttonStyle(.plain).accessibilityLabel(item.spoken)
            .accessibilityAddTraits(item.selected == true ? .isSelected : [])
    }
}

private struct ProviderTitle: View {
    let card: Card
    let binding: String
    var besideSensor = false
    var body: some View {
        // The expanded island has a narrow column on each side of the
        // sensor. Preserve the provider name and the full-size picker target.
        HStack(spacing: besideSensor ? 4 : 7) {
            if !besideSensor { Rim(card: card, size: 25) }
            VStack(alignment: .leading, spacing: 1) {
                Text(card.provider).font(besideSensor ? .footnote.bold() : .subheadline.bold())
                    .foregroundStyle(besideSensor ? card.tint : .white)
                if let position = card.position { Text(position).font(.caption2).foregroundStyle(.secondary) }
            }
            if let picker = card.controls?.picker {
                Action(item: picker, binding: binding) {
                    Image(systemName: picker.icon ?? "chevron.down").font(.caption.bold())
                        .frame(width: 28, height: 28).background(.white.opacity(0.13), in: Circle())
                }
            }
        }.lineLimit(1).minimumScaleFactor(0.72).frame(maxWidth: 166, alignment: .leading)
    }
}

private struct ComputerTitle: View {
    let card: Card
    let binding: String
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: card.symbol)
            Text(card.device)
            if let item = card.controls?.device {
                Action(item: item, binding: binding) {
                    Image(systemName: item.icon ?? "arrow.right").font(.caption.bold())
                        .frame(width: 28, height: 28).background(.white.opacity(0.13), in: Circle())
                }
            }
        }
        .font(.caption).lineLimit(1).minimumScaleFactor(0.75).frame(maxWidth: 152, alignment: .trailing)
    }
}

private struct Content: View {
    let card: Card
    let binding: String
    var body: some View {
        if let controls = card.controls, controls.open {
            VStack(spacing: 4) {
                HStack(spacing: 5) {
                    ForEach(controls.choices) { item in
                        Action(item: item, binding: binding) {
                            VStack(spacing: 3) {
                                if let icon = item.icon { Image(systemName: icon) }
                                else { Text(item.name.prefix(1)).font(.body.bold()) }
                                Text(item.name).font(.caption2).minimumScaleFactor(0.65)
                            }
                            .frame(maxWidth: .infinity, minHeight: 50)
                            .background(.white.opacity(item.selected == true ? 0.22 : 0.08),
                                        in: RoundedRectangle(cornerRadius: 13))
                            .overlay(alignment: .topLeading) {
                                if item.pinned == true { Image(systemName: "pin.fill").font(.system(size: 8)).padding(5) }
                            }
                            .overlay(alignment: .topTrailing) {
                                if let phase = item.phase {
                                    Circle().fill(phase == "waiting" ? Color.orange : .mint)
                                        .frame(width: 6, height: 6).padding(6)
                                }
                            }
                        }
                    }
                }
                HStack {
                    Text(controls.caption).font(.caption2).foregroundStyle(.secondary)
                    Spacer()
                    ForEach(controls.actions) { item in
                        Action(item: item, binding: binding) {
                            Image(systemName: item.icon ?? "chevron.right").font(.caption)
                                .frame(width: 38, height: 25).background(.white.opacity(0.11), in: Capsule())
                        }
                    }
                }
            }.lineLimit(1).invalidatableContent()
        } else {
            VStack(spacing: 7) {
                HStack {
                    ForEach(Array(card.windows.enumerated()), id: \.offset) { _, reading in
                        VStack(alignment: .leading, spacing: 5) {
                            Text(reading.name).font(.caption2).foregroundStyle(.secondary)
                            Text(reading.value).font(.title3.bold()).monospacedDigit()
                            if let fraction = reading.fraction { ProgressView(value: fraction).tint(card.tint) }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                    VStack(alignment: .trailing, spacing: 3) {
                        Text("Today").font(.caption2).foregroundStyle(.secondary)
                        Text(card.today).font(.title3.bold()).monospacedDigit()
                    }.accessibilityElement(children: .ignore).accessibilityLabel(card.todaySpoken)
                }
                HStack(spacing: 5) {
                    Circle().fill(card.tint).frame(width: 6, height: 6)
                    Text(card.phase).font(.caption.bold())
                    if let first = card.sessions.first, !first.title.isEmpty {
                        Text(first.title).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if card.extra > 0 { Text("+\(card.extra)").font(.caption2) }
                    if let notice = card.notice { Text(notice).font(.caption2).foregroundStyle(.secondary) }
                }
            }.lineLimit(1).minimumScaleFactor(0.7)
        }
    }
}
