import CodeRimUsageCore
import Foundation
import Combine
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum SettingsUsageGrouping: String, CaseIterable, Identifiable {
    case tokenType, model
    var id: Self { self }
    var title: String { self == .tokenType ? "By token type" : "By model" }
}

/// Presentation only: never combines account totals with unattributed local data.
struct SettingsUsageSeries: Identifiable {
    let id: String
    let title: String
    let tokens: Int64
}

struct SettingsUsagePoint: Identifiable {
    let date: Date
    let seriesID: String
    let title: String
    let tokens: Int64
    var id: String { "\(date.timeIntervalSince1970)|\(seriesID)" }
}

struct UsageAnalyticsPresentation {
    let snapshot: AnalyticsSnapshot
    let grouping: SettingsUsageGrouping
    let showsCachedInput: Bool

#if CODERIM_RUST_ACCOUNTING
    private let projection: RustAnalyticsProjection

    init(snapshot: AnalyticsSnapshot, grouping: SettingsUsageGrouping, showsCachedInput: Bool) {
        self.snapshot = snapshot
        self.grouping = grouping
        self.showsCachedInput = showsCachedInput
        projection = RustAnalyticsProjection(models: snapshot.models, grouping: grouping, showsCachedInput: showsCachedInput)
    }
#endif

    var series: [SettingsUsageSeries] {
#if CODERIM_RUST_ACCOUNTING
        if let series = projection.series(models: snapshot.models, usage: snapshot.usage) { return series }
#endif
        return series(usage: snapshot.usage, models: snapshot.models)
    }

    var points: [SettingsUsagePoint] {
#if CODERIM_RUST_ACCOUNTING
        if let points = projection.points(buckets: snapshot.buckets) { return points }
#endif
        return snapshot.buckets.flatMap { bucket in
            series(usage: bucket.usage, models: bucket.models).map {
                SettingsUsagePoint(date: bucket.start, seriesID: $0.id, title: $0.title, tokens: $0.tokens)
            }
        }
    }

    func series(for bucket: UsageBucket?) -> [SettingsUsageSeries] {
        guard let bucket else { return series }
#if CODERIM_RUST_ACCOUNTING
        if let series = projection.series(models: bucket.models) { return series }
#endif
        return series(usage: bucket.usage, models: bucket.models)
    }

    func bucket(at date: Date?) -> UsageBucket? {
        guard let date else { return nil }
        // Charts selects a position within the whole displayed day, including
        // the unfinished part of today's bar after the last recorded event.
        return snapshot.buckets.first {
            date >= $0.start && (date < $0.end || ($0.id == snapshot.buckets.last?.id && date == $0.end))
        }
    }

    /// Counts follow the displayed order. IDs use Swift equality, including
    /// canonical spellings and the fallback name for a missing model.
    static func modelSessionCounts(for models: [ModelUsageSummary], in sessions: [SessionUsageSummary]) -> [Int] {
        guard !models.isEmpty else { return [] }
        guard !sessions.isEmpty else { return Array(repeating: 0, count: models.count) }
        // For short lists a direct count costs less than building a string index.
        if models.count < 8 || sessions.count < 4 {
            return models.map { model in
                var count = 0
                for session in sessions where session.models.contains(where: { $0.id == model.id }) {
                    count += 1
                }
                return count
            }
        }
        // A model can appear more than once in a session. Track row positions
        // because distinct rows can also share the same session ID.
        struct Membership {
            var last = -1
            var count = 0

            mutating func visit(_ session: Int) {
                guard session != last else { return }
                last = session
                count += 1
            }
        }
        var counts: [String: Membership] = [:]
        counts.reserveCapacity(min(models.count, sessions.count))
        for (index, session) in sessions.enumerated() {
            for model in session.models {
                counts[model.id, default: Membership()].visit(index)
            }
        }
        return models.map { counts[$0.id]?.count ?? 0 }
    }

    static func rankedSessions(_ sessions: [SessionUsageSummary]) -> [SessionUsageSummary] {
        sessions.sorted {
            if $0.usage.totalTokens != $1.usage.totalTokens {
                return $0.usage.totalTokens > $1.usage.totalTokens
            }
            return $0.id < $1.id
        }
    }

