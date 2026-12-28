import CodeRimApple
import Foundation
import WidgetKit

enum WidgetKind: String, CaseIterable, Sendable {
    case overview = "CodexMeterUsageWidget"
    case limits = "CodexMeterLimitsWidget"
    case history = "CodexMeterHistoryWidget"
    case metric = "CodexMeterMetricWidget"

    var families: [WidgetFamily] {
        switch self {
        case .overview, .limits: [.systemSmall, .systemMedium, .systemLarge]
        case .history: [.systemMedium, .systemLarge]
        case .metric: [.systemSmall]
        }
    }
}

extension WidgetFamily {
    var bridgeKey: String {
        switch self {
        case .systemMedium: "medium"
        case .systemLarge: "large"
        default: "small"
        }
    }
}

struct WidgetOptions: Encodable, Sendable {
    let kind: String
    let family: String
    let provider: String
    let metric: String
    let now: Int64
    let zone: String
    let offset: Int
    let ko: Bool
    let source: String

    init(
        kind: WidgetKind, family: WidgetFamily, provider: String, metric: String = "automatic",
        now: Date = Date(), zone: TimeZone = .current, ko: Bool = Locale.current.language.languageCode == "ko",
        source: String = "store"
    ) {
        self.kind = kind.rawValue
        self.family = family.bridgeKey
        self.provider = provider
        self.metric = metric
        self.now = Int64(now.timeIntervalSince1970)
        self.zone = zone.identifier
        self.offset = zone.secondsFromGMT(for: now)
        self.ko = ko
        self.source = source
    }

    func load(_ body: Data = Data()) async throws -> WidgetPayload {
        try await AppleBridge.call(UInt32(CODERIM_WIDGET_TIMELINE), self, body: body, as: WidgetPayload.self)
    }
}

struct WidgetPayload: Decodable, Sendable {
    let provider: String
    let deepLink: URL
    let reloadAt: Int64
    let entries: [Reading]

    struct Reading: Decodable, Sendable {
        let date: Int64
        let state: String
        let updatedAt: Int64?
        let badge: String
        let mode: String
        let label: String
        let value: String
        let note: String
        let spokenValue: String
        let bars: [Double]
        let chartLabel: String
        let chartDates: [String]
        let historyStale: Bool
        let totals: [Total]
        let windows: [Limit]
        let extraWindows: Int
        let extraLabel: String
    }

    struct Total: Decodable, Sendable {
        let label: String
        let day: String?
        let value: String
        let spokenValue: String
        let cost: String?
    }

    struct Limit: Decodable, Sendable {
        let name: String
        let value: String
        let unit: String
        let detail: String?
        let spokenValue: String?
        let remaining: Double?
        let reset: Int64?
        let resetLabel: String?
        let resetTitle: String?
        let warning: String
    }

    var timeline: Timeline<UsageEntry> {
        let values = entries.map {
            UsageEntry(date: Date(timeIntervalSince1970: Double($0.date)), provider: provider, url: deepLink, reading: $0)
        }
        return Timeline(entries: values, policy: .after(Date(timeIntervalSince1970: Double(reloadAt))))
    }
}

struct UsageEntry: TimelineEntry, Sendable {
    var date: Date
    var provider: String
    var url: URL?
    var reading: WidgetPayload.Reading?
    static var unavailable: Self { Self(date: Date(), provider: "CodeRim Preview") }
}

extension WidgetOptions {
    func timeline() async -> Timeline<UsageEntry> {
        do {
            let contents = try await load()
            return contents.timeline
        } catch {
            // Keep the extension useful if its host and embedded ABI differ.
            return Timeline(entries: [.unavailable], policy: .after(Date().addingTimeInterval(300)))
        }
    }
}
