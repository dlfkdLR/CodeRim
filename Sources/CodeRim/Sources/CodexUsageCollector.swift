import CodeRimUsageCore
import CryptoKit
import Darwin
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

struct CollectorRefreshResult: Sendable {
    let snapshot: UsageSnapshot
    let sourceCount: Int
    let processedBytes: Int64
    let fingerprintBytesRead: Int64
    let statistics: DataStatistics
    let hasMoreWork: Bool
    let maintenanceWarning: String?
    let analyticsRevision: UInt64
}

struct DataStatistics: Equatable, Sendable {
    let databaseBytes: Int64
    let oldestRecord: Date?
    let newestRecord: Date?

    static let empty = DataStatistics(databaseBytes: 0, oldestRecord: nil, newestRecord: nil)
}

private struct SourceProcessResult {
    // Charge bytes as they are read, before a later validation or write can fail.
    var processedBytes: Int64 = 0
    var fingerprintBytesRead: Int64 = 0
    var hasMore = false
    // The time budget can expire after the last complete row, before an EOF read.
    var committedThroughEnd = false
}

#if CODERIM_RUST_ACCOUNTING
private typealias CollectorRefreshPass = CRSourceRefreshPass
#else
private struct CollectorRefreshPass {
    var cursor = 0, visited = 0, preferred_plus_one = 0
    var processed: Int64 = 0, fingerprint: Int64 = 0
    var has_more: UInt8 = 0
}
#endif

private extension CollectorRefreshPass {
    mutating func next(count: Int, maximumBytes: Int64, beforeDeadline: Bool) -> (index: Int, bytes: Int64)? {
        let minimum = Int64((CodexJSONLParser.maximumLineBytes + 1) * 2)
        #if CODERIM_RUST_ACCOUNTING
        let step = cr_source_refresh_next(&self, count, maximumBytes, minimum, beforeDeadline ? 1 : 0)
        return step.byte_limit > 0 ? (step.index, step.byte_limit) : nil
        #else
        let remaining = maximumBytes - processed - fingerprint
        guard remaining > 0, visited == 0 || beforeDeadline else {
            has_more = 1
            return nil
        }
        let index = cursor
        visited += 1
        cursor = (index + 1) % count
        let reserve = visited < count && remaining >= minimum * 2 ? minimum : 0
        return (index, remaining - reserve)
        #endif
    }

    mutating func complete(_ result: SourceProcessResult, at index: Int) {
        #if CODERIM_RUST_ACCOUNTING
        cr_source_refresh_complete(&self, index, result.processedBytes,
                                   result.fingerprintBytesRead, result.hasMore ? 1 : 0)
        #else
        if result.hasMore {
            has_more = 1
            if preferred_plus_one == 0, processed != 0 || fingerprint != 0 { preferred_plus_one = index + 1 }
        }
        processed += result.processedBytes
        fingerprint += result.fingerprintBytesRead
        #endif
    }
}

/// Keep just the part already checked, including visits across the end of the list.
private struct PausedSourceScan {
    let sourceCount: Int
    let cursor: Int
    let checked: [CodexSessionSource]

    init(sources: [CodexSessionSource], pass: CollectorRefreshPass) {
        sourceCount = sources.count
        cursor = pass.cursor
        let start = pass.cursor + sources.count - pass.visited
        checked = (0..<pass.visited).map { sources[(start + $0) % sources.count] }
    }

    func matchingVisits(in sources: [CodexSessionSource], at index: Int) -> Int {
        guard sources.count == sourceCount, index == cursor else { return 0 }
        let start = cursor + sourceCount - checked.count
        for i in checked.indices where checked[i] != sources[(start + i) % sourceCount] {
            return 0
        }
        return checked.count
    }
}

private enum CollectorResourceLimits {
    // Streaming buffers remain 256 KiB; fewer continuation passes avoid
    // repeated discovery and aggregation while authenticating a large prefix.
    static let maximumBytesPerRefresh: Int64 = 128 * 1_024 * 1_024
    static let maximumParsingBytesPerSource: Int64 = 16 * 1_024 * 1_024
    /// A work budget per pass, not a hard deadline: no new source is started after it, and a source in
    /// progress stops at its next line boundary; byte limits bound how far any one read can run past it.
    static let maximumRefreshDuration: Duration = .seconds(5)
}