    /// A search still reports every match. Only the visible rows need ranking and copying.
    static func visibleSessions(_ sessions: [SessionUsageSummary], query: String, limit: Int,
                                search: AnalyticsSessionSearch = AnalyticsSessionSearch())
        -> (rows: [SessionUsageSummary], count: Int) {
        // Swift String.< on some canonically related ID spellings yields neither direction
        // even when == is false. Only the original stable sort of the whole input reproduces
        // that ordering. The persisted digest IDs follow the ASCII fast path.
        if search.needsPublicSort(sessions) {
            let found = search.sessions(rankedSessions(sessions), query: query, limit: limit)
            return (found.rows, found.count)
        }
        let matches = search.sessions(sessions, query: query, limit: .max).rows
        let keep = min(max(limit, 0), matches.count)
        guard keep > 0 else { return ([], matches.count) }
        guard matches.count > 1 else { return (matches, matches.count) }
        #if CODERIM_RUST_ACCOUNTING
        if let count = UInt32(exactly: matches.count) {
            let totals = matches.map { $0.usage.totalTokens }
            var indices = [UInt32](repeating: 0, count: keep)
            matches.withUnsafeBufferPointer { buffer in
                cr_rank_settings_sessions(totals, count, &indices, UInt32(keep), buffer.baseAddress,
                    { context, a, b in
                        let rows = context!.assumingMemoryBound(to: SessionUsageSummary.self)
                        let lhs = rows[Int(a)].id, rhs = rows[Int(b)].id
                        return lhs == rhs ? 0 : (lhs < rhs ? -1 : 1)
                    })
            }
            return (indices.map { matches[Int($0)] }, matches.count)
        }
        #endif
        return (Array(rankedSessions(matches).prefix(keep)), matches.count)
    }

    static func matchingSessions(_ sessions: [SessionUsageSummary], query: String) -> [SessionUsageSummary] {
        AnalyticsSessionSearch().sessions(sessions, query: query, limit: .max).rows
    }

    static func matchingIndexedChats(_ chats: [IndexedChatUsage], query: String) -> [IndexedChatUsage] {
        AnalyticsSessionSearch().indexedChats(chats, query: query, limit: .max).rows
    }

    private func series(usage: TokenUsage, models: [ModelUsageSummary]) -> [SettingsUsageSeries] {
        if grouping == .tokenType {
            if showsCachedInput {
                // Cached input is a subset of Input, so the stack must subtract it.
                // A malformed snapshot can also reach this path after Rust rejects the difference.
                let delta = usage.inputTokens.subtractingReportingOverflow(usage.cachedInputTokens)
                let uncached = delta.overflow ? (usage.inputTokens < 0 ? 0 : Int64.max) : max(0, delta.partialValue)
                return [
                    .init(id: "input", title: "Uncached input", tokens: uncached),
                    .init(id: "cached", title: "Cached input", tokens: usage.cachedInputTokens),
                    .init(id: "output", title: "Output", tokens: usage.outputTokens)
                ]
            }
            return [
                .init(id: "input", title: "Input", tokens: usage.inputTokens),
                .init(id: "output", title: "Output", tokens: usage.outputTokens)
            ]
        }
        let leading = chartLeaders(snapshot.models)
        let leadingIDs = Set(leading.map(\.id))
        var result = leading.map { model in
            SettingsUsageSeries(id: "model:\(model.id)", title: model.displayName,
                                tokens: models.first { $0.id == model.id }?.usage.totalTokens ?? 0)
        }
        if snapshot.models.count > leading.count {
            let other = models.filter { !leadingIDs.contains($0.id) }
                .reduce(TokenUsage.zero) { $0.adding($1.usage) }
            result.append(.init(id: "other-models", title: "Other models", tokens: other.totalTokens))
        }
        return result
    }
}


// Keep Swift's label ordering on ties. Sort small keys so we compute each
// total once and copy only the models needed for the legend.
private func chartLeaders(_ models: [ModelUsageSummary]) -> [ModelUsageSummary] {
    let keys = models.indices.map { (index: $0, total: models[$0].usage.totalTokens) }
    return keys.sorted {
        if $0.total != $1.total { return $0.total > $1.total }
        return models[$0.index].id < models[$1.index].id
    }.prefix(5).map { models[$0.index] }
}

#if CODERIM_RUST_ACCOUNTING
/// The chart uses Swift's canonical string equality for IDs and its ordering for
/// tied labels. Rust needs only numeric counters and their five possible slots.
private struct RustAnalyticsProjection {
    struct Label {
        let id: String
        let title: String
        let column: Int
    }

    let labels: [Label]
    let masks: [String: UInt8]
    let mode: UInt8

