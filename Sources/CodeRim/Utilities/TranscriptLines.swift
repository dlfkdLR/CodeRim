import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// Bounded JSONL reads shared by activity and session monitors.
enum TranscriptLines {
    static let fileLimit: UInt64 = 256 * 1024 * 1024

    /// Transfers one descriptor to the caller. The size belongs to this open file.
    private static func openRegularFile(_ url: URL) -> (descriptor: Int32, size: UInt64)? {
        // A .jsonl entry can be replaced between enumeration and open. Never
        // wait for a pipe writer. Validate the file we actually opened, so a
        // link to a regular transcript still works.
        guard url.isFileURL else { return nil }
        let descriptor = url.withUnsafeFileSystemRepresentation { path -> Int32 in
            guard let path else { return -1 }
            return Darwin.open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_NOCTTY)
        }
        guard descriptor >= 0 else { return nil }
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
              info.st_size >= 0 else {
            Darwin.close(descriptor)
            return nil
        }
        return (descriptor, UInt64(info.st_size))
    }

    static func openHandle(_ url: URL) -> (handle: FileHandle, size: UInt64)? {
        guard let file = openRegularFile(url) else { return nil }
        return (FileHandle(fileDescriptor: file.descriptor, closeOnDealloc: true), file.size)
    }

    /// Emit matching complete lines only; oversized records are skipped through their newline.
    /// Return true only after a complete scan. A caller may display a partial
    /// result, but it must retry the file before reusing that result.
    @discardableResult
    static func forEachLine(of url: URL, containingAny needles: [String], copying: Bool = true,
                            reduceFile: (Int32, UInt64, Int) -> Int32 = { _, _, _ in -1 },
                            _ body: (Data) -> Void) -> Bool {
        guard let (descriptor, size) = openRegularFile(url) else { return false }
        defer { Darwin.close(descriptor) }
        let end = min(size, fileLimit)
        #if CODERIM_RUST_ACCOUNTING
        // Only negative bridge results decline before the first callback.
        // Never replay records after cancellation or a late read error.
        let reduced = reduceFile(descriptor, end, TranscriptLineCursor.lineBytes)
        if reduced >= 0 { return reduced == 0 }
        let visited = visitMatchingLines(descriptor, through: end, needles: needles, body)
        if visited >= 0 { return visited == 0 }
        #endif
        let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: false)
        let needleData = needles.map { Data($0.utf8) }
        func matches(_ line: Data) -> Bool { needleData.contains { line.range(of: $0) != nil } }
        var cursor = TranscriptLineCursor()
        do {
            try cursor.read(handle, through: end) { line in
                if matches(line) { body(copying ? Data(line) : line) }
            }
            return cursor.readOffset == end
        } catch {
            return false
        }
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func visitMatchingLines(_ descriptor: Int32, through end: UInt64, needles: [String],
                                           _ body: (Data) -> Void) -> Int32 {
        if end == 0 || needles.isEmpty { return 0 }
        guard needles.count <= 64 else { return -1 }
        var markers = Data()
        var lengths = [Int]()
        for needle in needles {
            let length = needle.utf8.count
            guard length > 0, length <= 16_384 - markers.count else { return -1 }
            markers.append(contentsOf: needle.utf8)
            lengths.append(length)
        }
        return withoutActuallyEscaping(body) { visit in
            var callback = visit
            return markers.withUnsafeBytes { bytes in
                lengths.withUnsafeBufferPointer { sizes in
                    // The Rust reader borrows the callback until return. Swift Data owns
                    // every delivered line, including lines the caller retains after this read.
                    withUnsafeMutablePointer(to: &callback) { callbackPointer in
                        cr_transcript_match_file(descriptor, end, TranscriptLineCursor.lineBytes,
                            bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, sizes.baseAddress, sizes.count,
                            callbackPointer, { Task.isCancelled }, { context, record, count in
                                guard let context, let record else { return }
                                let visit = context.assumingMemoryBound(to: ((Data) -> Void).self).pointee
                                visit(Data(bytes: record, count: count))
                            })
                    }
                }
            }
        }
    }
    #endif

    static func parse(_ stamp: String) -> Date? {
        #if CODERIM_RUST_ACCOUNTING
        let length = stamp.utf8.count
        if (20...35).contains(length) {
            let seconds = cr_log_reference_date(stamp, length, true)
            if seconds.isFinite { return Date(timeIntervalSinceReferenceDate: seconds) }
        }
        #endif
        // Foundation formatters are mutable. Reuse a pair only on its owning thread.
        let dictionary = Thread.current.threadDictionary
        let key = "dev.coderim.TranscriptLines.dateReaders"
        if let readers = dictionary[key] as? DateReaders { return readers.date(from: stamp) }
        let readers = DateReaders()
        dictionary[key] = readers
        return readers.date(from: stamp)
    }

    private struct DateReaders {
        let fractional: ISO8601DateFormatter
        let whole: ISO8601DateFormatter

        init() {
            fractional = ISO8601DateFormatter()
            fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            whole = ISO8601DateFormatter()
            whole.formatOptions = [.withInternetDateTime]
        }

        func date(from stamp: String) -> Date? {
            fractional.date(from: stamp) ?? whole.date(from: stamp)
        }
    }
}

