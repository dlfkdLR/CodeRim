import Foundation

let date = Date(timeIntervalSince1970: 1_795_000_100)
let catalog = CompanionProviderID.allCases
func reading(_ id: CompanionProviderID, phase: Int) -> CompanionProvider {
    let index = catalog.firstIndex(of: id)! + phase
    var cost: Double? = 0.71
    var percentage: Double? = 112
    if index % 13 == 0 { percentage = .infinity }
    if index % 17 == 0 { cost = .nan }
    if index % 5 == 0 { percentage = nil }
    let day = CompanionHistoryDay(date: date, tokens: 148, estimatedCostUSD: cost, costIsPartial: index % 3 == 0)
    let history = CompanionHistory(state: .ready, updatedAt: date, timeZoneIdentifier: "Asia/Seoul",
        days: [day], totalTokens: 148, estimatedCostUSD: 2, costIsPartial: false)
    let window = CompanionLimitWindow(id: "한도", name: "요금 é · e\u{301}", durationMinutes: 3,
        usedPercent: percentage, resetsAt: date, displayValue: "0%")
    return CompanionProvider(id: id.rawValue, name: id.name, localUsage: nil,
        limits: CompanionLimits(state: .ready, updatedAt: date, windows: [window], message: "합성"),
        history: history, plan: "fixture")
}
let samples = catalog.enumerated().map { reading($0.element, phase: $0.offset % 4) }
let lookup = Dictionary(uniqueKeysWithValues: zip(catalog, samples))
if CommandLine.arguments.count > 1 {
    let selected = Set(catalog.prefix(Int(CommandLine.arguments[1])!).map(\.rawValue))
    let loops = Int(CommandLine.arguments[2])!
    let clock = DispatchTime.now().uptimeNanoseconds
    var checksum = 0
    for _ in 0..<loops {
        let rows = Publisher.projectedProviders(selected: selected) { lookup[$0]! }
        checksum += rows.reduce(0) { $0 + $1.limits.state.rawValue.utf8.count }
    }
    print(checksum, Double(DispatchTime.now().uptimeNanoseconds-clock) / Double(loops))
} else {
    let encoder = JSONEncoder()
    encoder.dateEncodingStrategy = .iso8601
    encoder.outputFormatting = [.sortedKeys]
    for phase in 0..<12 {
        for count in [0, 1, 2, 8, catalog.count/2, catalog.count-1, catalog.count] {
            var selected = Set((0..<count).map { catalog[($0 + phase*7) % catalog.count].rawValue })
            selected.insert("unlisted-fixture")
            var visited = [CompanionProviderID]()
            let rows = Publisher.projectedProviders(selected: selected) { id in
                visited.append(id)
                return reading(id, phase: phase)
            }
            precondition(visited == catalog.filter { selected.contains($0.rawValue) })
            precondition(rows.map(\.id) == catalog.map(\.rawValue))
            precondition(rows.filter { !$0.enabled }.count == catalog.count - count)
            let value = CompanionSnapshot(generatedAt: date, providers: rows)
            print(try String(decoding: encoder.encode(value), as: UTF8.self))
        }
    }
}

/// Exercise every wire field that can contain a non-finite amount. Each changed reading
/// is projected between two healthy ones to verify that one bad input stays isolated.
if CommandLine.arguments.count == 1 {
    let encoder = JSONEncoder()
    encoder.dateEncodingStrategy = .iso8601
    encoder.outputFormatting = [.sortedKeys]
    let dates = [(-978_307_200.0).nextDown, -978_307_200, 0, 3_124_137_600.0.nextDown,
                 3_124_137_600, Date.distantPast.timeIntervalSinceReferenceDate,
                 Date.distantFuture.timeIntervalSinceReferenceDate]
    let numbers: [Double?] = [nil, 0, -0.0, .leastNonzeroMagnitude, -.leastNonzeroMagnitude,
                              .greatestFiniteMagnitude, -.greatestFiniteMagnitude,
                              1.0 / 33_554_432, -.infinity, .infinity,
                              Double(bitPattern: 0x7ff8000000000037)]
    let base = reading(.codex, phase: 1)
    for (di, seconds) in dates.enumerated() {
        let stamp = Date(timeIntervalSinceReferenceDate: seconds)
        for (ni, number) in numbers.enumerated() {
            for position in 0..<4 {
                var row = base
                row.id = "sample-é-\(position)"
                row.name = "nul\u{0}·가·\(ni)"
                row.localUsage = CompanionLocalUsage(state: .stale, updatedAt: di % 2 == 0 ? nil : stamp,
                    periodsAsOf: stamp, timeZoneIdentifier: "Pacific/Chatham",
                    totals: ["all-time": CompanionTokens(inputTokens: .max, cachedInputTokens: .min, outputTokens: 14)])
                row.history!.days = Array(repeating: CompanionHistoryDay(date: stamp, tokens: .min,
                    estimatedCostUSD: nil, costIsPartial: true), count: 31)
                row.history!.updatedAt = stamp
                row.history!.days[29].estimatedCostUSD = position == 0 ? number : 0.5
                row.history!.estimatedCostUSD = position == 1 ? number : nil
                row.limits.staleAfterSeconds = position == 2 ? (number ?? 0) : 300
                row.limits.updatedAt = di.isMultiple(of: 2) ? stamp : nil
                row.limits.windows = Array(repeating: CompanionLimitWindow(id: "echo", name: "간격𝘊",
                    usedPercent: nil, resetsAt: stamp), count: 4)
                row.limits.windows[2].usedPercent = position == 3 ? number : nil
                let projected = [base, row, base].map(Publisher.encodable)
                precondition(projected[0] == base && projected[2] == base)
                let expectedState: CompanionState = number?.isFinite == false ? .unavailable : .ready
                precondition(projected[1].limits.state == expectedState)
                let json = try encoder.encode(projected[1])
                print("provider", di, ni, position, json.base64EncodedString())
            }
        }
    }
}

// Detect schema extensions that need to participate in publication validation.
if CommandLine.arguments.count == 1 {
    func fields<T>(_ value: T, _ expected: String) {
        let actual = Set(Mirror(reflecting: value).children.compactMap(\.label))
        precondition(actual == Set(expected.split(separator: " ").map(String.init)))
    }
    let row = reading(.codex, phase: 1)
    fields(row, "id name enabled fidelity localUsage history plan limits")
    fields(row.limits, "state updatedAt windows staleAfterSeconds message headlineID")
    fields(row.limits.windows[0], "id name durationMinutes usedPercent remainingCount usedCount unit displayValue resetsAt")
    fields(row.history!, "scope state updatedAt timeZoneIdentifier days totalTokens estimatedCostUSD costIsPartial")
    fields(row.history!.days[0], "date tokens estimatedCostUSD costIsPartial")
    fields(CompanionLocalUsage(state: .ready, updatedAt: nil, periodsAsOf: date, totals: [:]),
           "scope state updatedAt periodsAsOf timeZoneIdentifier totals historyComplete")
    fields(CompanionTokens(inputTokens: 0, cachedInputTokens: 0, outputTokens: 0), "inputTokens cachedInputTokens outputTokens")
}