    init(models: [ModelUsageSummary], grouping: SettingsUsageGrouping, showsCachedInput: Bool) {
        if grouping == .model {
            mode = 2
            let leading = chartLeaders(models)
            var labels: [Label] = []
            var masks: [String: UInt8] = [:]
            for (index, model) in leading.enumerated() {
                labels.append(Label(id: "model:\(model.id)", title: model.displayName, column: index))
                masks[model.id, default: 0] |= 1 << index
            }
            if models.count > leading.count {
                labels.append(Label(id: "other-models", title: "Other models", column: 5))
            }
            self.labels = labels
            self.masks = masks
        } else {
            masks = [:]
            mode = showsCachedInput ? 1 : 0
            labels = showsCachedInput
                ? [Label(id: "input", title: "Uncached input", column: 0), Label(id: "cached", title: "Cached input", column: 1),
                   Label(id: "output", title: "Output", column: 2)]
                : [Label(id: "input", title: "Input", column: 0), Label(id: "output", title: "Output", column: 1)]
        }
    }

    func series(models: [ModelUsageSummary], usage: TokenUsage? = nil) -> [SettingsUsageSeries]? {
        let stack = stack(models: models, usage: usage)
        guard stack.valid != 0 else { return nil }
        return labels.map { SettingsUsageSeries(id: $0.id, title: $0.title, tokens: stack[$0.column]) }
    }

    func points(buckets: [UsageBucket]) -> [SettingsUsagePoint]? {
        var points: [SettingsUsagePoint] = []
        points.reserveCapacity(buckets.count * labels.count)
        for bucket in buckets {
            let stack = stack(models: bucket.models, usage: nil)
            guard stack.valid != 0 else { return nil }
            for label in labels {
                points.append(SettingsUsagePoint(date: bucket.start, seriesID: label.id, title: label.title,
                                                 tokens: stack[label.column]))
            }
        }
        return points
    }

    private func stack(models: [ModelUsageSummary], usage: TokenUsage?) -> cr_chart_stack {
        // The range summary supplies an independent total. Individual buckets
        // derive it by folding their model rows in the original order.
        if mode != 2, let usage {
            var row = cr_chart_row(input: usage.inputTokens, cached: usage.cachedInputTokens,
                                   output: usage.outputTokens, model_slots: 0)
            return cr_project_chart_stack(&row, 1, mode)
        }
        if models.isEmpty { return cr_project_chart_stack(nil, 0, mode) }
        // The bridge borrows these numeric rows only for this projection.
        return withUnsafeTemporaryAllocation(of: cr_chart_row.self, capacity: models.count) { rows in
            for index in models.indices {
                let model = models[index]
                let row = cr_chart_row(input: model.usage.inputTokens, cached: model.usage.cachedInputTokens,
                                       output: model.usage.outputTokens, model_slots: mode == 2 ? masks[model.id] ?? 0 : 0)
                rows.initializeElement(at: index, to: row)
            }
            return cr_project_chart_stack(rows.baseAddress, rows.count, mode)
        }
    }
}

private extension cr_chart_stack {
    subscript(column: Int) -> Int64 {
        switch column {
        case 0: values.0
        case 1: values.1
        case 2: values.2
        case 3: values.3
        case 4: values.4
        default: values.5
        }
    }
}
#endif

/// One view owns one index per input list. The bridge retains UTC labels across
/// queries. Each traversal reads the current title, ID, date and input order.
final class AnalyticsSessionSearch {
    struct Matches<Row> {
        let rows: [Row]
        let count: Int
    }

#if CODERIM_RUST_ACCOUNTING
    private var handle: OpaquePointer?
    deinit { cr_analytics_search_free(handle) }
#endif

    // Holding the current Swift array makes an in-place edit copy its backing storage.
    // Identity therefore covers IDs, replacements, reordering and slices without a rescan
    // on every keystroke. Each settings pane retains at most its current ranked input.
    private var inspectedRows: [SessionUsageSummary] = []
    private var containsNonASCIIID = false

    fileprivate func needsPublicSort(_ rows: [SessionUsageSummary]) -> Bool {
        let sameInput = rows.count == inspectedRows.count && rows.withUnsafeBufferPointer { incoming in
            inspectedRows.withUnsafeBufferPointer { $0.baseAddress == incoming.baseAddress }
        }
        if !sameInput {
            containsNonASCIIID = rows.contains { $0.id.utf8.contains { $0 >= 0x80 } }
            inspectedRows = rows
        }
        return containsNonASCIIID
    }

    func sessions(_ rows: [SessionUsageSummary], query: String, limit: Int) -> Matches<SessionUsageSummary> {
        matches(rows, query: query, limit: limit) { ($0.displayName, $0.id, $0.lastActivityAt) }
    }

    func indexedChats(_ rows: [IndexedChatUsage], query: String, limit: Int) -> Matches<IndexedChatUsage> {
        matches(rows, query: query, limit: limit) { ($0.title, $0.id, $0.updatedAt) }
    }

