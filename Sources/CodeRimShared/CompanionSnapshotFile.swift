import Foundation
import Darwin
#if CODERIM_RUST_WIDGET_HISTORY || CODERIM_RUST_WIDGET_ROWS
import CCodeRimWidget
#endif
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

public enum CompanionSnapshotFile {
    public static var appGroup: String {
        Bundle.main.object(forInfoDictionaryKey: "CodexMeterAppGroup") as? String
            ?? "group.dev.codexmeter.CodexMeter"
    }
    public static var usesLocalFile: Bool {
        Bundle.main.object(forInfoDictionaryKey: "CodexMeterSnapshotTransport") as? String == "local-file"
    }
    public static let fileName = "snapshot.json"

    /// The CLI reads a separate owner-only copy without needing App Group entitlements.
    public static var cliURL: URL {
        // The widget's current home is its sandbox. Resolve the login user's home
        // before appending the one fixed file allowed by its local-build entitlement.
        loginHomeDirectory
            .appendingPathComponent("Library/Application Support/CodexMeter/Companion")
            .appendingPathComponent(fileName)
    }

    private static let loginHomeDirectory: URL = {
        // Foundation redirects even homeDirectory(forUser:) inside an app sandbox.
        // passwd is the OS account record, not an environment variable or user-supplied path.
        var entry = passwd()
        var found: UnsafeMutablePointer<passwd>?
        var buffer = [CChar](repeating: 0, count: max(16_384, Int(sysconf(_SC_GETPW_R_SIZE_MAX))))
        return buffer.withUnsafeMutableBufferPointer { storage in
            guard getpwuid_r(getuid(), &entry, storage.baseAddress, storage.count, &found) == 0,
                  found != nil, let directory = entry.pw_dir else {
                return FileManager.default.homeDirectoryForCurrentUser
            }
            return URL(fileURLWithPath: String(cString: directory), isDirectory: true)
        }
    }()