/// Keeps consumed bytes separate from the last completed line, so unfinished
/// appends are retained once and oversized records are discarded through newline.
struct TranscriptLineCursor {
    static let chunkBytes = 64 * 1024
    // shortcut: records over 1 MiB are skipped, raise only for a supported record needing more.
    static let lineBytes = 1024 * 1024
    private(set) var offset: UInt64 = 0
    private(set) var readOffset: UInt64 = 0
    private(set) var carry = Data()
    private(set) var discarding = false

    mutating func read(_ handle: FileHandle, through end: UInt64, _ body: (Data) -> Void) throws {
        defer { if carry.isEmpty { carry = Data() } }
        try handle.seek(toOffset: readOffset)
        while readOffset < end {
            guard !Task.isCancelled else { return }
            let chunk = try handle.read(upToCount: Int(min(UInt64(Self.chunkBytes), end - readOffset))) ?? Data()
            guard !chunk.isEmpty else { return }
            autoreleasepool {
                #if CODERIM_RUST_ACCOUNTING
                consume(chunk, body)
                #else
                var start = chunk.startIndex
                while start < chunk.endIndex {
                    let newline = chunk[start...].firstIndex(of: 0x0A)
                    let stop = newline ?? chunk.endIndex
                    let part = chunk[start..<stop]
                    if !discarding {
                        if carry.count + part.count <= Self.lineBytes { carry.append(part) }
                        else { carry = Data(); discarding = true }
                    }
                    readOffset += UInt64(part.count)
                    if let newline {
                        readOffset += 1
                        offset = readOffset
                        if !discarding { body(carry) }
                        carry.removeAll(keepingCapacity: true)
                        discarding = false
                        start = chunk.index(after: newline)
                    } else { break }
                }
                #endif
            }
        }
    }
    #if CODERIM_RUST_ACCOUNTING
    private mutating func consume(_ chunk: Data, _ body: (Data) -> Void) {
        chunk.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
            let bytes = raw.bindMemory(to: UInt8.self)
            guard let base = bytes.baseAddress else { return }
            withUnsafeTemporaryAllocation(of: CRTranscriptSpan.self, capacity: 128) { spans in
                spans.initialize(repeating: CRTranscriptSpan())
                defer { spans.deinitialize() }
                var consumed = 0
                while consumed < bytes.count {
                    let batch = consumed
                    let count = cr_transcript_plan(base + batch, bytes.count - batch, carry.count,
                                                   discarding, Self.lineBytes, spans.baseAddress, spans.count)
                    precondition(count > 0)
                    for span in spans.prefix(count) {
                        let end = batch + span.end
                        let length = end - consumed
                        let complete = span.action == CR_TRANSCRIPT_EMIT || span.action == CR_TRANSCRIPT_SKIP
                        let shouldKeep = span.action == CR_TRANSCRIPT_EMIT || span.action == CR_TRANSCRIPT_CARRY
                        if shouldKeep {
                            carry.append(base + consumed, count: length)
                        } else if !carry.isEmpty {
                            carry = Data()
                        }
                        consumed = end + (complete ? 1 : 0)
                        readOffset += UInt64(length) + (complete ? 1 : 0)
                        if complete {
                            offset = readOffset
                            if shouldKeep { body(carry) }
                            carry.removeAll(keepingCapacity: true)
                        }
                        discarding = span.action == CR_TRANSCRIPT_DISCARD
                    }
                }
            }
        }
    }
    #endif

}
