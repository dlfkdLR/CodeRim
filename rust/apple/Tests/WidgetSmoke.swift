import AppKit
import AppIntents
import CodeRimApple
import SwiftUI
import WidgetKit

enum SmokeError: Error { case failed(String) }

func require(_ condition: Bool, _ message: String) throws {
    if !condition { throw SmokeError.failed(message) }
}

@main
struct WidgetSmoke {
    static let date = Date(timeIntervalSince1970: 1_768_478_400)
    static let zone = TimeZone(identifier: "UTC")!

    @MainActor
    static func render(_ entry: UsageEntry, family: WidgetFamily, dark: Bool, url: URL) throws {
        let width: CGFloat = family == .systemSmall ? 170 : 364
        let height: CGFloat = family == .systemLarge ? 382 : 170
        let card = WidgetCard(entry: entry, family: family)
            .padding(16)
            .frame(width: width, height: height)
            .background(dark ? Color(white: 0.12) : .white)
            .environment(\.colorScheme, dark ? .dark : .light)
        let renderer = ImageRenderer(content: card)
        renderer.scale = 2
        guard let pixel = renderer.cgImage else { throw SmokeError.failed("Could not render widget") }
        try require(pixel.width == Int(width * 2) && pixel.height == Int(height * 2), "Widget dimensions")
        guard let png = NSBitmapImageRep(cgImage: pixel).representation(using: .png, properties: [:]),
              png.count > 2_000 else { throw SmokeError.failed("No rendered widget content") }
        try png.write(to: url, options: .withoutOverwriting)
    }

    static func read(
        _ kind: WidgetKind, _ family: WidgetFamily, _ payload: Data, metric: String = "automatic", ko: Bool = false
    ) async throws -> WidgetPayload {
        try await WidgetOptions(
            kind: kind, family: family, provider: "codex", metric: metric,
            now: date, zone: zone, ko: ko, source: "payload"
        ).load(payload)
    }

    static func verifySelection() throws {
        let actual = [CodeRimUsageWidget().kind, CodeRimLimitsWidget().kind,
                      CodeRimHistoryWidget().kind, CodeRimMetricWidget().kind]
        let selections = [
            ("CodexMeterUsageWidget", "codex", "automatic"),
            ("CodexMeterLimitsWidget", "claude", "automatic"),
            ("CodexMeterHistoryWidget", "claude", "automatic"),
            ("CodexMeterMetricWidget", "ollama-local", "credits")
        ]
        func restore(_ available: [WidgetKind]) -> [String] {
            selections.compactMap { kind, id, choice in
                guard available.contains(where: { $0.rawValue == kind }),
                      let provider = CompanionProviderID(rawValue: id),
                      let metric = CompanionWidgetMetric(rawValue: choice) else { return nil }
                return [kind, provider.rawValue, metric.rawValue].joined(separator: "/")
            }
        }
        try require(restore(actual) == selections.map { [$0.0, $0.1, $0.2].joined(separator: "/") },
                    "Widget configuration identity did not survive")
        for removed in [WidgetKind.overview, .limits] {
            try require(restore(actual.filter { $0 != removed }).count == 3, "Missing ID test")
        }
        try require(CompanionProviderID.allCases.count == 70, "Provider case count")
        try require(CompanionWidgetMetric.allCases.count == 5, "Metric count")
    }

    static func verifyFFI() throws {
        let handle = coderim_apple_v1_begin()
        try require(handle != 0 && coderim_apple_v1_version() == 1, "Bridge v1")
        try require(coderim_apple_v1_cancel(handle) == CODERIM_OK, "Cancel")
        let result = coderim_apple_v1_call(handle, UInt32(CODERIM_WIDGET_TIMELINE), nil, 0, nil, 0)
        try require(result.status == CODERIM_CANCELLED && result.data == nil, "Cancelled buffer")
        try require(coderim_apple_v1_release(handle) == CODERIM_OK, "Release")
        try require(coderim_apple_v1_release(handle) == CODERIM_INVALID_HANDLE, "Duplicate release")
    }

