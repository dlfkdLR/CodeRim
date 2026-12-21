import CryptoKit
import Darwin
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum SourceReadError: Error { case sourceUnavailable }
enum Provider: String { case codex, claude }
enum Quality: String { case exact, partial }
enum CodexJSONLParser { static let maximumLineBytes = 1_048_576 }
struct State { var quality = Quality.exact }
struct Checkpoint { var committedOffset: Int64; var isSkippingOversizedLine: Bool }

struct BytesDigest {
    var hash = SHA256()
    var fingerprint: String { hash.finalize().map { String(format: "%02x", $0) }.joined() }
    mutating func append<D: DataProtocol>(_ bytes: D) { hash.update(data: bytes) }
}

struct Saved: Codable {
    let offset: Int64
    let skipping: Bool
    let quality: String
    let fingerprint: String
    let selectedRows: Int
    let rowsDigest: String
    let evidence: [Int64]
    let pendingCount: Int
}

struct Session {
    let provider: Provider
    var checkpoint: Checkpoint
    var normalizationState = State()
    var pendingEvents: [UInt8] = []
    var rows = BytesDigest()
    var selected = 0
    var evidence: [Int64] = []
    mutating func recordEvidence(position: Int64, occurredAt: Date?) { evidence.append(position) }

    mutating func consume(_ line: Data, position: Int64, preselected: Bool = false) async throws {
        if provider == .codex && !preselected {
            // RELEASE_SELECTION
        }
        selected += 1
        var at = position.littleEndian, length = UInt64(line.count).littleEndian
        withUnsafeBytes(of: &at) { rows.append($0) }
        withUnsafeBytes(of: &length) { rows.append($0) }
        rows.append(line)
        if line.first == 33 { pendingEvents.append(1) }
    }

    mutating func save(_ hash: BytesDigest) -> Saved {
        defer { pendingEvents.removeAll(keepingCapacity: true) }
        return Saved(offset: checkpoint.committedOffset, skipping: checkpoint.isSkippingOversizedLine,
                     quality: normalizationState.quality.rawValue, fingerprint: hash.fingerprint,
                     selectedRows: selected, rowsDigest: rows.fingerprint, evidence: evidence,
                     pendingCount: pendingEvents.count)
    }
}

private extension Data {
    func containsASCII(_ string: String) -> Bool { range(of: Data(string.utf8)) != nil }
}

struct Pass: Codable {
    let file: String
    let provider: String
    let start: Int64
    let skipping: Bool
    let budget: Int64
    let expired: Bool
    let needsBoundary: Bool?
}
struct Report: Codable {
    var states: [Saved]
    let processed: Int64
    let stoppedForBudget: Bool
}

func run(_ pass: Pass) async throws -> Report {
    let startingOffset = pass.start, scanByteBudget = pass.budget
    let provider = Provider(rawValue: pass.provider)!
    let handle = try FileHandle(forReadingFrom: URL(fileURLWithPath: pass.file))
    defer { try? handle.close() }
    try handle.seek(toOffset: UInt64(startingOffset))
    let deadline = ContinuousClock.now.advanced(by: .seconds(pass.expired ? -3600 : 3600))
    var session = Session(provider: provider, checkpoint: Checkpoint(committedOffset: startingOffset,
                                                                    isSkippingOversizedLine: pass.skipping))
    var parsedFingerprintAccumulator = BytesDigest()
    // Historical fixtures describe the initial pass. Product XCTest covers
    // the persisted checkpoint and rebuild decisions that set this flag.
    var needsBoundary: Bool { pass.needsBoundary == true }
    var states: [Saved] = []
    // The candidate charges reads on scope exit, including the last chunk before a stop.
    struct ReadCounts { var processedBytes: Int64 = -1 }
    var result = ReadCounts()
    let stopped: Bool
    do {
        // PRODUCT_LOOP
        stopped = stoppedForBudget
    }
    states.append(session.save(parsedFingerprintAccumulator))
    return Report(states: states, processed: result.processedBytes, stoppedForBudget: stopped)
}

let passes = try JSONDecoder().decode([Pass].self, from: FileHandle.standardInput.readDataToEndOfFile())
var reports: [Report] = []
for pass in passes { reports.append(try await run(pass)) }
let encoder = JSONEncoder()
encoder.outputFormatting = .sortedKeys
FileHandle.standardOutput.write(try encoder.encode(reports))