    private func matches<Row>(_ rows: [Row], query: String, limit: Int,
                              fields: (Row) -> (String, String, Date?)) -> Matches<Row> {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let keep = min(max(limit, 0), rows.count)
        guard !needle.isEmpty, !rows.isEmpty else {
#if CODERIM_RUST_ACCOUNTING
            cr_analytics_search_free(handle)
            handle = nil
#endif
            return Matches(rows: keep == rows.count ? rows : Array(rows.prefix(keep)), count: rows.count)
        }
#if CODERIM_RUST_ACCOUNTING
        if handle == nil { handle = cr_analytics_search_new() }
        cr_analytics_search_begin(handle, keep)
        let queryString = needle as CFString
        // Date.formatted(date:time:) uses the current calendar and time zone.
        // The span identifies only days sharing this particular localized label.
        let style = Date.FormatStyle(date: .abbreviated, time: .omitted)
        var calendar = style.calendar
        calendar.timeZone = style.timeZone
        withUnsafePointer(to: &calendar) { context in
            for (i, row) in rows.enumerated() {
                let (title, id, date) = fields(row)
                cr_analytics_search_row(handle, i, title as CFString, id as CFString, queryString,
                                        date != nil, date?.timeIntervalSinceReferenceDate ?? 0,
                                        context, analyticsSearchDate)
            }
        }
        let result = cr_analytics_search_finish(handle)
        let indices = UnsafeBufferPointer(start: result.indices, count: result.visible)
        return Matches(rows: indices.map { rows[$0] }, count: result.total)
#else
        var visible: [Row] = []
        var total = 0
        for row in rows {
            let (title, id, date) = fields(row)
            guard title.localizedStandardContains(needle) || id.localizedStandardContains(needle)
                    || date?.formatted(date: .abbreviated, time: .omitted).localizedStandardContains(needle) == true
                    || date?.formatted(.iso8601).localizedStandardContains(needle) == true else { continue }
            total += 1
            if visible.count < keep { visible.append(row) }
        }
        return Matches(rows: visible, count: total)
#endif
    }
}

#if CODERIM_RUST_ACCOUNTING
private func analyticsSearchDate(_ context: UnsafeRawPointer?, _ seconds: Double, _ iso: UInt8,
                                 _ start: UnsafeMutablePointer<Double>?, _ end: UnsafeMutablePointer<Double>?)
    -> UnsafeMutableRawPointer? {
    let date = Date(timeIntervalSinceReferenceDate: seconds)
    let label: String
    if iso != 0 {
        label = date.formatted(.iso8601)
    } else {
        label = date.formatted(date: .abbreviated, time: .omitted)
        if let calendar = context?.assumingMemoryBound(to: Calendar.self).pointee,
           let day = calendar.dateInterval(of: .day, for: date) {
            start?.pointee = day.start.timeIntervalSinceReferenceDate
            end?.pointee = day.end.timeIntervalSinceReferenceDate
        }
    }
    return Unmanaged.passRetained(label as NSString).toOpaque()
}
#endif

enum SettingsUsageSection: String, CaseIterable, Identifiable {
    case overview, analytics, limits
    var id: Self { self }
}


struct SettingsUsageActivityKey: Equatable {
    let provider: UsageProvider
    let range: AnalyticsRange
    let through: Date?
    let sourceUpdatedAt: Date?
    let calendar: Calendar
}

@MainActor
final class SettingsUsageAnalyticsState: ObservableObject {
    @Published var grouping = SettingsUsageGrouping.tokenType
    @Published var selectedDate: Date?
    @Published var showsAllSessions = false
    @Published var sessionSearch = ""
    let sessionSearchIndex = AnalyticsSessionSearch()
    let indexedChatSearch = AnalyticsSessionSearch()
    @Published var expandedSessions: Set<String> = []
    @Published var expandedPeriods: Set<UsagePeriod> = []
    /// What the agents did in the range, read from their logs, and which
    /// provider and range that answers.
    @Published var activity: ActivitySnapshot?
    var activityKey: SettingsUsageActivityKey?
    private var activityRequest: UUID?
    /// How it is read. Tests replace it so they never open the logs on this Mac.
    var loadActivity: (UsageProvider, AnalyticsRange, Date, Calendar) async -> ActivitySnapshot = UsageActivityScanner.loadShared

    func refreshActivity(for key: SettingsUsageActivityKey) async {
        guard !Task.isCancelled else { return }
        let request = UUID()
        activityRequest = request
        if activityKey != key { activity = nil }
        let loaded = await loadActivity(key.provider, key.range, key.through ?? Date(), key.calendar)
        guard activityRequest == request, !Task.isCancelled else { return }
        activityKey = key
        activity = loaded
    }
}
