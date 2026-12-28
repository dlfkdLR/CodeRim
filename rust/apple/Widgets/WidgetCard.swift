import SwiftUI
import WidgetKit

/// The identical view is hosted by the extension and the offline renderer.
struct WidgetCard: View {
    let entry: UsageEntry
    let family: WidgetFamily

    private var large: Bool { family == .systemLarge }
    private var small: Bool { family == .systemSmall }
    private var stale: Bool { entry.reading?.state == "stale" }

    var body: some View {
        VStack(alignment: .leading, spacing: large ? 12 : 7) {
            HStack(alignment: .center, spacing: 5) {
                Image(systemName: "circle.dashed.inset.filled")
                    .imageScale(.small).foregroundStyle(.tint).accessibilityHidden(true)
                Text(entry.provider)
                    .font(.system(size: 12, weight: .semibold))
                    .layoutPriority(1)
                Spacer(minLength: 0)
                if let reading = entry.reading {
                    if reading.extraWindows > 0 {
                        Text("+\(reading.extraWindows)")
                            .foregroundStyle(.secondary)
                            .accessibilityLabel(reading.extraLabel)
                    }
                    if !reading.badge.isEmpty {
                        Text(reading.badge).foregroundStyle(stale ? Color.orange : .secondary)
                    }
                }
            }
            .font(.system(size: 9)).lineLimit(1).minimumScaleFactor(0.65)
            if let reading = entry.reading {
                switch reading.mode {
                case "limits":
                    limits(reading)
                case "history":
                    history(reading)
                case "metric", "tokens":
                    metric(reading)
                default:
                    empty(title: reading.label, message: reading.note)
                }
            } else {
                empty(title: "CodeRim", message: "Open CodeRim Preview to refresh usage.")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .tint(Color(red: 0.08, green: 0.64, blue: 0.54))
        .privacySensitive()
    }

    private func metric(_ value: WidgetPayload.Reading) -> some View {
        VStack(alignment: .leading, spacing: large ? 7 : 3) {
            Spacer(minLength: 0)
            Text(value.value)
                .font(.system(size: small ? 32 : 38, weight: .semibold, design: .rounded))
                .monospacedDigit().lineLimit(1).minimumScaleFactor(0.45)
                .accessibilityLabel(value.spokenValue.isEmpty ? value.value : value.spokenValue)
            Text(value.label).font(.system(size: 11, weight: .medium))
                .lineLimit(2).minimumScaleFactor(0.8)
            if !value.note.isEmpty {
                Text(value.note).font(.system(size: 10)).foregroundStyle(.secondary)
                    .lineLimit(2).minimumScaleFactor(0.8)
                    .accessibilityHidden(value.mode == "metric" && !value.spokenValue.isEmpty)
            }
            Spacer(minLength: 0)
            if !value.bars.isEmpty {
                chart(value).frame(height: 112)
            }
        }
    }

    private func chart(_ reading: WidgetPayload.Reading) -> some View {
        let bars = reading.bars
        return GeometryReader { geometry in
            HStack(alignment: .bottom, spacing: large ? 3 : 2) {
                ForEach(bars.indices, id: \.self) { index in
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(reading.historyStale ? Color.secondary.opacity(0.65) : Color.teal)
                        .frame(maxWidth: .infinity)
                        .frame(height: max(1, geometry.size.height * bars[index]))
                }
            }
            .frame(maxHeight: .infinity, alignment: .bottom)
        }
        .accessibilityElement(children: .ignore).accessibilityLabel(reading.chartLabel)
    }

    private func history(_ value: WidgetPayload.Reading) -> some View {
        VStack(alignment: .leading, spacing: large ? 9 : 4) {
            chart(value)
                .frame(minHeight: large ? 90 : 30, maxHeight: large ? 145 : 55)
            if large, let first = value.chartDates.first, let last = value.chartDates.last {
                HStack {
                    Text(first)
                    Spacer()
                    Text(last)
                }
                .font(.system(size: 10)).foregroundStyle(.secondary)
            }
            totals(value, compact: !large)
            Spacer(minLength: 0)
        }
    }

    private func totals(_ value: WidgetPayload.Reading, compact: Bool) -> some View {
        VStack(alignment: .leading, spacing: compact ? 3 : 9) {
            ForEach(value.totals.indices, id: \.self) { index in
                let row = value.totals[index]
                HStack {
                    Text(row.label).foregroundStyle(.secondary)
                    if let day = row.day { Text(day).foregroundStyle(.secondary) }
                    Spacer(minLength: 2)
                    Text(row.value).fontWeight(.semibold).accessibilityLabel(row.spokenValue)
                    if let cost = row.cost {
                        Text(cost).foregroundStyle(.secondary)
                            .frame(minWidth: compact ? 75 : 100, alignment: .trailing)
                    }
                }
                .font(.system(size: compact ? 11 : 13)).lineLimit(1).minimumScaleFactor(0.75)
                .monospacedDigit().accessibilityElement(children: .combine)
            }
            if !value.note.isEmpty {
                Text(value.note).font(.system(size: 9)).lineLimit(1).minimumScaleFactor(0.8)
                    .foregroundStyle(value.historyStale ? Color.orange : .secondary)
            }
        }
    }

    private func limits(_ reading: WidgetPayload.Reading) -> some View {
        let values = reading.windows
        let dense = large && values.count >= 4 && !reading.bars.isEmpty
        return VStack(spacing: large ? (dense ? 7 : 11) : 5) {
            ForEach(values.indices, id: \.self) { index in
                let item = values[index]
                let tint = barColor(item.remaining)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(item.name).foregroundStyle(.secondary)
                            .lineLimit(2).minimumScaleFactor(0.75)
                        Spacer(minLength: 1)
                        Text(item.value).fontWeight(.semibold).monospacedDigit().layoutPriority(1)
                            .accessibilityLabel(item.spokenValue ?? item.value)
                    }
                    .font(.system(size: large ? 13 : 11)).lineLimit(1).minimumScaleFactor(0.7)
                    if let remaining = item.remaining {
                        GeometryReader { geometry in
                            ZStack(alignment: .leading) {
                                Capsule().fill(.quaternary)
                                Capsule().fill(tint).frame(width: geometry.size.width * remaining / 100)
                            }
                        }
                        .frame(height: large ? 6 : 4)
                        .accessibilityHidden(true)
                    }
                    HStack(spacing: 3) {
                        Text(item.detail ?? item.unit).foregroundStyle(.secondary)
                            .lineLimit(2).minimumScaleFactor(0.8).multilineTextAlignment(.leading)
                            .accessibilityHidden(item.spokenValue != nil)
                        if !item.warning.isEmpty { Text(item.warning).foregroundStyle(tint) }
                        Spacer(minLength: 0)
                        if let reset = item.resetLabel {
                            Image(systemName: "arrow.clockwise").accessibilityLabel(item.resetTitle ?? "Reset")
                            Text(reset)
                        }
                    }
                    .font(.system(size: large ? 10 : 8)).lineLimit(1).minimumScaleFactor(0.75)
                }
                .accessibilityElement(children: .combine)
            }
            if !reading.bars.isEmpty {
                chart(reading).frame(minHeight: 24, maxHeight: dense ? 54 : 78)
            } else {
                Spacer(minLength: 0)
            }
            if !reading.totals.isEmpty {
                totals(reading, compact: true)
            }
        }
    }

    private func barColor(_ remaining: Double?) -> Color {
        guard !stale, let remaining else { return .secondary }
        return remaining <= 10 ? .red : remaining <= 25 ? .orange : .teal
    }

    private func empty(title: String, message: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Spacer(minLength: 0)
            Text(title).font(.system(size: 14, weight: .semibold, design: .rounded)).lineLimit(2)
            Text(message).font(.system(size: 11)).foregroundStyle(.secondary)
                .lineLimit(small ? 3 : 4).minimumScaleFactor(0.8)
            Spacer(minLength: 0)
        }
    }
}
