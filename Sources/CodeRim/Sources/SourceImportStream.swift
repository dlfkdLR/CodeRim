#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import Foundation

/// One live file pass. Rust owns the read buffer and Swift owns every row
/// passed across an async ledger or database call.
final class SourceImportStream {
    enum Step {
        case row(Data, position: Int64)
        case commit
        case end(oversized: Bool, evidencePosition: Int64?)
    }

    private let handle: OpaquePointer
    private(set) var committedOffset: Int64
    private(set) var skipping: Bool

    init(offset: Int64, budget: Int64, maximumLine: Int, codex: Bool, skipping: Bool) throws {
        guard let stream = cr_open_source_stream(offset, budget, maximumLine, codex ? 1 : 0, skipping ? 1 : 0) else {
            throw SourceReadError.sourceUnavailable
        }
        handle = stream
        committedOffset = offset
        self.skipping = skipping
    }

    deinit { cr_close_source_stream(handle) }

    func read(descriptor: Int32, deadlineExpired: Bool) throws -> Int {
        let count = cr_read_source_stream(handle, descriptor, deadlineExpired ? 1 : 0)
        guard count != -1 else { throw SourceReadError.sourceUnavailable }
        return Int(count)
    }

    func next(pendingEvents: Int, hash: (UnsafeRawBufferPointer) -> Void) throws -> Step {
        let step = cr_next_source_step(handle, pendingEvents)
        committedOffset = step.committed
        skipping = step.skipping != 0
        if step.hash_length > 0 {
            hash(UnsafeRawBufferPointer(start: step.hash, count: step.hash_length))
        }
        switch step.kind {
        case 1:
            let row = step.row_length == 0 ? Data() : Data(bytes: step.row!, count: step.row_length)
            return .row(row, position: step.position)
        case 2:
            return .commit
        case 3:
            return .end(oversized: step.oversized != 0,
                        evidencePosition: step.evidence == 0 ? nil : step.position)
        default:
            throw SourceReadError.sourceUnavailable
        }
    }
}
#endif
