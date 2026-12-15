import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// Counts what the agents did, from their own logs: the messages sent to each
/// model, the tools and skills they called, and what each session ran on.
///
/// The logs are read where they lie and never leave this Mac. A file is read
/// once and again only when its size or date changes, so reopening the Usage
/// screen costs a look at the folder, not a read of every transcript.
actor UsageActivityScanner {
    struct Roots: Sendable {
        var claudeProjects: URL
        var codexSessions: [URL]

        static func standard(home: URL = FileManager.default.homeDirectoryForCurrentUser,
                             environment: [String: String] = ProcessInfo.processInfo.environment) -> Roots {
            Roots(claudeProjects: UsageProvider.claudeConfigRoot(home: home, environment: environment)
                .appendingPathComponent("projects", isDirectory: true),
                  codexSessions: UsageProvider.codex.sourceRoots(home: home, environment: environment))
        }
    }

    private final class Cached {
        let size: UInt64
        let modified: Date
        let activity: FileActivity

        init(size: UInt64, modified: Date, activity: FileActivity) {
            self.size = size
            self.modified = modified
            self.activity = activity
        }
    }

    #if CODERIM_RUST_ACCOUNTING
    private struct Projection {
        let files: [Cached]
        let snapshot: ActivitySnapshot
    }
    private var projections: [UsageProvider: Projection] = [:]
    #endif

    /// The one the Usage screen asks, so what it has read is kept between visits.
    static let shared = UsageActivityScanner()

    /// `snapshot` from outside the actor, for a place that takes a plain function.
    nonisolated static func loadShared(provider: UsageProvider, range: AnalyticsRange, through: Date,
                                       calendar: Calendar) async -> ActivitySnapshot {
        await shared.snapshot(provider: provider, range: range, now: through, calendar: calendar)
    }

    /// A file larger than this is not read: it is not a transcript anyone had.
    static let fileLimit: UInt64 = 256 * 1024 * 1024

    private let roots: Roots
    private let fixedCalendar: Calendar?
    private var calendar: Calendar
    private var days: ActivityDayResolver
    private var cache: [String: Cached] = [:]

    init(roots: Roots = .standard(), calendar: Calendar? = nil) {
        self.roots = roots
        self.fixedCalendar = calendar
        self.calendar = calendar ?? .current
        self.days = ActivityDayResolver(calendar: calendar ?? .current)
    }

    func snapshot(provider: UsageProvider, range: AnalyticsRange, now: Date = Date(),
                  calendar reportingCalendar: Calendar? = nil) -> ActivitySnapshot {
        let current = reportingCalendar ?? fixedCalendar ?? .current
        if current != calendar {
            calendar = current
            days = ActivityDayResolver(calendar: current)
            cache.removeAll()
            #if CODERIM_RUST_ACCOUNTING
            projections.removeAll()
            #endif
        }
        let interval = range.interval(through: now, calendar: calendar)
        var chartDays: [Date] = []
        var cursor = calendar.startOfDay(for: interval.start)
        let last = calendar.startOfDay(for: now)
        while cursor <= last {
            chartDays.append(cursor)
            guard let next = calendar.date(byAdding: .day, value: 1, to: cursor) else { break }
            cursor = next
        }

        let files = logFiles(for: provider, since: interval.start)
        var activities: [Cached] = []
        activities.reserveCapacity(files.count)
        var seen = Set<String>()
        for file in files {
            guard !Task.isCancelled else { break }
            let cacheKey = key(file, provider: provider)
            seen.insert(cacheKey)
            activities.append(read(file, forKey: cacheKey, provider: provider))
        }
        cache = cache.filter { seen.contains($0.key) || !$0.key.hasPrefix(prefix(for: provider)) }

        #if CODERIM_RUST_ACCOUNTING
        // The file array stays in enumeration order: a later file with the
        // same session ID supplies the traits, even when both files are cached.
        if let prior = projections[provider], prior.snapshot.range == range,
           prior.snapshot.messages.days == chartDays, prior.files.elementsEqual(activities, by: { $0 === $1 }) {
            return prior.snapshot
        }
        #endif
        var traits: [String: SessionTraits] = [:]
        for file in activities {
            if let id = file.activity.sessionID, !file.activity.traits.isEmpty { traits[id] = file.activity.traits }
        }
        #if CODERIM_RUST_ACCOUNTING
        let snapshot = Self.fold(activities, days: chartDays, range: range, traits: traits)
            ?? Self.aggregate(activities, days: chartDays, range: range, traits: traits)
        projections[provider] = Projection(files: activities, snapshot: snapshot)
        return snapshot
        #else
        return Self.aggregate(activities, days: chartDays, range: range, traits: traits)
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func fold(_ files: [Cached], days: [Date], range: AnalyticsRange,
                             traits: [String: SessionTraits]) -> ActivitySnapshot? {
        guard days.count < Int(UInt32.max) else { return nil }
        let display = days.indices.map(UInt32.init)
        let slots = Dictionary(uniqueKeysWithValues: zip(days, display))
        let messages = CrossFileActivityChart(dayCount: days.count)
        let tools = CrossFileActivityChart(dayCount: days.count)
        let skills = CrossFileActivityChart(dayCount: days.count)
        for file in files {
            for (day, counts) in file.activity.days {
                guard let slot = slots[day] else { continue }
                guard messages.add(counts.messagesByModel, day: slot), tools.add(counts.tools, day: slot),
                      skills.add(counts.skills, day: slot) else { return nil }
            }
        }
        guard let m = messages.finish(days: days, slots: display), let t = tools.finish(days: days, slots: display),
              let s = skills.finish(days: days, slots: display) else { return nil }
        return ActivitySnapshot(range: range, messages: m, tools: t, skills: s, traits: traits)
    }
    #endif

    private static func aggregate(_ files: [Cached], days chartDays: [Date], range: AnalyticsRange,
                                  traits: [String: SessionTraits]) -> ActivitySnapshot {
        var messages: [Date: [String: Int]] = [:]
        var tools: [Date: [String: Int]] = [:]
        var skills: [Date: [String: Int]] = [:]
        let wanted = Set(chartDays)
        for file in files {
            let activity = file.activity
            for (day, counts) in activity.days where wanted.contains(day) {
                for (model, count) in counts.messagesByModel { messages[day, default: [:]][model, default: 0] += count }
                for (tool, count) in counts.tools { tools[day, default: [:]][tool, default: 0] += count }
                for (skill, count) in counts.skills { skills[day, default: [:]][skill, default: 0] += count }
            }
        }

        return ActivitySnapshot(
            range: range,
            messages: .build(days: chartDays, counts: messages),
            tools: .build(days: chartDays, counts: tools),
            skills: .build(days: chartDays, counts: skills),
            traits: traits)
    }

    // MARK: - Files

    private struct LogFile {
        let url: URL
        let size: UInt64
        let modified: Date
    }

    private func prefix(for provider: UsageProvider) -> String {
        provider == .claude ? "claude|" : "codex|"
    }

    private func key(_ file: LogFile, provider: UsageProvider) -> String {
        prefix(for: provider) + file.url.path
    }

    /// Every transcript touched since `date`, which is all that can hold a day
    /// of the range.
    private func logFiles(for provider: UsageProvider, since date: Date) -> [LogFile] {
        let directories = provider == .claude ? [roots.claudeProjects] : roots.codexSessions
        var found: [LogFile] = []
        #if CODERIM_RUST_ACCOUNTING
        let keys = [URLResourceKey.contentModificationDateKey.rawValue, URLResourceKey.fileSizeKey.rawValue] as CFArray
        let fileExtension = "jsonl" as CFString
        withUnsafeMutablePointer(to: &found) { output in
            for directory in directories {
                cr_visit_activity_logs(directory as CFURL, keys, fileExtension, date.timeIntervalSinceReferenceDate,
                                       Self.fileLimit, output) { context, url, size, modified in
                    guard let context, let url else { return }
                    context.assumingMemoryBound(to: [LogFile].self).pointee.append(
                        LogFile(url: url as URL, size: size, modified: Date(timeIntervalSinceReferenceDate: modified))
                    )
                }
            }
        }
        #else
        for directory in directories {
            guard let walker = FileManager.default.enumerator(
                at: directory, includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey],
                options: [.skipsHiddenFiles]) else { continue }
            for case let url as URL in walker where url.pathExtension == "jsonl" {
                let values = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey])
                guard let modified = values?.contentModificationDate, modified >= date,
                      let size = values?.fileSize.map(UInt64.init), size <= Self.fileLimit else { continue }
                found.append(LogFile(url: url, size: size, modified: modified))
            }
        }
        #endif
        return found
    }

    private func read(_ file: LogFile, forKey cacheKey: String, provider: UsageProvider) -> Cached {
        if let cached = cache[cacheKey], cached.size == file.size, cached.modified == file.modified {
            return cached
        }
        #if CODERIM_RUST_ACCOUNTING
        // Once any input changes, release the old file array before parsing
        // its replacements. The projection must not keep old transcripts alive.
        projections[provider] = nil
        #endif
        let (activity, complete) = provider == .claude ? readClaude(file.url) : readCodex(file.url)
        let cached = Cached(size: file.size, modified: file.modified, activity: activity)
        // Read access and cancellation can change without a size or mtime change.
        cache[cacheKey] = complete ? cached : nil
        return cached
    }

    private func readClaude(_ url: URL) -> (activity: FileActivity, complete: Bool) {
        var parser = ClaudeActivityParser(days: days)
        let complete = TranscriptLines.forEachLine(of: url, containingAny: ClaudeActivityParser.needles, copying: false) {
            parser.consume($0)
        }
        var activity = parser.finish()
        // A subagent's file sits in a folder of that name and is not a session of its own.
        if !url.pathComponents.contains("subagents") {
            activity.sessionID = Self.identifier("claude-session|\(url.deletingPathExtension().lastPathComponent)")
        }
        return (activity, complete)
    }

    private func readCodex(_ url: URL) -> (activity: FileActivity, complete: Bool) {
        var parser = CodexActivityParser(days: days)
        let complete = TranscriptLines.forEachLine(of: url, containingAny: CodexActivityParser.needles, copying: false,
                                    reduceFile: { parser.consume(file: $0, through: $1, lineLimit: $2) }) {
            parser.consume($0)
        }
        var activity = parser.finish()
        // The rollout's name ends in the session's id.
        let stem = url.deletingPathExtension().lastPathComponent
        let raw = parser.rawSessionID ?? (stem.count >= 36 ? String(stem.suffix(36)) : nil)
        activity.sessionID = raw.map(Self.identifier)
        return (activity, complete)
    }

    /// The analytics keeps no raw session id; it files each under the SHA-256 of it.
    static func identifier(_ value: String) -> String {
        UsageStorageIdentity.digest(value)
    }
}
