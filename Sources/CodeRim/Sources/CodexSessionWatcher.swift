import CoreServices
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

final class CodexSessionWatcher: @unchecked Sendable {
    private let roots: [URL]
    private let sourceRoots: [String]
    #if CODERIM_RUST_ACCOUNTING
    private let asciiRoots: [UInt8]?
    #endif
    private let queue = DispatchQueue(label: "dev.coderim.session-watcher", qos: .utility)
    private let lock = NSLock()
    private var stream: FSEventStreamRef?
    private let continuation: AsyncStream<Void>.Continuation
    let events: AsyncStream<Void>

    init(roots: [URL], sourceRoots: [URL]? = nil) {
        self.roots = roots
        self.sourceRoots = Array(Set((sourceRoots ?? roots).flatMap {
            [$0.standardizedFileURL.path, $0.resolvingSymlinksInPath().standardizedFileURL.path]
        }))
        #if CODERIM_RUST_ACCOUNTING
        if self.sourceRoots.allSatisfy({ !$0.isEmpty && $0.utf8.allSatisfy { $0 > 0 && $0 < 128 } }) {
            self.asciiRoots = self.sourceRoots.flatMap { Array($0.utf8) + [0] }
        } else {
            self.asciiRoots = nil
        }
        #endif
        let pair = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
        events = pair.stream
        continuation = pair.continuation
    }

    func start() {
        lock.lock()
        defer { lock.unlock() }
        guard stream == nil else { return }

        var context = FSEventStreamContext(
            version: 0,
            info: Unmanaged.passUnretained(self).toOpaque(),
            retain: { pointer in
                guard let pointer else { return nil }
                _ = Unmanaged<CodexSessionWatcher>.fromOpaque(pointer).retain()
                return UnsafeRawPointer(pointer)
            },
            release: { pointer in
                guard let pointer else { return }
                Unmanaged<CodexSessionWatcher>.fromOpaque(pointer).release()
            },
            copyDescription: nil
        )
        let paths = roots.map(\.path) as CFArray
        let flags = FSEventStreamCreateFlags(
            kFSEventStreamCreateFlagFileEvents
                | kFSEventStreamCreateFlagWatchRoot
                | kFSEventStreamCreateFlagNoDefer
                | kFSEventStreamCreateFlagUseCFTypes
        )
        guard let created = FSEventStreamCreate(
            nil,
            { _, contextInfo, count, paths, eventFlags, _ in
                guard let contextInfo else { return }
                let watcher = Unmanaged<CodexSessionWatcher>.fromOpaque(contextInfo).takeUnretainedValue()
                let changedPaths = Unmanaged<CFArray>.fromOpaque(paths).takeUnretainedValue() as! [String]
                for index in 0..<count {
                    if watcher.shouldRefresh(path: changedPaths[index], flags: eventFlags[index]) {
                        watcher.continuation.yield(())
                        break
                    }
                }
            },
            &context,
            paths,
            FSEventStreamEventId(kFSEventStreamEventIdSinceNow),
            0.25,
            flags
        ) else { return }

        FSEventStreamSetDispatchQueue(created, queue)
        guard FSEventStreamStart(created) else {
            FSEventStreamInvalidate(created)
            FSEventStreamRelease(created)
            return
        }
        stream = created
    }

    /// Parent directories are watched so a missing source root can appear.
    /// Editor databases, auth files and logs beside those roots are not usage.
    func shouldRefresh(path: String, flags: FSEventStreamEventFlags) -> Bool {
        let rescanFlags = FSEventStreamEventFlags(
            kFSEventStreamEventFlagMustScanSubDirs | kFSEventStreamEventFlagUserDropped
                | kFSEventStreamEventFlagKernelDropped | kFSEventStreamEventFlagEventIdsWrapped
                | kFSEventStreamEventFlagRootChanged
                | kFSEventStreamEventFlagMount | kFSEventStreamEventFlagUnmount
        )
        if flags & rescanFlags != 0 { return true }
        return matchesEventPath(path, flags: flags)
    }

    // Keep Foundation URL setup off the immediate rescan path.
    private func matchesEventPath(_ path: String, flags: FSEventStreamEventFlags) -> Bool {
        let url = URL(filePath: path, directoryHint: .inferFromPath)
        let standard = url.standardizedFileURL.path
        if matchesSource(standard) { return true }

        // After unlink, the event may retain /private/tmp or /private/var while
        // the registered root uses /tmp or /var. Check the exact name first.
        // Only accept the alias if Foundation confirms the surviving parent.
        if flags & FSEventStreamEventFlags(kFSEventStreamEventFlagItemRemoved) != 0,
           path.hasPrefix("/private/"), standard == path, !path.utf8.contains(0) {
            let alias = String(path.dropFirst("/private".count))
            if matchesSource(alias),
               url.deletingLastPathComponent().standardizedFileURL.path == (alias as NSString).deletingLastPathComponent {
                return true
            }
        }
        let resolved = url.resolvingSymlinksInPath().standardizedFileURL.path
        return resolved != standard && matchesSource(resolved)
    }

    private func matchesSource(_ path: String) -> Bool {
        #if CODERIM_RUST_ACCOUNTING
        if let asciiRoots {
            var path = path
            let result = path.withUTF8 { bytes in
                cr_watch_path(asciiRoots, asciiRoots.count, bytes.baseAddress, bytes.count)
            }
            if result < 2 { return result == 1 }
        }
        #endif
        return sourceRoots.contains { root in
            path == root || path.hasPrefix(root + "/") || root.hasPrefix(path + "/")
        }
    }

    func stop() {
        lock.lock()
        let active = stream
        stream = nil
        lock.unlock()

        if let active {
            FSEventStreamStop(active)
            FSEventStreamInvalidate(active)
            FSEventStreamRelease(active)
        }
        continuation.finish()
    }

    deinit {
        stop()
    }
}
