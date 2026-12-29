import AppIntents
import SwiftUI
import WidgetKit

// Preserve the existing intent, parameter and AppEnum identities. WidgetKit
// metadata requires literal provider cases, generated from the Rust catalog.
enum CompanionWidgetMetric: String, CaseIterable, AppEnum {
    case automatic, todayTokens, todayCost, monthCost, credits
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Metric"
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .automatic: "Automatic", .todayTokens: "Today's tokens",
        .todayCost: "Today's estimated API cost", .monthCost: "30-day estimated API cost",
        .credits: "Credits or balance"
    ]
}

struct UsageWidgetConfiguration: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Usage provider"
    static let description = IntentDescription("Choose any provider supported by CodeRim.")
    @Parameter(title: "Provider", default: .codex) var provider: CompanionProviderID
}

struct MetricWidgetConfiguration: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Usage metric"
    @Parameter(title: "Provider", default: .codex) var provider: CompanionProviderID
    @Parameter(title: "Metric", default: .automatic) var metric: CompanionWidgetMetric
}

struct UsageProvider: AppIntentTimelineProvider {
    let kind: WidgetKind

    func placeholder(in context: Context) -> UsageEntry { .unavailable }

    func snapshot(for configuration: UsageWidgetConfiguration, in context: Context) async -> UsageEntry {
        await timeline(for: configuration, in: context).entries.first ?? .unavailable
    }

    func timeline(for configuration: UsageWidgetConfiguration, in context: Context) async -> Timeline<UsageEntry> {
        await WidgetOptions(kind: kind, family: context.family, provider: configuration.provider.rawValue).timeline()
    }
}

struct MetricProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> UsageEntry { .unavailable }

    func snapshot(for configuration: MetricWidgetConfiguration, in context: Context) async -> UsageEntry {
        await timeline(for: configuration, in: context).entries.first ?? .unavailable
    }

    func timeline(for configuration: MetricWidgetConfiguration, in context: Context) async -> Timeline<UsageEntry> {
        await WidgetOptions(
            kind: .metric, family: context.family, provider: configuration.provider.rawValue,
            metric: configuration.metric.rawValue
        ).timeline()
    }
}

struct WidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    let entry: UsageEntry

    var body: some View {
        WidgetCard(entry: entry, family: family)
            .containerBackground(.fill.tertiary, for: .widget)
            .widgetURL(entry.url)
    }
}

struct CodeRimUsageWidget: Widget {
    let kind = WidgetKind.overview
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind.rawValue, intent: UsageWidgetConfiguration.self,
                               provider: UsageProvider(kind: kind)) { WidgetEntryView(entry: $0) }
            .configurationDisplayName("CodeRim Overview")
            .description("Local tokens or your provider’s current limits.")
            .supportedFamilies(kind.families)
    }
}

struct CodeRimLimitsWidget: Widget {
    let kind = WidgetKind.limits
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind.rawValue, intent: UsageWidgetConfiguration.self,
                               provider: UsageProvider(kind: kind)) { WidgetEntryView(entry: $0) }
            .configurationDisplayName("CodeRim Usage")
            .description("Quota bars, balances and reset countdowns.")
            .supportedFamilies(kind.families)
    }
}

struct CodeRimHistoryWidget: Widget {
    let kind = WidgetKind.history
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind.rawValue, intent: UsageWidgetConfiguration.self,
                               provider: UsageProvider(kind: kind)) { WidgetEntryView(entry: $0) }
            .configurationDisplayName("CodeRim History")
            .description("Daily tokens, totals and estimated API costs.")
            .supportedFamilies(kind.families)
    }
}

struct CodeRimMetricWidget: Widget {
    let kind = WidgetKind.metric
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind.rawValue, intent: MetricWidgetConfiguration.self,
                               provider: MetricProvider()) { WidgetEntryView(entry: $0) }
            .configurationDisplayName("CodeRim Metric")
            .description("A token count, balance or cost estimate.")
            .supportedFamilies(kind.families)
    }
}

#if !WIDGET_SMOKE
@main
#endif
struct CodeRimWidgets: WidgetBundle {
    var body: some Widget {
        CodeRimLimitsWidget()
        CodeRimHistoryWidget()
        CodeRimMetricWidget()
        CodeRimUsageWidget()
    }
}