    @MainActor
    static func main() async throws {
        _ = NSApplication.shared.setActivationPolicy(.prohibited)
        let fixture = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
        let out = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        try verifyFFI()
        try verifySelection()
        var rendered = 0
        for kind in WidgetKind.allCases {
            for family in kind.families {
                let payload = try await read(kind, family, fixture)
                let timeline = payload.timeline
                try require(timeline.entries.count == 16, "Timeline count")
                let destination: String = switch kind {
                case .overview: "overview"
                case .limits, .metric: "limits"
                case .history: "history"
                }
                let path = "coderim-preview://usage/\(destination)/codex"
                try require(payload.deepLink.absoluteString == path, "Invalid route for \(kind)")
                try require(timeline.entries.allSatisfy { $0.url?.absoluteString == path }, "Timeline lost route")
                try require(timeline.entries.first?.date == date, "Fixture time")
                try require(timeline.entries.first?.reading?.state == "ready", "Fresh timeline entry")
                try require(timeline.entries.last?.reading?.state == "stale", "Timeline expiry")
                let first = payload.entries[0]
                if kind == .limits {
                    try require(first.extraWindows == (family == .systemLarge ? 0 : 1), "Omitted quota count")
                    let expected = family == .systemLarge ? 2 : (family == .systemMedium ? 1 : 0)
                    try require(first.totals.count == expected, "Usage widget lost the local summary")
                    if family == .systemLarge {
                        try require(first.bars.count == 30 && first.totals[1].cost?.hasPrefix("≥") == true,
                                    "Usage history or incomplete API estimate missing")
                        try require(payload.entries[15].historyStale, "History expiry lost")
                    }
                }
                if kind == .history && family == .systemLarge {
                    try require(first.chartDates == ["Dec 17", "Jan 15"], "History dates")
                    try require(first.totals.last?.day != nil && first.chartLabel.contains("tokens"), "Peak and chart label")
                }
                for (index, dark) in [(0, false), (15, true)] {
                    let entry = timeline.entries[index]
                    let name = "\(kind.rawValue)-\(family.bridgeKey)-\(dark ? "dark" : "light").png"
                    try render(entry, family: family, dark: dark, url: out.appendingPathComponent(name))
                    rendered += 1
                }
            }
        }
        try require(rendered == 18, "Unexpected family coverage")
        for metric in CompanionWidgetMetric.allCases {
            let payload = try await read(.metric, .systemSmall, fixture, metric: metric.rawValue, ko: true)
            let entry = payload.timeline.entries[0]
            try require(entry.reading?.value.isEmpty == false, "Missing metric")
            let page = switch metric.rawValue {
            case "todayTokens", "todayCost": "today"
            case "monthCost": "history"
            default: "limits"
            }
            try require(entry.url?.absoluteString == "coderim-preview://usage/\(page)/codex", "Metric route")
            if metric.rawValue == "credits" {
                try require(entry.reading?.label == "잔액 · USD", "Missing Korean balance label")
            }
            try render(entry, family: .systemSmall, dark: false,
                       url: out.appendingPathComponent("metric-\(metric.rawValue)-ko.png"))
        }
        for (source, state) in [("missing", "unavailable"), ("accessDenied", "accessDenied")] {
            let payload = try await WidgetOptions(
                kind: .overview, family: .systemSmall, provider: "codex",
                now: date, zone: zone, source: source
            ).load()
            try require(payload.entries[0].state == state, "Unexpected file error")
            try render(payload.timeline.entries[0], family: .systemSmall, dark: false,
                       url: out.appendingPathComponent("\(state).png"))
        }
        print("PASS Swift WidgetKit projection, 4 kinds, 9 sizes, 70 providers, 5 metrics, 25 captures, ABI cancellation")
    }
}
