#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import CodeRimUsageCore
import Foundation

/// SQLite owns the transaction and the event statement during the synchronous call.
/// Swift's strings and collections outlive the borrowed projections into this arena.
enum RustSourceCommit {
    private struct TextPool {
        var bytes = [UInt8]()
        mutating func append(_ value: String?) -> cr_commit_text {
            guard let value else { return cr_commit_text(offset: 0, length: -1) }
            let start = bytes.count
            bytes.append(contentsOf: value.utf8)
            return cr_commit_text(offset: start, length: bytes.count - start)
        }
    }

    private final class EventWriter {
        let write: (OpaquePointer) throws -> Int
        var error: Error?
        var sqliteMessage = ""
        init(_ write: @escaping (OpaquePointer) throws -> Int) { self.write = write }
    }

    private static func counter(_ state: UsageNormalizationState?, comparing: Bool) -> cr_state {
        guard let state else { return cr_state() }
        let high = state.cumulativeHighWaterMark
        let quality: Int64
        switch state.quality {
        case .exact: quality = 0
        case .partial: quality = 1
        case .stale: quality = 2
        case .unavailable: quality = 3
        case .error: quality = 4
        }
        let at = state.lastObservedAt.map { comparing ? $0.timeIntervalSinceReferenceDate : $0.timeIntervalSince1970 }
        return cr_state(high_water: cr_usage(input: high?.inputTokens ?? 0, cached: high?.cachedInputTokens ?? 0,
            output: high?.outputTokens ?? 0, written: high?.cacheWriteInputTokens ?? 0,
            has_written: high?.cacheWriteInputTokens == nil ? 0 : 1), at: at ?? 0,
            has_high_water: high == nil ? 0 : 1, has_at: at == nil ? 0 : 1, quality: quality)
    }

    static func apply(to db: OpaquePointer, cache: inout OpaquePointer?, checkpoint cp: SourceCheckpoint, state: UsageNormalizationState?,
                      expectedState: UsageNormalizationState?, expectedEpoch: Int64?, byteLimit: Int64,
                      hasEvents: Bool, mergesMessages: Bool, evidence: [PartialEvidence], excluded: Set<String>,
                      writeEvents: (OpaquePointer) throws -> Int) throws {
        var text = TextPool()
        let checkpoint = cr_commit_checkpoint(source: text.append(cp.sourcePath), file_id: text.append(cp.fileIdentity),
            fingerprint: text.append(cp.contentFingerprint), session: text.append(cp.sessionID), model: text.append(cp.model),
            project: text.append(cp.projectPath), parent: text.append(cp.parentSessionID), project_name: text.append(cp.projectName),
            generation: cp.generation, offset: cp.committedOffset, size: cp.observedSize, modified: cp.modificationTimeNanoseconds,
            ordinal: cp.inheritedHistoryEndOrdinal ?? 0, images: cp.imageAttachmentCount, started: cp.sessionStartedAt?.timeIntervalSince1970 ?? 0,
            skipping: cp.isSkippingOversizedLine ? 1 : 0, pending: cp.hasPendingImport ? 1 : 0, inherits: cp.inheritsHistory ? 1 : 0,
            replay: cp.historyReplayComplete ? 1 : 0, has_started: cp.sessionStartedAt == nil ? 0 : 1,
            has_ordinal: cp.inheritedHistoryEndOrdinal == nil ? 0 : 1)
        var request = cr_source_commit(checkpoint: checkpoint, counter: counter(state, comparing: false),
            expected: counter(expectedState, comparing: true), epoch: expectedEpoch ?? 0, byte_limit: byteLimit,
            has_counter: state == nil ? 0 : 1, has_expected: expectedState == nil ? 0 : 1,
            has_epoch: expectedEpoch == nil ? 0 : 1, has_events: hasEvents ? 1 : 0, merges_messages: mergesMessages ? 1 : 0)
        let partialRows = evidence.map { cr_commit_evidence(source: text.append($0.source), position: $0.position,
                                                             observed_at: $0.observedAt.timeIntervalSince1970) }
        let keys = excluded.map { text.append($0) }
        try withoutActuallyEscaping(writeEvents) { write in
            let writer = EventWriter(write)
            let result = text.bytes.withUnsafeBufferPointer { bytes in
                partialRows.withUnsafeBufferPointer { rows in
                    keys.withUnsafeBufferPointer { keys in
                        cr_commit_usage_source(UnsafeMutableRawPointer(db), &cache, &request, bytes.baseAddress, bytes.count,
                            rows.baseAddress, rows.count, keys.baseAddress, keys.count, Unmanaged.passUnretained(writer).toOpaque(),
                            { raw, statement in
                                guard let raw, let statement else { return -1 }
                                let writer = Unmanaged<EventWriter>.fromOpaque(raw).takeUnretainedValue()
                                do { return Int64(try writer.write(OpaquePointer(statement))) }
                                catch { writer.error = error; return -1 }
                            }, { raw, message in
                                guard let raw, let message else { return }
                                Unmanaged<EventWriter>.fromOpaque(raw).takeUnretainedValue().sqliteMessage = String(cString: message)
                            })
                    }
                }
            }
            switch result {
            case 0: return
            case 1: throw SQLiteDatabaseError.statement(writer.sqliteMessage)
            case 2: throw SQLiteDatabaseError.step(writer.sqliteMessage)
            case 3: throw SQLiteDatabaseError.staleScan
            case 4: throw SQLiteDatabaseError.resourceLimit("The local CodeRim database reached its 1 GB safety limit")
            case 5: throw SQLiteDatabaseError.resourceLimit("The local database size exceeds the supported range")
            case 6: throw SQLiteDatabaseError.statement("text value is not safe to store")
            case 8: throw writer.error ?? SQLiteDatabaseError.statement("event batch projection failed")
            default: throw SQLiteDatabaseError.statement("invalid import transaction")
            }
        }
    }
}
#endif
