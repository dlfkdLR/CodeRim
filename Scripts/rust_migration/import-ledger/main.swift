import CodeRimUsageCore
import Darwin
import Foundation

struct Seed: Decodable {
    let high: TokenUsage?
    let observed: Double?
    let quality: String
    var state: UsageNormalizationState {
        .init(cumulativeHighWaterMark: high, lastObservedAt: observed.map(Date.init(timeIntervalSince1970:)),
              quality: DataQuality(rawValue: quality)!)
    }
}

struct Scenario: Decodable {
    let rows: [Data]
    let initial: Seed
    let loaded: Seed
    let cutoff: Double?
    let resumeAt: Int?
    let startOffset: Int64
    let images: Int64
    let previousID: String?
    let failFirstLoad: Bool
}

struct FixtureError: Error {}
actor CounterReader {
    var requests = [String]()
    let scenario: Scenario
    init(_ scenario: Scenario) { self.scenario = scenario }
    func load(_ id: String) throws -> UsageNormalizationState {
        requests.append(id)
        if scenario.failFirstLoad && requests.count == 1 { throw FixtureError() }
        return scenario.loaded.state
    }
}

func instant(_ date: Date?) -> Any { date.map { String($0.timeIntervalSinceReferenceDate.bitPattern) } as Any }
func usage(_ value: TokenUsage?) -> Any {
    guard let value else { return NSNull() }
    return [value.inputTokens as Any, value.cachedInputTokens, value.cacheWriteInputTokens as Any, value.outputTokens]
}
func state(_ value: UsageNormalizationState) -> [Any] {
    [usage(value.cumulativeHighWaterMark), instant(value.lastObservedAt), value.quality.rawValue]
}
func event(_ value: UsageEvent) -> [Any] {
    [value.eventKey, instant(value.occurredAt), value.sessionID as Any, value.model as Any, value.projectPath as Any,
     usage(value.usage), value.sourcePath, value.sourcePosition, value.pricingContext?.rawValue as Any,
     value.importParentSessionID as Any]
}

@MainActor func run(_ fixture: Scenario, timed: Bool) async throws -> [[String: Any]] {
    let url = URL(fileURLWithPath: "/private/tmp/coderim-ledger-fixture.jsonl")
    let reader = CounterReader(fixture)
    func session(_ checkpoint: SourceCheckpoint, _ counters: UsageNormalizationState) -> SourceImportSession {
        SourceImportSession(checkpoint: checkpoint, state: counters, provider: .codex, sourceURL: url,
            importCutoff: fixture.cutoff.map(Date.init(timeIntervalSince1970:)), projectKey: Data(repeating: 17, count: 32),
            loadState: { try await reader.load($0) })
    }
    var seed = SourceCheckpoint.fresh(sourcePath: url.path, fileIdentity: "fixture", generation: 7)
    seed.imageAttachmentCount = fixture.images
    seed.sessionID = fixture.previousID
    var ledger = session(seed, fixture.initial.state)
    var position = fixture.startOffset
    var snapshots = [[String: Any]]()
    let start = DispatchTime.now().uptimeNanoseconds
    let startCPU = clock()
    for (index, row) in fixture.rows.enumerated() {
        ledger.checkpoint.committedOffset = position
        if index == fixture.resumeAt { ledger = session(ledger.checkpoint, ledger.normalizationState) }
        let eventCount = ledger.pendingEvents.count
        let evidenceCount = ledger.pendingEvidence.count
        let before = Date()
        var loadFailed = false
        do {
            try await ledger.consume(row, position: position)
        } catch is FixtureError {
            loadFailed = true
        }
        position += Int64(row.count + 1)
        if timed { continue }
        let cp = ledger.checkpoint
        let m = ledger.metadata
        let after = Date()
        let evidence: [[Any]] = ledger.pendingEvidence.dropFirst(evidenceCount).map { item in
            // Missing row timestamps belong to the import time. Validate the clock interval before normalization.
            [item.source, item.position, (before...after).contains(item.observedAt) ? "read-time" : instant(item.observedAt)]
        }
        snapshots.append(["checkpoint": [cp.sourcePath, cp.fileIdentity, cp.generation, cp.committedOffset,
            cp.sessionID as Any, cp.inheritsHistory, instant(cp.sessionStartedAt), cp.inheritedHistoryEndOrdinal as Any,
            cp.historyReplayComplete, cp.model as Any, cp.projectPath as Any, cp.parentSessionID as Any,
            cp.projectName as Any, cp.imageAttachmentCount] as [Any],
            "metadata": [m.id as Any, m.model as Any, m.workingDirectory as Any, m.forkedFromID as Any,
                         m.parentThreadID as Any, m.subagentHistoryStartOrdinal as Any, instant(m.occurredAt)] as [Any],
            "current": state(ledger.normalizationState), "persisted": state(ledger.persistedNormalizationState),
            "loaded": ledger.loadedStateSessionID as Any, "requests": await reader.requests, "failed": loadFailed,
            "events": ledger.pendingEvents.dropFirst(eventCount).map(event), "evidence": evidence,
            "excluded": ledger.excludedEventKeys.sorted()])
    }
    if timed {
        return [["wallNs": DispatchTime.now().uptimeNanoseconds - start, "cpuUs": clock() - startCPU,
                 "events": ledger.pendingEvents.count, "evidence": ledger.pendingEvidence.count,
                 "images": ledger.checkpoint.imageAttachmentCount, "current": state(ledger.normalizationState)]]
    }
    return snapshots
}

let input = URL(fileURLWithPath: CommandLine.arguments[1])
let fixtures = try JSONDecoder().decode([Scenario].self, from: Data(contentsOf: input))
let timed = CommandLine.arguments.dropFirst(2).first == "bench"
var result = [[[String: Any]]]()
for fixture in fixtures { result.append(try await run(fixture, timed: timed)) }
FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: result, options: .sortedKeys))