actor CodexUsageCollector {
    @TaskLocal static var afterSourceReadForTesting: (@Sendable (URL, Int64) throws -> Void)?

    private let provider: UsageProvider
    private let database: SQLiteDatabase
    /// The store watches exactly the directories this collector scans.
    let roots: [URL]
    private let discovery = CodexSourceDiscovery()
    private let maximumBytesPerRefresh: Int64
    private let maximumRefreshDuration: Duration
    private var sourceFingerprintKeyData: Data?
    private let sourceReader = SourceIntegrityReader()
    // Actor isolation ends at each await. One import must own the file cursors,
    // snapshots and checkpoint state until its last database call returns.
    private var importing = false
    private var importWaiters: [(id: UUID, waiter: CheckedContinuation<Void, any Error>)] = []
    private var nextSourcePath: String?
    private var pausedScan: PausedSourceScan?
    /// The last per-source write the database rejected; kept for diagnostics, never shown as a number.
    private(set) var lastSourceWriteFailure: String?
    private var analyticsRevision: UInt64 = 0
    private var lastImportEpoch: Int64?
    // A budgeted pass may visit only unrelated files. Keep failed checkpoint
    // keys until those files finish importing or leave the discovered set.
    // Period-specific corrections remain the database's responsibility.
    private var skippedSourceKeys: Set<String> = []
    // A pending scan can wrap back to a failed source. Retain the failed
    // indices and the discovery order, without keeping up to 50,000 URLs.
    private var failedScan: (version: SHA256.Digest, indices: IndexSet)?

    init(
        database: SQLiteDatabase,
        roots: [URL],
        provider: UsageProvider = .codex,
        maximumBytesPerRefresh: Int64 = CollectorResourceLimits.maximumBytesPerRefresh,
        maximumRefreshDuration: Duration = CollectorResourceLimits.maximumRefreshDuration
    ) {
        self.database = database
        self.provider = provider
        self.roots = roots
        self.maximumBytesPerRefresh = max(
            Int64((CodexJSONLParser.maximumLineBytes + 1) * 2),
            maximumBytesPerRefresh
        )
        self.maximumRefreshDuration = maximumRefreshDuration
    }

    func cachedSnapshot(now: Date = Date(), calendar: Calendar = .current, weekStart: WeekStart) async throws -> UsageSnapshot {
        var snapshot = try await database.usageSnapshot(now: now, calendar: calendar, weekStart: weekStart)
        if !skippedSourceKeys.isEmpty { snapshot.quality = .partial }
        return snapshot
    }

    func analyticsSnapshot(
        range: AnalyticsRange,
        through end: Date = Date(),
        calendar: Calendar = .current
    ) async throws -> AnalyticsSnapshot {
        let snapshot = try await database.analyticsSnapshot(range: range, through: end, calendar: calendar)
        guard provider == .codex else { return snapshot }
        let directories = Set(roots.map { $0.deletingLastPathComponent() })
        let threads = directories.flatMap { directory in
            CodexStore.threads(in: directory.appendingPathComponent("state_5.sqlite"),
                               desktopStore: directory.appendingPathComponent("sqlite/codex-dev.db"),
                               includeArchived: true)
        }
        let genericProjects = Set(snapshot.projects.lazy.filter { CodexStore.Thread.isGeneric($0.name) }.map(\.id))
        // If every visible project needs a name, the full membership read already has the right cost.
        let requested = !genericProjects.isEmpty && genericProjects.count == snapshot.projects.count ? nil : genericProjects
        let projectSessions = try await database.projectSessionIDs(from: snapshot.interval.start, through: end,
                                                                  matching: requested)
        let catalog = CodexAnalyticsNames(threads: threads, snapshot: snapshot)
        var displayed = catalog.applying(projectSessions: projectSessions)
        if range == .allTime {
            let cutoff = try await database.importCutoff()
            displayed.indexedChats = catalog.indexedChats(cutoff: cutoff)
        }
        return displayed
    }

    private func beginImport() async throws {
        guard importing else {
            importing = true
            return
        }
        let id = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (waiter: CheckedContinuation<Void, any Error>) in
                guard !Task.isCancelled else {
                    waiter.resume(throwing: CancellationError())
                    return
                }
                importWaiters.append((id, waiter))
            }
        } onCancel: {
            Task { await self.cancelImportWaiter(id) }
        }
    }

    private func cancelImportWaiter(_ id: UUID) {
        guard let index = importWaiters.firstIndex(where: { $0.id == id }) else { return }
        importWaiters.remove(at: index).waiter.resume(throwing: CancellationError())
    }

    private func endImport() {
        if importWaiters.isEmpty {
            importing = false
        } else {
            // Transfer ownership before resuming. A cancelled successor releases
            // it from its own defer, without advancing or clearing the database.
            importWaiters.removeFirst().waiter.resume()
        }
    }

    func refresh(now: Date = Date(), calendar: Calendar = .current, weekStart: WeekStart) async throws -> CollectorRefreshResult {
        try await beginImport()
        defer { endImport() }
        try Task.checkCancellation()
        return try await refreshSources(now: now, calendar: calendar, weekStart: weekStart)
    }

    private func refreshSources(now: Date, calendar: Calendar, weekStart: WeekStart) async throws -> CollectorRefreshResult {
        // The pass budget starts before discovery, so listing many sources counts against it too.
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: maximumRefreshDuration)
        // A thrown refresh must leave every failed source eligible for retry.
        // Only publish a continuation after the snapshot and statistics succeed.
        let priorFailures = failedScan
        failedScan = nil
        // Drain Foundation's transient URLs and strings before the next
        // suspension. Several budgeted passes can run on the same executor.
        let sources = try autoreleasepool { try discovery.discover(in: roots) }
        var scanVersion: SHA256.Digest?
        var failures = IndexSet()
        var unfinishedSource = false
        var pass = CollectorRefreshPass()
        if let nextSourcePath {
            pass.cursor = sources.firstIndex { $0.url.path == nextSourcePath } ?? 0
        }
        let importPolicy = try await database.importPolicy()
        if lastImportEpoch != importPolicy.dataEpoch {
            analyticsRevision &+= 1
            lastImportEpoch = importPolicy.dataEpoch
            skippedSourceKeys.removeAll()
            pausedScan = nil
        } else if let priorFailures {
            scanVersion = Self.discoveryVersion(sources)
            if priorFailures.version == scanVersion { failures = priorFailures.indices }
        }
        pass.visited = pausedScan?.matchingVisits(in: sources, at: pass.cursor) ?? 0
        pausedScan = nil
        let priorVisits = pass.visited
        // Only hash the entire list when there is state to prune. Reuse the
        // resulting keys for the individual checkpoint reads below.
        let needsPruning = sourceReader.hasCachedSources || !skippedSourceKeys.isEmpty
        let checkpointKeys = needsPruning ? autoreleasepool { sources.map(Self.checkpointKey) } : nil
        if let checkpointKeys {
            let activeKeys = Set(checkpointKeys)
            sourceReader.prune(activeKeys: activeKeys)
            skippedSourceKeys.formIntersection(activeKeys)
        }
        while pass.visited < sources.count {
            try Task.checkCancellation()
            // A pending import needs another full rotation, even if we run out
            // of time before reaching it. Budget exhaustion alone can resume.
            let hadPendingRead = pass.has_more != 0
            guard let step = pass.next(count: sources.count, maximumBytes: maximumBytesPerRefresh,
                                       beforeDeadline: pass.visited == priorVisits || clock.now < deadline) else {
                if !hadPendingRead {
                    pausedScan = PausedSourceScan(sources: sources, pass: pass)
                }
                break
            }
            // Preserve the next source even when cancellation interrupts this one.
            nextSourcePath = sources[pass.cursor].url.path
            // Re-reading two rejected prefixes on alternate passes can keep
            // both pending forever. A changed input list starts a fresh attempt.
            if failures.contains(step.index) { continue }
            let source = sources[step.index]
            let key = checkpointKeys?[step.index] ?? Self.checkpointKey(source)
            var result = SourceProcessResult()
            do {
                try await process(
                    source,
                    checkpointKey: key,
                    importCutoff: importPolicy.cutoff,
                    expectedEpoch: importPolicy.dataEpoch,
                    maximumBytes: step.bytes,
                    deadline: deadline,
                    result: &result
                )
                if !result.hasMore || result.committedThroughEnd {
                    skippedSourceKeys.remove(key)
                } else {
                    unfinishedSource = true
                }
            } catch {
                switch error {
                case is SourceReadError: break
                case let SQLiteDatabaseError.step(message): lastSourceWriteFailure = message
                default: throw error
                }
                // A failed file can stay discoverable indefinitely. Free its clone
                // even if reopening failed before selectRead. Retry from the stored
                // checkpoint and keep results partial until this source catches up.
                sourceReader.discardRead(key)
                skippedSourceKeys.insert(key)
                failures.insert(step.index)
            }
            pass.complete(result, at: step.index)
        }

        if pass.preferred_plus_one != 0 { nextSourcePath = sources[pass.preferred_plus_one - 1].url.path }

        let snapshot = try await cachedSnapshot(now: now, calendar: calendar, weekStart: weekStart)
        let statistics = try await database.dataStatistics()
        // An EOF confirmation can keep the scheduler running after every row
        // is durable. Retry skipped sources on that next rotation. Keep their
        // deferral only while this scan still needs bytes or has unvisited files.
        if pass.has_more != 0, !failures.isEmpty, unfinishedSource || pass.visited < sources.count {
            failedScan = (scanVersion ?? Self.discoveryVersion(sources), failures)
        }
        return CollectorRefreshResult(
            snapshot: snapshot,
            sourceCount: sources.count,
            processedBytes: pass.processed,
            fingerprintBytesRead: pass.fingerprint,
            statistics: statistics,
            hasMoreWork: pass.has_more != 0,
            maintenanceWarning: nil,
            analyticsRevision: analyticsRevision
        )
    }

    func rebuild(now: Date = Date(), calendar: Calendar = .current, weekStart: WeekStart) async throws -> CollectorRefreshResult {
        try await beginImport()
        defer { endImport() }
        try Task.checkCancellation()
        let sources = try discovery.discover(in: roots, forRebuild: true)
        let replay = try await database.replaceStatistics { [roots, provider, maximumBytesPerRefresh, maximumRefreshDuration] writer, policy in
            let importer = CodexUsageCollector(database: writer, roots: roots, provider: provider,
                maximumBytesPerRefresh: maximumBytesPerRefresh, maximumRefreshDuration: maximumRefreshDuration)
            return try await importer.replay(sources, policy: policy)
        }
        skippedSourceKeys.removeAll()
        failedScan = nil
        sourceReader.reset()
        nextSourcePath = nil
        pausedScan = nil
        analyticsRevision &+= 1
        let snapshot = try await database.usageSnapshot(now: now, calendar: calendar, weekStart: weekStart)
        return CollectorRefreshResult(snapshot: snapshot, sourceCount: sources.count,
            processedBytes: replay.processed, fingerprintBytesRead: replay.fingerprint,
            statistics: try await database.dataStatistics(), hasMoreWork: replay.growing,
            maintenanceWarning: nil, analyticsRevision: analyticsRevision)
    }

    /// Only the private writer may replay. A source error aborts the rebuild.
    /// Keep each read bounded and leave newly appended bytes for normal refresh.
    private func replay(_ sources: [CodexSessionSource], policy: ImportPolicy) async throws
        -> (processed: Int64, fingerprint: Int64, growing: Bool) {
        var processed: Int64 = 0, fingerprint: Int64 = 0
        var growing = false
        for source in sources {
            let key = Self.checkpointKey(source)
            var previousOffset: Int64 = 0
            while true {
                try Task.checkCancellation()
                var result = SourceProcessResult()
                try await process(source, checkpointKey: key, importCutoff: policy.cutoff,
                    expectedEpoch: policy.dataEpoch, maximumBytes: maximumBytesPerRefresh,
                    deadline: ContinuousClock.now.advanced(by: maximumRefreshDuration),
                    rebuilding: true, result: &result)
                processed += result.processedBytes
                fingerprint += result.fingerprintBytesRead
                guard result.hasMore else {
                    guard result.processedBytes >= source.size - previousOffset else {
                        throw SourceReadError.sourceChangedDuringRead
                    }
                    break
                }
                // A line split across two reads is counted twice in processedBytes.
                // Only the persisted checkpoint proves how much was imported.
                let offset = try await database.checkpoint(for: key)?.committedOffset ?? 0
                if offset > source.size || (offset == source.size && previousOffset == offset) {
                    growing = true
                    break
                }
                guard offset > previousOffset || (result.processedBytes == 0 && result.fingerprintBytesRead > 0) else {
                    throw SourceReadError.sourceChangedDuringRead
                }
                previousOffset = offset
            }
            sourceReader.reset()
        }
        return (processed, fingerprint, growing)
    }

    func clearLocalHistory(at cutoff: Date = Date(), calendar: Calendar = .current, weekStart: WeekStart) async throws -> CollectorRefreshResult {
        try await beginImport()
        defer { endImport() }
        try Task.checkCancellation()
        sourceReader.reset()
        let compactionStatus = try await database.clearLocalHistory(
            at: cutoff, preservesMessageExclusions: provider == .claude
        )
        analyticsRevision &+= 1
        let result = try await refreshSources(now: cutoff, calendar: calendar, weekStart: weekStart)
        return CollectorRefreshResult(
            snapshot: result.snapshot,
            sourceCount: result.sourceCount,
            processedBytes: result.processedBytes,
            fingerprintBytesRead: result.fingerprintBytesRead,
            statistics: result.statistics,
            hasMoreWork: result.hasMoreWork,
            maintenanceWarning: compactionStatus == .deferred
                ? "History cleared; secure compaction will need another attempt"
                : nil,
            analyticsRevision: result.analyticsRevision
        )
    }

    // Transient to this process. Frame both strings by their byte counts
    // and include every field used to identify an ordered discovery result.
    // This never replaces the authenticated prefix or authorizes a commit.
    private static func discoveryVersion(_ sources: [CodexSessionSource]) -> SHA256.Digest {
        autoreleasepool {
            var digest = SHA256()
            var fields = [Int64](repeating: 0, count: 4)
            for source in sources {
                var location = source.url.absoluteString
                var identity = source.identity
                fields[0] = Int64(location.utf8.count)
                fields[1] = Int64(identity.utf8.count)
                fields[2] = source.size
                fields[3] = source.modificationTimeNanoseconds
                fields.withUnsafeBytes { digest.update(bufferPointer: $0) }
                location.withUTF8 { digest.update(bufferPointer: UnsafeRawBufferPointer($0)) }
                identity.withUTF8 { digest.update(bufferPointer: UnsafeRawBufferPointer($0)) }
            }
            return digest.finalize()
        }
    }

    private static func checkpointKey(_ source: CodexSessionSource) -> String {
        UsageStorageIdentity.digest(source.url.standardizedFileURL.path)
    }

    private func process(
        _ source: CodexSessionSource,
        checkpointKey: String,
        importCutoff: Date?,
        expectedEpoch: Int64,
        maximumBytes: Int64,
        deadline: ContinuousClock.Instant,
        rebuilding: Bool = false,
        result: inout SourceProcessResult
    ) async throws {
        var checkpoint = try await database.checkpoint(for: checkpointKey)
            ?? SourceCheckpoint.fresh(sourcePath: checkpointKey, fileIdentity: source.identity)
        let previousCheckpoint = checkpoint
        let fingerprintKey = try await sourceFingerprintKey()

        let opened = try sourceReader.open(source)
        let liveHandle = opened.handle
        defer { try? liveHandle.close() }
        var handle = liveHandle
        var openedStat = opened.metadata
        switch sourceReader.selectRead(key: checkpointKey, descriptor: liveHandle.fileDescriptor,
            metadata: openedStat, checkpoint: checkpoint, snapshotThreshold: maximumBytesPerRefresh / 2) {
        case .live: break
        case .snapshot(let snapshot):
            handle = snapshot.handle
            openedStat = snapshot.metadata
        case .deferred:
            result.hasMore = true
            return
        }
        var snapshotCompleted = false
        defer { sourceReader.finishRead(key: checkpointKey, completed: snapshotCompleted) }
        func liveHasBytes(after offset: Int64) -> Bool {
            var current = stat()
            return fstat(liveHandle.fileDescriptor, &current) == 0 && Int64(current.st_size) > offset
        }
        let openedSize = Int64(openedStat.st_size)
        let openedModificationTime = sourceReader.modificationTimeNanoseconds(openedStat)
        let openedStatusChangeTime = sourceReader.statusChangeTimeNanoseconds(openedStat)

        let sameSizeMutation = checkpoint.observedSize > 0
            && checkpoint.observedSize == openedSize
            && checkpoint.modificationTimeNanoseconds > 0
            && checkpoint.modificationTimeNanoseconds != openedModificationTime
        let unchangedSource = checkpoint.contentFingerprint.isEmpty == false
            && checkpoint.observedSize == openedSize
            && checkpoint.modificationTimeNanoseconds == openedModificationTime
            && checkpoint.committedOffset >= openedSize
            && checkpoint.hasPendingImport == false
        if checkpoint.fileIdentity != source.identity
            || openedSize < checkpoint.committedOffset
            || sameSizeMutation {
            checkpoint = SourceCheckpoint.fresh(
                sourcePath: checkpointKey,
                fileIdentity: source.identity,
                generation: checkpoint.generation + 1
            )
        } else if unchangedSource {
            snapshotCompleted = true
            result.hasMore = liveHasBytes(after: checkpoint.committedOffset)
            return
        }

        var fingerprintAccumulator = sourceReader.accumulator(key: checkpointKey, checkpoint: checkpoint,
            keyData: fingerprintKey, metadata: openedStat)
        if checkpoint.committedOffset > 0,
           openedSize >= checkpoint.committedOffset {
            let advance = try fingerprintAccumulator.advance(
                fileDescriptor: handle.fileDescriptor,
                to: checkpoint.committedOffset,
                maximumBytes: maximumBytes
            ) { result.fingerprintBytesRead += $0 }
            guard advance.reachedTarget else {
                sourceReader.cacheFingerprintState(
                    checkpointKey: checkpointKey,
                    checkpoint: checkpoint,
                    observedSize: openedSize,
                    modificationTimeNanoseconds: openedModificationTime,
                    fileDescriptor: handle.fileDescriptor,
                    accumulator: fingerprintAccumulator
                )
                result.hasMore = true
                return
            }
            try sourceReader.verifyOpenedSourceState(
                fileDescriptor: handle.fileDescriptor,
                expectedIdentity: source.identity,
                expectedSize: openedSize,
                expectedModificationTime: openedModificationTime,
                expectedStatusChangeTime: openedStatusChangeTime
            )
            sourceReader.invalidateFingerprint(checkpointKey)
            let fingerprintMatches: Bool
            if checkpoint.contentFingerprint.isEmpty {
                fingerprintMatches = true
            } else if checkpoint.contentFingerprint.hasPrefix(SourceFingerprintAccumulator.versionPrefix) {
                fingerprintMatches = checkpoint.contentFingerprint == fingerprintAccumulator.fingerprint
            } else {
                fingerprintMatches = checkpoint.contentFingerprint == fingerprintAccumulator.legacyFingerprint
            }
            if fingerprintMatches {
                checkpoint.contentFingerprint = fingerprintAccumulator.fingerprint
                fingerprintAccumulator.discardLegacyFingerprint()
            } else {
                sourceReader.invalidateFingerprint(checkpointKey)
                checkpoint = SourceCheckpoint.fresh(
                    sourcePath: checkpointKey,
                    fileIdentity: source.identity,
                    generation: checkpoint.generation + 1
                )
                fingerprintAccumulator = SourceFingerprintAccumulator(key: fingerprintKey)
            }
        }
        let remainingIOBudget = maximumBytes - result.fingerprintBytesRead
        let minimumScanBytes = Int64(CodexJSONLParser.maximumLineBytes + 1)
        guard remainingIOBudget >= minimumScanBytes * 2 else {
            snapshotCompleted = checkpoint.committedOffset >= openedSize
            // A changed prefix may have reset the generation using the last
            // bytes of this pass. Persist that reset before yielding, otherwise
            // the next pass reloads the old checkpoint and verifies forever.
            if checkpoint != previousCheckpoint {
                checkpoint.hasPendingImport = openedSize > checkpoint.committedOffset
                    || liveHasBytes(after: checkpoint.committedOffset)
                _ = try await database.commit(events: [], checkpoint: checkpoint,
                    normalizationState: nil, expectedEpoch: expectedEpoch)
                if analyticsMetadataChanged(checkpoint, from: previousCheckpoint) {
                    analyticsRevision &+= 1
                }
            }
            sourceReader.cacheFingerprintState(
                checkpointKey: checkpointKey,
                checkpoint: checkpoint,
                observedSize: openedSize,
                modificationTimeNanoseconds: openedModificationTime,
                fileDescriptor: handle.fileDescriptor,
                accumulator: fingerprintAccumulator
            )
            result.hasMore = openedSize > checkpoint.committedOffset || liveHasBytes(after: checkpoint.committedOffset)
            return
        }
        let scanByteBudget = min(remainingIOBudget / 2, CollectorResourceLimits.maximumParsingBytesPerSource)
        // After an EOF with a partial row, hasPendingImport is false. A later
        // rotation must still finish that same tail or several files can keep
        // rearming each other. Check the size after any generation reset.
        let needsBoundary = rebuilding || checkpoint.hasPendingImport || checkpoint.observedSize == openedSize
        checkpoint.observedSize = openedSize
        checkpoint.modificationTimeNanoseconds = openedModificationTime
        guard openedSize > checkpoint.committedOffset else {
            snapshotCompleted = true
            checkpoint.hasPendingImport = liveHasBytes(after: checkpoint.committedOffset)
            if checkpoint.contentFingerprint.isEmpty {
                try sourceReader.updateCheckpointFingerprint(
                    &checkpoint,
                    accumulator: &fingerprintAccumulator,
                    expectedFingerprint: fingerprintAccumulator.fingerprint,
                    expectedStatusChangeTime: openedStatusChangeTime,
                    fileDescriptor: handle.fileDescriptor,
                    bytesRead: &result.fingerprintBytesRead
                )
            }
            if checkpoint != previousCheckpoint {
                _ = try await database.commit(
                    events: [],
                    checkpoint: checkpoint,
                    normalizationState: nil,
                    expectedEpoch: expectedEpoch
                )
                if analyticsMetadataChanged(checkpoint, from: previousCheckpoint) {
                    analyticsRevision &+= 1
                }
            }
            sourceReader.cacheFingerprintState(
                checkpointKey: checkpointKey,
                checkpoint: checkpoint,
                observedSize: checkpoint.observedSize,
                modificationTimeNanoseconds: checkpoint.modificationTimeNanoseconds,
                fileDescriptor: handle.fileDescriptor,
                accumulator: fingerprintAccumulator
            )
            result.hasMore = checkpoint.hasPendingImport
            return
        }

        if checkpoint.sessionID == nil {
            checkpoint.sessionID = UsageStorageIdentity.sessionIdentifierFromFilename(source.url)
        }

        let initialState = if let sessionID = checkpoint.sessionID {
            try await database.normalizationState(for: sessionID)
        } else {
            UsageNormalizationState.empty
        }
        var session = SourceImportSession(checkpoint: checkpoint, state: initialState, provider: provider,
            sourceURL: source.url, importCutoff: importCutoff, projectKey: fingerprintKey,
            loadState: { [database] id in try await database.normalizationState(for: id) })
        let startingOffset = session.checkpoint.committedOffset
        var parsedFingerprintAccumulator = fingerprintAccumulator
        guard Darwin.lseek(handle.fileDescriptor, off_t(startingOffset), SEEK_SET) == off_t(startingOffset) else {
            throw SourceReadError.sourceUnavailable
        }

        var readOffset = startingOffset
        defer { result.processedBytes = readOffset - startingOffset }
        var stoppedForBudget = false
        let clock = ContinuousClock()
        // A timed-out first fragment has no durable cursor. On a return visit
        // or private rebuild, reach one line boundary, oversize skip or EOF
        // before yielding to the clock. The byte cap and cancellation still apply.
        func stopAtDeadline() -> Bool {
            clock.now >= deadline && (!needsBoundary
                || session.checkpoint.committedOffset > startingOffset
                || session.checkpoint.isSkippingOversizedLine)
        }
        #if CODERIM_RUST_ACCOUNTING
        let stream = try SourceImportStream(offset: startingOffset, budget: scanByteBudget,
            maximumLine: CodexJSONLParser.maximumLineBytes, codex: provider == .codex,
            skipping: session.checkpoint.isSkippingOversizedLine)
        while true {
            let count = try stream.read(descriptor: handle.fileDescriptor, deadlineExpired: stopAtDeadline())
            guard count > 0 else {
                stoppedForBudget = count == -2
                break
            }
            let chunkStartOffset = readOffset
            readOffset += Int64(count)
            try Self.afterSourceReadForTesting?(source.url, chunkStartOffset)
            try Task.checkCancellation()
            chunk: while true {
                let step = try stream.next(pendingEvents: session.pendingEvents.count) {
                    parsedFingerprintAccumulator.append($0)
                }
                session.checkpoint.isSkippingOversizedLine = stream.skipping
                switch step {
                case .row(let row, let position):
                    session.checkpoint.committedOffset = position
                    try await session.consume(row, position: position, preselected: provider == .codex)
                case .commit:
                    session.checkpoint.committedOffset = stream.committedOffset
                    try await commitSourceBatch(&session, previous: previousCheckpoint,
                        expectedEpoch: expectedEpoch, accumulator: &fingerprintAccumulator,
                        parsedFingerprint: parsedFingerprintAccumulator.fingerprint,
                        statusChangeTime: openedStatusChangeTime, descriptor: handle.fileDescriptor,
                        fingerprintBytesRead: &result.fingerprintBytesRead)
                case .end(let oversized, let evidencePosition):
                    session.checkpoint.committedOffset = stream.committedOffset
                    if oversized { session.normalizationState.quality = .partial }
                    if let evidencePosition { session.recordEvidence(position: evidencePosition, occurredAt: nil) }
                    break chunk
                }
            }
        }
        #else
        var completedLineCount = 0
        var lineBreaks = SourceLineBreaks()
        var lineBuffer = Data()
        lineBuffer.reserveCapacity(64 * 1024)
        var lineStartOffset = session.checkpoint.committedOffset
        var skippingOversizedLine = session.checkpoint.isSkippingOversizedLine

        while true {
            let scannedBytes = readOffset - startingOffset
            let deadlineExpired = stopAtDeadline()
            if scannedBytes >= scanByteBudget || (scannedBytes > 0 && deadlineExpired) {
                stoppedForBudget = true
                break
            }
            let readLimit = Int(min(Int64(256 * 1_024), scanByteBudget - scannedBytes))
            let chunk: Data
            do {
                chunk = try handle.read(upToCount: readLimit) ?? Data()
            } catch {
                throw SourceReadError.sourceUnavailable
            }
            guard !chunk.isEmpty else { break }
            let chunkStartOffset = readOffset
            readOffset += Int64(chunk.count)
            try Self.afterSourceReadForTesting?(source.url, chunkStartOffset)
            try Task.checkCancellation()

            // The retained prefix was scanned completely in the previous read.
            let retainedByteCount = lineBuffer.count
            if skippingOversizedLine {
                if let newline = chunk.firstIndex(of: 0x0A) {
                    let afterNewline = chunk.index(after: newline)
                    let consumed = chunk.distance(from: chunk.startIndex, to: afterNewline)
                    parsedFingerprintAccumulator.append(chunk[..<afterNewline])
                    session.checkpoint.committedOffset = chunkStartOffset + Int64(consumed)
                    session.checkpoint.isSkippingOversizedLine = false
                    lineStartOffset = session.checkpoint.committedOffset
                    skippingOversizedLine = false
                    lineBuffer.append(contentsOf: chunk[afterNewline...])
                } else {
                    parsedFingerprintAccumulator.append(chunk)
                    continue
                }
            } else {
                lineBuffer.append(chunk)
            }

            var consumedThrough = lineBuffer.startIndex
            var fingerprintStart = consumedThrough
            lineBreaks.start(at: lineBuffer.startIndex + retainedByteCount)
            while let run = lineBreaks.nextImportRun(in: lineBuffer, from: consumedThrough,
                                                     codex: provider == .codex, maxLines: 1_000 - completedLineCount) {
                if let selected = run.selected {
                    let position = lineStartOffset + Int64(selected.lowerBound - lineBuffer.startIndex)
                    // Ignored rows still advance the replay ledger before a metadata row is decoded.
                    session.checkpoint.committedOffset = position
                    try await session.consume(Data(lineBuffer[selected]), position: position, preselected: run.preselected)
                }
                completedLineCount += run.lines
                consumedThrough = run.end
                session.checkpoint.committedOffset = lineStartOffset + Int64(run.end - lineBuffer.startIndex)

                if completedLineCount >= 1_000 || session.pendingEvents.count >= 256 {
                    parsedFingerprintAccumulator.append(lineBuffer[fingerprintStart..<consumedThrough])
                    fingerprintStart = consumedThrough
                    try await commitSourceBatch(&session, previous: previousCheckpoint,
                        expectedEpoch: expectedEpoch, accumulator: &fingerprintAccumulator,
                        parsedFingerprint: parsedFingerprintAccumulator.fingerprint,
                        statusChangeTime: openedStatusChangeTime, descriptor: handle.fileDescriptor,
                        fingerprintBytesRead: &result.fingerprintBytesRead)
                    completedLineCount = 0
                }
            }

            if fingerprintStart < consumedThrough {
                parsedFingerprintAccumulator.append(lineBuffer[fingerprintStart..<consumedThrough])
            }
            if consumedThrough != lineBuffer.startIndex {
                let consumedCount = lineBuffer.distance(from: lineBuffer.startIndex, to: consumedThrough)
                lineBuffer.removeSubrange(lineBuffer.startIndex..<consumedThrough)
                lineStartOffset += Int64(consumedCount)
            }

            if lineBuffer.count > CodexJSONLParser.maximumLineBytes {
                parsedFingerprintAccumulator.append(lineBuffer)
                session.normalizationState.quality = .partial
                // Too long to read. If what was read of it is an accounting row (a Codex token count, or a
                // Claude assistant message, whose usage comes after its content), its tokens are missing.
                let marker = provider == .claude ? "\"type\":\"assistant\"" : "\"token_count\""
                if lineBuffer.range(of: Data(marker.utf8)) != nil {
                    session.recordEvidence(position: lineStartOffset, occurredAt: nil)
                }
                lineBuffer.removeAll(keepingCapacity: false)
                skippingOversizedLine = true
                session.checkpoint.isSkippingOversizedLine = true
            }
        }

        if skippingOversizedLine {
            session.checkpoint.committedOffset = readOffset
        }
        #endif
        var finalStat = stat()
        snapshotCompleted = !stoppedForBudget
        let hasFinalSize = fstat(liveHandle.fileDescriptor, &finalStat) == 0
        let sourceGrewWhileReading = hasFinalSize && Int64(finalStat.st_size) > readOffset
        session.checkpoint.hasPendingImport = stoppedForBudget || sourceGrewWhileReading

        if session.checkpoint.committedOffset > startingOffset || session.checkpoint != previousCheckpoint {
            try await commitSourceBatch(&session, previous: previousCheckpoint,
                expectedEpoch: expectedEpoch, accumulator: &fingerprintAccumulator,
                parsedFingerprint: parsedFingerprintAccumulator.fingerprint,
                statusChangeTime: openedStatusChangeTime, descriptor: handle.fileDescriptor,
                fingerprintBytesRead: &result.fingerprintBytesRead)
        }
        sourceReader.cacheFingerprintState(
            checkpointKey: checkpointKey,
            checkpoint: session.checkpoint,
            observedSize: session.checkpoint.observedSize,
            modificationTimeNanoseconds: session.checkpoint.modificationTimeNanoseconds,
            fileDescriptor: handle.fileDescriptor,
            accumulator: fingerprintAccumulator
        )
        result.hasMore = stoppedForBudget || sourceGrewWhileReading
        result.committedThroughEnd = hasFinalSize && Int64(finalStat.st_size) == readOffset
            && readOffset == openedSize && session.checkpoint.committedOffset == readOffset
    }

    private func commitSourceBatch(_ session: inout SourceImportSession, previous: SourceCheckpoint,
                                   expectedEpoch: Int64, accumulator: inout SourceFingerprintAccumulator,
                                   parsedFingerprint: String, statusChangeTime: Int64, descriptor: Int32,
                                   fingerprintBytesRead: inout Int64) async throws {
        try sourceReader.updateCheckpointFingerprint(&session.checkpoint, accumulator: &accumulator,
            expectedFingerprint: parsedFingerprint, expectedStatusChangeTime: statusChangeTime,
            fileDescriptor: descriptor, bytesRead: &fingerprintBytesRead)
        let committed = try await database.commit(events: session.pendingEvents, checkpoint: session.checkpoint,
            normalizationState: session.normalizationState, expectedEpoch: expectedEpoch,
            expectedNormalizationState: session.checkpoint.sessionID == nil ? nil : session.persistedNormalizationState,
            mergesMessageUsage: provider == .claude, excludedEventKeys: session.excludedEventKeys,
            partialEvidence: session.pendingEvidence)
        if !session.pendingEvents.isEmpty || !session.excludedEventKeys.isEmpty || !session.pendingEvidence.isEmpty
            || analyticsMetadataChanged(session.checkpoint, from: previous) {
            analyticsRevision &+= 1
        }
        if let committed {
            session.persistedNormalizationState = committed
            if session.normalizationState.cumulativeHighWaterMark != nil {
                session.normalizationState = committed
            }
        }
        session.pendingEvidence.removeAll(keepingCapacity: true)
        session.pendingEvents.removeAll(keepingCapacity: true)
        session.excludedEventKeys.removeAll(keepingCapacity: true)
    }

    private func analyticsMetadataChanged(_ current: SourceCheckpoint, from previous: SourceCheckpoint) -> Bool {
        current.sessionID != previous.sessionID || current.model != previous.model
            || current.projectPath != previous.projectPath || current.projectName != previous.projectName
            || current.parentSessionID != previous.parentSessionID
            || current.sessionStartedAt != previous.sessionStartedAt
            || current.imageAttachmentCount != previous.imageAttachmentCount
            || current.inheritsHistory != previous.inheritsHistory
    }

    private func sourceFingerprintKey() async throws -> Data {
        if let sourceFingerprintKeyData { return sourceFingerprintKeyData }
        let key = await database.sourceFingerprintKey()
        sourceFingerprintKeyData = key
        return key
    }

    private func projectProjection(_ workingDirectory: String?) async throws -> (id: String, name: String)? {
        UsageStorageIdentity.project(workingDirectory, keyData: try await sourceFingerprintKey())
    }

#if DEBUG
    func projectProjectionForTesting(_ workingDirectory: String) async throws -> (id: String, name: String)? {
        try await projectProjection(workingDirectory)
    }
#endif
}
