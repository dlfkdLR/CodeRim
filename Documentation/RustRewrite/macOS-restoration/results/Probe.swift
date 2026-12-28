import Foundation
import CodeRimShared
import CodeRimUsageCore
@testable import CodeRim

// The caller creates a dedicated temporary home. This program never starts the app.
@main @MainActor struct Probe {
    static func main() async throws {
        let base = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
        switch CommandLine.arguments[1] {
        case "activity":
            try await activity(base, epoch: Double(CommandLine.arguments[3])!)
        case "usage":
            try await scan(base)
        case "clock":
            var data = try CompanionSnapshotFile.read(from: base.appendingPathComponent("new-2.json"))
            let checked = data.providers.first { $0.id == "codex" }!.localUsage!.updatedAt!
            for age in [299, 300, 301] {
                let now = checked.addingTimeInterval(TimeInterval(age))
                data.generatedAt = now
                let state = data.evaluated(at: now).providers.first { $0.id == "codex" }!.localUsage!.state
                print(age, state)
            }
        case "rows":
            let data = try CompanionSnapshotFile.read(from: base.appendingPathComponent("legacy.json"))
            let rows = CompanionProviderID.allCases.map { item in
                data.providers.first { $0.id == item.rawValue } ?? CompanionSnapshotPublisher.disabled(item)
            }
            let full = CompanionSnapshot(generatedAt: data.generatedAt, providers: rows)
            try CompanionSnapshotFile.write(full, to: base.appendingPathComponent("swift-v1.json"))
        default:
            throw CocoaError(.fileNoSuchFile)
        }
    }

    private static func scan(_ base: URL) async throws {
        let input = base.appendingPathComponent("input/codex")
        let db = try SQLiteDatabase(url: base.appendingPathComponent("usage.sqlite"))
        let collector = CodexUsageCollector(database: db, roots: [input])
        let defaults = UserDefaults(suiteName: "test.CodeRim." + UUID().uuidString)!
        defaults.register(defaults: ["refreshMode": "manual"])
        let store = UsageStore(automaticallyRefresh: false, collector: collector, defaults: defaults)
        defer { store.stopAutomaticRefresh() }
        for index in 1...2 {
            await store.refresh()
            guard let local = CompanionSnapshotPublisher.localUsage(store, calculatedAt: store.lastSourceRefreshAt)
                else { throw CocoaError(.fileReadUnknown) }
            let limits = CompanionLimits(state: .unavailable, updatedAt: nil, windows: [])
            let row = CompanionProvider(id: "codex", name: "Codex", localUsage: local, limits: limits)
            try CompanionSnapshotFile.write(CompanionSnapshot(providers: [row]),
                                             to: base.appendingPathComponent("swift-\(index).json"))
        }
    }

    private static func activity(_ base: URL, epoch: Double) async throws {
        let cases = try FileManager.default.contentsOfDirectory(atPath: base.path)
            .filter { $0.hasPrefix("p-") }.sorted()
        for task in cases {
            let root = base.appendingPathComponent(task)
            let file = root.appendingPathComponent("sessions/log.jsonl")
            let profile = CodexProfile(slug: nil, configDirectory: root)
            let observer = CodexActivityReader()
            var tracker = SessionCompletionWatcher()
            for step in 0..<4 {
                if step < 3 {
                    let piece = try Data(contentsOf: root.appendingPathComponent("\(step).part"))
                    if step == 0 { try piece.write(to: file) }
                    else {
                        let stream = try FileHandle(forWritingTo: file)
                        try stream.seekToEnd()
                        try stream.write(contentsOf: piece)
                        try stream.close()
                    }
                }
                if task.hasSuffix("-skip") && step == 1 { continue }
                let now = Date(timeIntervalSince1970: epoch + Double(step * 4))
                let start = DispatchTime.now().uptimeNanoseconds
                let items = await observer.read(stateStore: root.appendingPathComponent("state_5.sqlite"),
                    desktopStore: root.appendingPathComponent("absent.db"), profile: profile, now: now)
                let events = tracker.absorb(["codex": items])
                let ns = DispatchTime.now().uptimeNanoseconds - start
                print(task, step, items.first.map { String(describing: $0.state) } ?? "missing", events.count, ns)
            }
        }
    }
}