    public static var widgetURL: URL? {
        if usesLocalFile { return cliURL }
        return FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)?
            .appendingPathComponent("Companion", isDirectory: true)
            .appendingPathComponent(fileName)
    }

    public static func encode(_ snapshot: CompanionSnapshot, pretty: Bool = false) throws -> Data {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = pretty ? [.sortedKeys, .prettyPrinted] : [.sortedKeys]
        return try encoder.encode(snapshot)
    }

    public static func read(from url: URL) throws -> CompanionSnapshot {
        let data = try readRegularFile(from: url)
        #if CODERIM_RUST_WIDGET_ROWS
        // Large files can contain individual strings approaching the 1 MiB wire
        // limit. Avoid retaining those strings and a second copy of the source.
        if data.count > 131_072 {
            widgetReads.discard()
        } else if data.count >= 128 {
            return try widgetReads.read(data)
        }
        #endif
        return try decode(data)
    }

    private static func readRegularFile(from url: URL) throws -> Data {
        let limit = 1_048_576
        // URL metadata can already be cached by a caller. Keep the published file eligibility
        // checks and validate the opened descriptor before allocating space for its contents.
        let metadata = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
        guard url.isFileURL, metadata.isRegularFile == true, metadata.isSymbolicLink != true,
              let size = metadata.fileSize, size <= limit else { throw SnapshotError.invalidFile }
        func readError(_ status: Int32) -> NSError {
            let code: CocoaError.Code = switch status {
            case ENOENT: .fileReadNoSuchFile
            case EACCES, EPERM: .fileReadNoPermission
            case ENAMETOOLONG: .fileReadInvalidFileName
            default: .fileReadUnknown
            }
            return NSError(domain: NSCocoaErrorDomain, code: code.rawValue,
                           userInfo: [NSFilePathErrorKey: url.path, NSURLErrorKey: url,
                                      NSUnderlyingErrorKey: NSError(domain: NSPOSIXErrorDomain, code: Int(status))])
        }
        let descriptor = try url.withUnsafeFileSystemRepresentation { path in
            guard let path else { throw CocoaError(.fileReadInvalidFileName, userInfo: [NSURLErrorKey: url]) }
            let fd = Darwin.open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
            guard fd >= 0 else {
                let status = errno
                if status == ELOOP { throw SnapshotError.invalidFile }
                throw readError(status)
            }
            return fd
        }
        defer { Darwin.close(descriptor) }
        var info = stat()
        guard fstat(descriptor, &info) == 0 else { throw readError(errno) }
        guard info.st_mode & S_IFMT == S_IFREG, (0...Int64(limit)).contains(info.st_size) else {
            throw SnapshotError.invalidFile
        }

        func readBytes(into destination: UnsafeMutableRawPointer, count: Int) throws -> Int {
            var bytes: Int
            repeat {
                bytes = Darwin.read(descriptor, destination, count)
            } while bytes < 0 && errno == EINTR
            guard bytes >= 0 else { throw readError(errno) }
            return bytes
        }

        var data = Data(count: Int(info.st_size))
        var used = 0
        while true {
            if used == data.count {
                // An unchanged file ends here. Keep its exact-sized Data in the widget cache.
                var extra: UInt8 = 0
                if try readBytes(into: &extra, count: 1) == 0 { return data }
                guard used < limit else { throw SnapshotError.invalidFile }
                data.count = min(limit, used + 65_536)
                data[used] = extra
                used += 1
            } else {
                let count = try data.withUnsafeMutableBytes { buffer in
                    try readBytes(into: buffer.baseAddress!.advanced(by: used), count: buffer.count - used)
                }
                if count == 0 {
                    // A changing file can leave unused capacity. Cache only the received bytes.
                    return data.withUnsafeBytes { Data($0.prefix(used)) }
                }
                used += count
            }
        }
    }

    #if CODERIM_RUST_WIDGET_ROWS
    private enum CachedRead {
        case snapshot(Data, CompanionSnapshot)
        case retryAfter(Int)
    }

    private final class WidgetReads: @unchecked Sendable {
        private let lock = NSLock()
        private var last: CachedRead?

        func discard() { lock.withLock { last = nil } }

        func read(_ data: Data) throws -> CompanionSnapshot {
            var previous = lock.withLock {
                defer { last = nil }
                return last
            }
            let reused: CompanionSnapshot?
            let retryAfter: Int
            switch previous {
            case let .snapshot(bytes, snapshot):
                if bytes == data {
                    lock.withLock { last = previous }
                    return snapshot
                }
                reused = changedRows(data, previous: bytes, old: snapshot.providers)
                retryAfter = reused == nil ? 3 : 0
            case let .retryAfter(remaining):
                reused = nil
                retryAfter = remaining - 1
            case nil:
                reused = nil
                retryAfter = 0
            }
            previous = nil
            let snapshot = try reused ?? decode(data)
            guard snapshot.providers.count <= Int(CR_WIDGET_MAX_CACHED_PROVIDERS) else { return snapshot }
            // After wholesale replacements, release both the rows and their bytes.
            // Probe again after three full reads. Every call still reads the file.
            let next: CachedRead = retryAfter > 0 ? .retryAfter(retryAfter)
                : .snapshot(data, snapshot)
            lock.withLock { last = next }
            return snapshot
        }

        private func changedRows(_ data: Data, previous: Data, old: [CompanionProvider]) -> CompanionSnapshot? {
            return withUnsafeTemporaryAllocation(of: CRWidgetSnapshotRow.self, capacity: Int(CR_WIDGET_MAX_CACHED_PROVIDERS)) { rows in
                let count = previous.withUnsafeBytes { before in
                    data.withUnsafeBytes { after in
                        cr_widget_changed_rows(before.bindMemory(to: UInt8.self).baseAddress, before.count, old.count,
                                               after.bindMemory(to: UInt8.self).baseAddress, after.count,
                                               true, rows.baseAddress, rows.count)
                    }
                }
                if count == Int(CR_WIDGET_SAME_PROVIDER_ARRAY) {
                    let all = rows[0]
                    var envelope = Data(data.prefix(all.offset))
                    envelope.append(data[(all.offset + all.length)...])
                    guard var next = try? decode(envelope) else { return nil }
                    next.providers = old
                    return next
                }
                guard count > 0 else { return nil }
                // Decode the original header, changed rows and footer at their original
                // nesting depth. Errors go through the full decoder for the exact coding path.
                var changed = Data(data.prefix(rows[0].offset))
                var inserted = false
                for row in rows.prefix(count) where !row.unchanged {
                    if inserted { changed.append(UInt8(ascii: ",")) }
                    changed.append(data[row.offset..<(row.offset + row.length)])
                    inserted = true
                }
                let last = rows[count - 1]
                changed.append(data[(last.offset + last.length)...])
                guard var next = try? decode(changed) else { return nil }
                var replacement = next.providers.makeIterator()
                var combined: [CompanionProvider] = []
                var ids: Set<String> = []
                combined.reserveCapacity(count)
                for i in 0..<count {
                    guard let provider = rows[i].unchanged ? old[i] : replacement.next(),
                          ids.insert(provider.id).inserted else { return nil }
                    combined.append(provider)
                }
                next.providers = combined
                return next
            }
        }
    }

    private static let widgetReads = WidgetReads()
    #endif

    private static func decode(_ data: Data) throws -> CompanionSnapshot {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let snapshot = try decoder.decode(CompanionSnapshot.self, from: data)
        guard snapshot.schemaVersion == CompanionSnapshot.currentSchemaVersion else {
            throw SnapshotError.unsupportedVersion
        }
        guard Set(snapshot.providers.map(\.id)).count == snapshot.providers.count,
              snapshot.providers.allSatisfy({ provider in
                  (provider.localUsage.map { usage in
                      usage.scope == "this-mac" && usage.totals.values.allSatisfy {
                          $0.inputTokens >= 0 && $0.outputTokens >= 0 && $0.cachedInputTokens >= 0
                              && $0.cachedInputTokens <= $0.inputTokens
                      }
                  } ?? true)
                  && (provider.history.map(validHistory) ?? true)
                  && provider.limits.staleAfterSeconds.isFinite
                  && (1...3600).contains(provider.limits.staleAfterSeconds)
                  && provider.limits.windows.allSatisfy { window in
                      (window.usedPercent.map { $0.isFinite && $0 >= 0 } ?? true)
                          && (window.usedCount.map { $0 >= 0 } ?? true)
                          && (window.remainingCount.map { $0 >= 0 } ?? true)
                  }
              }) else { throw SnapshotError.invalidFile }
        return snapshot
    }

    private static func validHistory(_ history: CompanionHistory) -> Bool {
        guard history.scope == "this-mac", history.days.count <= 366 else { return false }
        #if CODERIM_RUST_WIDGET_HISTORY
        return withUnsafeTemporaryAllocation(of: CRWidgetHistoryDay.self, capacity: history.days.count) { buffer in
            for (index, day) in history.days.enumerated() {
                buffer.initializeElement(at: index, to: CRWidgetHistoryDay(
                    reference_seconds: day.date.timeIntervalSinceReferenceDate, tokens: day.tokens,
                    cost: day.estimatedCostUSD ?? 0))
            }
            return cr_widget_valid_history(buffer.baseAddress, buffer.count, history.totalTokens, history.estimatedCostUSD ?? 0)
        }
        #else
        return history.totalTokens >= 0
            && Set(history.days.map(\.date)).count == history.days.count
            && history.days.map(\.date) == history.days.map(\.date).sorted()
            && (history.estimatedCostUSD.map { $0.isFinite && $0 >= 0 } ?? true)
            && history.days.allSatisfy {
                $0.tokens >= 0 && ($0.estimatedCostUSD.map { $0.isFinite && $0 >= 0 } ?? true)
            }
        #endif
    }

    public static func write(_ snapshot: CompanionSnapshot, to url: URL) throws {
        try write(to: url) { try encode(snapshot) }
    }

    static func write(to url: URL, encoded: () throws -> Data) throws {
        #if CODERIM_RUST_ACCOUNTING
        if url.isFileURL {
            let data: Data
            do {
                data = try encoded()
            } catch {
                // Preserve directory creation and failure precedence for an unencodable snapshot.
                try prepareDestination(url)
                throw error
            }
            func publish() -> Int32 {
                url.withUnsafeFileSystemRepresentation { path in
                    data.withUnsafeBytes { bytes in
                        cr_publish_companion_file(path, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
                    }
                }
            }
            var status = publish()
            if status != 0 && status != ELOOP {
                // An existing directory was already checked through its open descriptor.
                // Use Foundation's original directory creation and errors on failure.
                try prepareDestination(url)
                if status == ENOENT { status = publish() }
            }
            if status == ELOOP { throw SnapshotError.invalidFile }
            if status != 0 { throw writeError(status, url: url) }
            return
        }
        #endif
        try prepareDestination(url)
        let data = try encoded()
        try data.write(to: url, options: [.atomic])
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    private static func prepareDestination(_ url: URL) throws {
        let directory = url.deletingLastPathComponent()
        for candidate in [directory, url] {
            if (try? candidate.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == true {
                throw SnapshotError.invalidFile
            }
        }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func writeError(_ status: Int32, url: URL) -> NSError {
        let code: CocoaError.Code = switch status {
        case ENOENT: .fileNoSuchFile
        case EACCES, EPERM: .fileWriteNoPermission
        case ENAMETOOLONG: .fileWriteInvalidFileName
        case ENOSPC, EDQUOT: .fileWriteOutOfSpace
        case EROFS: .fileWriteVolumeReadOnly
        case EEXIST: .fileWriteFileExists
        default: .fileWriteUnknown
        }
        return NSError(domain: NSCocoaErrorDomain, code: code.rawValue,
                       userInfo: [NSFilePathErrorKey: url.path, NSURLErrorKey: url,
                                  NSUnderlyingErrorKey: NSError(domain: NSPOSIXErrorDomain, code: Int(status))])
    }
    #endif

    public enum SnapshotError: Error, LocalizedError {
        case invalidFile, unsupportedVersion

        public var errorDescription: String? {
            switch self {
            case .invalidFile: "The usage snapshot is invalid."
            case .unsupportedVersion: "Update the CodeRim CLI to read this snapshot version."
            }
        }
    }
}
