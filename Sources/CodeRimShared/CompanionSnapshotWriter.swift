import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting

private let releaseCompanionObject: @convention(c) (UnsafeMutableRawPointer?) -> Void = { pointer in
    if let pointer { Unmanaged<AnyObject>.fromOpaque(pointer).release() }
}

private final class EncodedCompanion: Sendable {
    let result: Result<Data, Error>
    init(_ snapshot: CompanionSnapshot) {
        result = Result { try CompanionSnapshotFile.encode(snapshot) }
    }
}

private final class Publication: @unchecked Sendable {
    let snapshot: CompanionSnapshot
    private let sharedEncoding: OpaquePointer?

    init(_ snapshot: CompanionSnapshot, sharing: Bool) {
        self.snapshot = snapshot
        // Short payloads finish faster when the two destinations can encode
        // independently. Share the large provider or history exports.
        let large = sharing && (snapshot.providers.count >= 16
            || snapshot.providers.contains { ($0.history?.days.count ?? 0) >= 8 })
        sharedEncoding = large ? cr_companion_encoding_new(releaseCompanionObject) : nil
    }

    deinit { cr_companion_encoding_free(sharedEncoding) }

    func confirmed() -> Publication {
        sharedEncoding == nil ? self : Publication(snapshot, sharing: false)
    }

    func encoded() throws -> Data {
        guard let sharedEncoding else { return try CompanionSnapshotFile.encode(snapshot) }
        let context = Unmanaged.passUnretained(self).toOpaque()
        let result = cr_companion_encode_once(sharedEncoding, context) { context in
            let work = Unmanaged<Publication>.fromOpaque(context!).takeUnretainedValue()
            return Unmanaged.passRetained(EncodedCompanion(work.snapshot)).toOpaque()
        }
        return try Unmanaged<EncodedCompanion>.fromOpaque(result!).takeUnretainedValue().result.get()
    }
}

#else
private struct Publication: Sendable {
    let snapshot: CompanionSnapshot
    init(_ snapshot: CompanionSnapshot, sharing: Bool) { self.snapshot = snapshot }
    func encoded() throws -> Data { try CompanionSnapshotFile.encode(snapshot) }
}
#endif

/// Each destination owns a serial I/O queue. A blocked widget container must never
/// block the main actor or the CLI export; at most one newer snapshot waits behind it.
public final class CompanionSnapshotWriter: @unchecked Sendable {
    public typealias Write = @Sendable (CompanionSnapshot) throws -> Void
    public typealias Completion = @Sendable (CompanionSnapshot, Bool) -> Void
    private let queue: DispatchQueue
    private let write: @Sendable (Publication) throws -> Void
    private let completion: Completion

    #if CODERIM_RUST_ACCOUNTING
    private let state = cr_companion_queue_new(releaseCompanionObject)!
    deinit { cr_companion_queue_free(state) }
    #else
    private let lock = NSLock()
    private var pending: Publication?
    private var running = false
    private var lastWritten: CompanionSnapshot?
    #endif

    private init(label: String, operation: @escaping @Sendable (Publication) throws -> Void,
                 completion: @escaping Completion) {
        queue = DispatchQueue(label: label, qos: .utility)
        self.write = operation
        self.completion = completion
    }

    public convenience init(label: String, write: @escaping Write, completion: @escaping Completion = { _, _ in }) {
        self.init(label: label, operation: { try write($0.snapshot) }, completion: completion)
    }

    public convenience init(label: String, destination: @escaping @Sendable () throws -> URL,
                            completion: @escaping Completion = { _, _ in }) {
        self.init(label: label, operation: { publication in
            try CompanionSnapshotFile.write(to: destination(), encoded: publication.encoded)
        }, completion: completion)
    }

    public func submit(_ snapshot: CompanionSnapshot) { submit(Publication(snapshot, sharing: false)) }

    public static func publish(_ snapshot: CompanionSnapshot, to cli: CompanionSnapshotWriter,
                               widget: CompanionSnapshotWriter?) {
        let publication = Publication(snapshot, sharing: widget != nil)
        cli.submit(publication)
        widget?.submit(publication)
    }

    private func submit(_ publication: Publication) {
        #if CODERIM_RUST_ACCOUNTING
        let start = cr_companion_queue_submit(state, Unmanaged.passRetained(publication).toOpaque())
        #else
        let start = lock.withLock {
            pending = publication
            guard !running else { return false }
            running = true
            return true
        }
        #endif
        if start { queue.async { self.drain() } }
    }

    private func drain() {
        #if CODERIM_RUST_ACCOUNTING
        while true {
            let work = cr_companion_queue_take(state)
            guard let submission = work.submission else { return }
            let publication = Unmanaged<Publication>.fromOpaque(submission).takeRetainedValue()
            let snapshot = publication.snapshot
            if let previous = work.last_success,
               Unmanaged<Publication>.fromOpaque(previous).takeUnretainedValue().snapshot.providers == snapshot.providers {
                continue
            }
            do {
                try write(publication)
                // The successful comparison model outlives this submission; retain
                // only its typed values and release its transient encoded bytes.
                cr_companion_queue_commit(state, Unmanaged.passRetained(publication.confirmed()).toOpaque())
                completion(snapshot, true)
            } catch { completion(snapshot, false) }
        }
        #else
        while let publication = takeNext() {
            let snapshot = publication.snapshot
            guard snapshot.providers != lastWritten?.providers else { continue }
            do {
                try write(publication)
                lastWritten = snapshot
                completion(snapshot, true)
            } catch { completion(snapshot, false) }
        }
        #endif
    }

    #if !CODERIM_RUST_ACCOUNTING
    private func takeNext() -> Publication? {
        lock.withLock {
            guard let value = pending else { running = false; return nil }
            pending = nil
            return value
        }
    }
    #endif
}
