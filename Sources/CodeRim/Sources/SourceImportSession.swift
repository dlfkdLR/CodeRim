import CodeRimUsageCore
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// One source's import state. Persistence is supplied only as a counter-state reader.
struct SourceImportSession: Sendable {
    var checkpoint: SourceCheckpoint
    var metadata: SessionMetadata
    #if CODERIM_RUST_ACCOUNTING
    // Commit and restore through the normal Swift checkpoint model. Keep the
    // numeric watermark in its ABI representation between records in a batch.
    private var rustCounters: cr_state
    var normalizationState: UsageNormalizationState {
        get { RustUsageNormalizer.unpack(rustCounters) ?? .init(cumulativeHighWaterMark: nil, quality: .error) }
        set { rustCounters = RustUsageNormalizer.pack(newValue) }
    }
    #else
    var normalizationState: UsageNormalizationState
    #endif
    var persistedNormalizationState: UsageNormalizationState
    var loadedStateSessionID: String?
    var pendingEvents: [UsageEvent] = []
    var pendingEvidence: [PartialEvidence] = []
    var excludedEventKeys: Set<String> = []
    private let provider: UsageProvider
    private let sourceURL: URL
    private lazy var storedSourcePath = UsageStorageIdentity.digest(sourceURL.standardizedFileURL.path)
    private let importCutoff: Date?
    private let projectKey: Data
    private let loadState: @Sendable (String) async throws -> UsageNormalizationState
    private let parser = CodexJSONLParser()
    #if !CODERIM_RUST_ACCOUNTING
    private let normalizer = UsageNormalizer()
    #endif

    private var previousClaudeSession: (rawID: String, rawAgent: String?, session: String, parent: String?)?
    private lazy var claudeFileAgent: String? = {
        let name = sourceURL.deletingPathExtension().lastPathComponent
        return name.hasPrefix("agent-") ? name : nil
    }()

    init(checkpoint: SourceCheckpoint, state: UsageNormalizationState, provider: UsageProvider,
         sourceURL: URL, importCutoff: Date?, projectKey: Data,
         loadState: @escaping @Sendable (String) async throws -> UsageNormalizationState) {
        self.checkpoint = checkpoint
        metadata = SessionMetadata(id: checkpoint.sessionID, model: checkpoint.model, workingDirectory: nil,
            forkedFromID: checkpoint.inheritsHistory ? "inherited" : nil, parentThreadID: checkpoint.parentSessionID,
            subagentHistoryStartOrdinal: checkpoint.inheritedHistoryEndOrdinal, occurredAt: checkpoint.sessionStartedAt)
        #if CODERIM_RUST_ACCOUNTING
        rustCounters = RustUsageNormalizer.pack(state)
        #else
        normalizationState = state
        #endif
        persistedNormalizationState = state; loadedStateSessionID = checkpoint.sessionID
        self.provider = provider; self.sourceURL = sourceURL; self.importCutoff = importCutoff
        self.projectKey = projectKey; self.loadState = loadState
        pendingEvents.reserveCapacity(256)
    }

    mutating func consume(_ line: Data, position: Int64, preselected: Bool = false,
                          isolation: isolated (any Actor)? = #isolation) async throws {
        if provider == .claude {
            processClaudeLine(line, position: position)
            return
        }
        guard preselected || line.isCodexImportCandidate else { return }

        #if CODERIM_RUST_ACCOUNTING
        var ledger = cr_codex_ledger(counters: rustCounters,
            boundary: checkpoint.inheritedHistoryEndOrdinal ?? 0, images: checkpoint.imageAttachmentCount,
            started: checkpoint.sessionStartedAt?.timeIntervalSince1970 ?? 0, cutoff: importCutoff?.timeIntervalSinceReferenceDate ?? 0,
            has_boundary: checkpoint.inheritedHistoryEndOrdinal == nil ? 0 : 1, has_started: checkpoint.sessionStartedAt == nil ? 0 : 1,
            has_cutoff: importCutoff == nil ? 0 : 1, inherits: checkpoint.inheritsHistory ? 1 : 0,
            replay_complete: checkpoint.historyReplayComplete ? 1 : 0)
        let parsed = parser.parseForLedger(line, state: &ledger)
        var resolvedID: String?
        let effect: cr_codex_ledger_effect
        let observedAt: Double
        if let reduced = parsed.effect {
            effect = reduced
            observedAt = parsed.at
        } else {
            guard let row = ledgerRecord(parsed.line, raw: line, resolvedID: &resolvedID) else { return }
            effect = cr_codex_ledger_consume(&ledger, row)
            observedAt = row.sample.at
        }
        checkpoint.inheritsHistory = ledger.inherits != 0
        checkpoint.historyReplayComplete = ledger.replay_complete != 0
        checkpoint.imageAttachmentCount = ledger.images
        rustCounters = ledger.counters

        switch (Int(effect.action), parsed.line) {
        case (CR_LEDGER_REPLACE_METADATA, .sessionMetadata(let metadata)):
            try await applyMetadata(metadata, resolvedID: resolvedID, reload: effect.reload_counters != 0)
        case (CR_LEDGER_MERGE_CONTEXT, .turnContext(let context)):
            applyContext(context)
        case (CR_LEDGER_APPEND_EVENT, .token(let observation)):
            appendEvent(observation, delta: RustUsageNormalizer.unpack(effect.delta),
                        pricing: PricingContext(rawValue: Int(effect.pricing)), position: position)
        case (CR_LEDGER_APPEND_EVIDENCE, _):
            appendEvidence(position: position, observedAt: Date(timeIntervalSinceReferenceDate: observedAt))
        default: break
        }
        #else
        switch parser.parse(line) {
        case let .sessionMetadata(parsed):
            guard checkpoint.committedOffset == 0 else {
                if checkpoint.inheritsHistory {
                    checkpoint.historyReplayComplete = false
                }
                return
            }
            checkpoint.inheritsHistory = parsed.inheritsHistory
            checkpoint.historyReplayComplete = !parsed.inheritsHistory
            let resolvedID = parsed.id.map(UsageStorageIdentity.digest) ?? checkpoint.sessionID
            try await applyMetadata(parsed, resolvedID: resolvedID, reload: resolvedID != nil && resolvedID != loadedStateSessionID)

        case let .taskStarted(task):
            guard checkpoint.inheritsHistory, !checkpoint.historyReplayComplete else { return }
            if let inheritedHistoryEndOrdinal = checkpoint.inheritedHistoryEndOrdinal,
               let ordinal = task.ordinal,
               ordinal > inheritedHistoryEndOrdinal {
                checkpoint.historyReplayComplete = true
                return
            }
            if checkpoint.inheritedHistoryEndOrdinal == nil,
               let sessionStartedAt = checkpoint.sessionStartedAt,
               let taskStartedAt = task.startedAt,
               taskStartedAt.timeIntervalSince1970.rounded(.down)
                   >= sessionStartedAt.timeIntervalSince1970.rounded(.down) {
                checkpoint.historyReplayComplete = true
            }

        case let .turnContext(context):
            applyContext(context)

        case let .imageAttachments(attachment):
            if checkpoint.inheritsHistory, !checkpoint.historyReplayComplete,
               let boundary = checkpoint.inheritedHistoryEndOrdinal,
               let ordinal = attachment.ordinal, ordinal > boundary {
                checkpoint.historyReplayComplete = true
            }
            guard !checkpoint.inheritsHistory || checkpoint.historyReplayComplete else { return }
            if let importCutoff, attachment.occurredAt <= importCutoff { return }
            let result = checkpoint.imageAttachmentCount.addingReportingOverflow(Int64(attachment.count))
            checkpoint.imageAttachmentCount = result.overflow ? Int64.max : result.partialValue

        case let .token(observation):
            let isInheritedReplay: Bool
            if checkpoint.inheritsHistory, !checkpoint.historyReplayComplete {
                if let inheritedHistoryEndOrdinal = checkpoint.inheritedHistoryEndOrdinal,
                   let ordinal = observation.ordinal,
                   ordinal > inheritedHistoryEndOrdinal {
                    checkpoint.historyReplayComplete = true
                    isInheritedReplay = false
                } else {
                    isInheritedReplay = true
                }
            } else {
                isInheritedReplay = false
            }
            if normalizationState.hasNegativeCounter {
                // Preserve the raw checkpoint across retries until a new local observation
                // supplies a trustworthy baseline. Never charge the missing interval.
                guard !isInheritedReplay, let cumulative = observation.cumulativeUsage,
                      normalizationState.lastObservedAt.map({ observation.occurredAt > $0 }) ?? true
                else { return }
                normalizationState = UsageNormalizationState(cumulativeHighWaterMark: cumulative,
                    lastObservedAt: observation.occurredAt, quality: .partial)
                recordEvidence(position: position, occurredAt: observation.occurredAt)
                return
            }
            let result = normalizer.normalize(observation, state: normalizationState)
            normalizationState = result.state
            guard !isInheritedReplay else { return }
            guard let delta = result.delta, !delta.isZero else { return }
            if let importCutoff, observation.occurredAt <= importCutoff { return }
            appendEvent(observation, delta: delta, pricing: pricingContext(observation: observation, delta: delta), position: position)

        case .malformed:
            normalizationState.quality = .partial
            // The session's quality alone dates the gap at its last valid row, which a recent period does not
            // reach; the row's own time (or when it was read) does.
            recordEvidence(position: position, occurredAt: ClaudeJSONLParser.timestamp(of: line))

        case .ignored:
            break
        }
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private func ledgerRecord(_ parsedLine: CodexParsedLine, raw line: Data, resolvedID: inout String?) -> cr_codex_ledger_record? {
        var row = cr_codex_ledger_record()
        switch parsedLine {
        case let .sessionMetadata(metadata):
            row.kind = UInt8(CR_LEDGER_METADATA)
            row.at_source_start = checkpoint.committedOffset == 0 ? 1 : 0
            if row.at_source_start != 0 {
                resolvedID = metadata.id.map(UsageStorageIdentity.digest) ?? checkpoint.sessionID
                row.has_session = resolvedID == nil ? 0 : 1
                row.loaded_session_matches = resolvedID == loadedStateSessionID ? 1 : 0
            }
            row.inherits = metadata.inheritsHistory ? 1 : 0
            row.has_ordinal = metadata.subagentHistoryStartOrdinal == nil ? 0 : 1
            row.ordinal = metadata.subagentHistoryStartOrdinal ?? 0
            row.has_started = metadata.occurredAt == nil ? 0 : 1
            row.started = metadata.occurredAt?.timeIntervalSince1970 ?? 0
        case let .taskStarted(task):
            row.kind = UInt8(CR_LEDGER_TASK)
            row.has_ordinal = task.ordinal == nil ? 0 : 1
            row.ordinal = task.ordinal ?? 0
            row.has_started = task.startedAt == nil ? 0 : 1
            row.started = task.startedAt?.timeIntervalSince1970 ?? 0
        case .turnContext:
            row.kind = UInt8(CR_LEDGER_CONTEXT)
        case let .imageAttachments(attachment):
            row.kind = UInt8(CR_LEDGER_IMAGES)
            row.has_ordinal = attachment.ordinal == nil ? 0 : 1
            row.ordinal = attachment.ordinal ?? 0
            row.images = Int64(attachment.count)
            row.sample.at = attachment.occurredAt.timeIntervalSinceReferenceDate
        case let .token(observation):
            row.kind = UInt8(CR_LEDGER_TOKEN)
            row.has_ordinal = observation.ordinal == nil ? 0 : 1
            row.ordinal = observation.ordinal ?? 0
            row.sample = RustUsageNormalizer.pack(observation)
            row.high_context_threshold = PricingContext.highContextInputThreshold
        case .malformed:
            row.kind = UInt8(CR_LEDGER_MALFORMED)
            row.sample.at = (ClaudeJSONLParser.timestamp(of: line) ?? Date()).timeIntervalSinceReferenceDate
        case .ignored:
            return nil
        }
        return row
    }
    #endif

    private mutating func applyMetadata(_ parsed: SessionMetadata, resolvedID: String?, reload: Bool,
                                        isolation: isolated (any Actor)? = #isolation) async throws {
        let resolvedModel = canonicalModelID(parsed.model)
        let project = UsageStorageIdentity.project(parsed.workingDirectory, keyData: projectKey)
        let parentSessionID = parsed.parentThreadID.map(UsageStorageIdentity.digest)
        metadata = SessionMetadata(
            id: resolvedID,
            model: resolvedModel,
            workingDirectory: nil,
            forkedFromID: parsed.forkedFromID,
            parentThreadID: parentSessionID,
            subagentHistoryStartOrdinal: parsed.subagentHistoryStartOrdinal,
            occurredAt: parsed.occurredAt
        )
        checkpoint.sessionID = resolvedID
        checkpoint.sessionStartedAt = parsed.occurredAt
        checkpoint.inheritedHistoryEndOrdinal = parsed.subagentHistoryStartOrdinal
        checkpoint.model = resolvedModel
        checkpoint.projectPath = project?.id
        checkpoint.projectName = project?.name
        checkpoint.parentSessionID = parentSessionID
        if reload, let resolvedID {
            normalizationState = try await loadState(resolvedID)
            persistedNormalizationState = normalizationState
            loadedStateSessionID = resolvedID
        }
    }

    private mutating func applyContext(_ context: TurnContextMetadata) {
        if let model = canonicalModelID(context.model) {
            checkpoint.model = model
            metadata = SessionMetadata(
                id: metadata.id,
                model: model,
                workingDirectory: nil,
                forkedFromID: metadata.forkedFromID,
                parentThreadID: metadata.parentThreadID,
                subagentHistoryStartOrdinal: metadata.subagentHistoryStartOrdinal,
                occurredAt: metadata.occurredAt
            )
        }
        if let project = UsageStorageIdentity.project(context.workingDirectory, keyData: projectKey) {
            checkpoint.projectPath = project.id
            checkpoint.projectName = project.name
        }
    }

    private mutating func appendEvent(_ observation: CodexTokenObservation, delta: TokenUsage,
                                      pricing: PricingContext?, position: Int64) {
        let sessionID = checkpoint.sessionID
        pendingEvents.append(
            UsageEvent(
                eventKey: eventKey(
                    sessionID: sessionID,
                    observation: observation
                ),
                occurredAt: observation.occurredAt,
                sessionID: sessionID,
                model: checkpoint.model,
                projectPath: checkpoint.projectPath,
                usage: delta,
                sourcePath: storedSourcePath,
                sourcePosition: position,
                pricingContext: pricing
            )
        )
    }

    mutating func recordEvidence(position: Int64, occurredAt: Date?) {
        let observedAt = occurredAt ?? Date()
        if let importCutoff, observedAt <= importCutoff { return }
        appendEvidence(position: position, observedAt: observedAt)
    }

    private mutating func appendEvidence(position: Int64, observedAt: Date) {
        let generation = "\(checkpoint.sourcePath)|\(checkpoint.fileIdentity)|\(checkpoint.generation)"
        pendingEvidence.append(PartialEvidence(source: UsageStorageIdentity.digest(generation), position: position, observedAt: observedAt))
    }

    private func eventKey(
        sessionID: String?,
        observation: CodexTokenObservation
    ) -> String {
        #if CODERIM_RUST_ACCOUNTING
        func usage(_ value: TokenUsage?) -> cr_identity_usage {
            cr_identity_usage(input: value?.inputTokens ?? 0, cached: value?.cachedInputTokens ?? 0,
                              output: value?.outputTokens ?? 0)
        }
        var id = sessionID ?? "unknown"
        let fields = cr_event_identity(timestamp_bits: observation.occurredAt.timeIntervalSinceReferenceDate.bitPattern,
            ordinal: observation.ordinal ?? 0, last: usage(observation.lastUsage), cumulative: usage(observation.cumulativeUsage),
            has_ordinal: observation.ordinal == nil ? 0 : 1, has_last: observation.lastUsage == nil ? 0 : 1,
            has_cumulative: observation.cumulativeUsage == nil ? 0 : 1)
        let encoded = id.withUTF8 { bytes in
            UsageStorageIdentity.string(cr_codex_event_identity(bytes.baseAddress, bytes.count, fields))
        }
        if let encoded { return encoded }
        #endif
        let material = [
            "event-v2",
            "session:\(sessionID ?? "unknown")",
            "time:\(observation.occurredAt.timeIntervalSinceReferenceDate.bitPattern)",
            "ordinal:\(observation.ordinal.map(String.init) ?? "none")",
            "last:\(usageIdentity(observation.lastUsage))",
            "cumulative:\(usageIdentity(observation.cumulativeUsage))"
        ].joined(separator: "|")
        return UsageStorageIdentity.digest(Data(material.utf8))
    }

    private mutating func processClaudeLine(_ line: Data, position: Int64) {
        guard let observation = ClaudeJSONLParser().parse(line) else {
            // Most lines are not accounting rows. One that is but failed validation leaves tokens uncounted.
            let rejected = ClaudeJSONLParser.rejectedAccounting(line)
            if rejected.isAccounting {
                recordEvidence(position: position, occurredAt: rejected.occurredAt)
            }
            return
        }
        let eventKey = UsageStorageIdentity.claudeMessage(observation.messageID)
        if let importCutoff, observation.occurredAt <= importCutoff {
            excludedEventKeys.insert(eventKey)
            return
        }
        let lineage = claudeLineage(sessionID: observation.sessionID, agentID: observation.agentID)
        let project = UsageStorageIdentity.project(observation.workingDirectory, keyData: projectKey)
        checkpoint.sessionID = lineage.session
        checkpoint.parentSessionID = lineage.parent
        checkpoint.sessionStartedAt = min(checkpoint.sessionStartedAt ?? observation.occurredAt,
                                          observation.occurredAt)
        checkpoint.model = observation.model
        checkpoint.projectPath = project?.id ?? checkpoint.projectPath
        checkpoint.projectName = project?.name ?? checkpoint.projectName
        pendingEvents.append(UsageEvent(
            // A response may be repeated for text/tool blocks and in copied history.
            // Its message ID, not a line UUID, file path or timestamp, is the identity.
            eventKey: eventKey,
            occurredAt: observation.occurredAt,
            sessionID: lineage.session,
            model: observation.model,
            projectPath: checkpoint.projectPath,
            usage: observation.usage,
            sourcePath: storedSourcePath,
            sourcePosition: position,
            importParentSessionID: lineage.parent
        ))
    }

    private mutating func claudeLineage(sessionID: String, agentID: String?) -> (session: String, parent: String?) {
        // The decoder validates both raw IDs as ASCII. A nil agent always uses this source's fixed filename.
        if let cached = previousClaudeSession, cached.rawID == sessionID, cached.rawAgent == agentID {
            return (cached.session, cached.parent)
        }
        let agent = agentID.map { $0.hasPrefix("agent-") ? $0 : "agent-\($0)" } ?? claudeFileAgent
        let result = UsageStorageIdentity.claudeLineage(sessionID, agentID: agent)
        previousClaudeSession = (sessionID, agentID, result.session, result.parent)
        return result
    }

    private func usageIdentity(_ usage: TokenUsage?) -> String {
        guard let usage else { return "none" }
        // Keep the v2 identity compatible with Phase 1 databases. Cache-write
        // tokens are enrichment metadata for the same source observation, not a
        // reason to create a second accounting event during the v15 backfill.
        return "\(usage.inputTokens),\(usage.cachedInputTokens),\(usage.outputTokens)"
    }

    #if !CODERIM_RUST_ACCOUNTING
    private func pricingContext(
        observation: CodexTokenObservation,
        delta: TokenUsage
    ) -> PricingContext? {
        guard delta.inputTokens > PricingContext.highContextInputThreshold else { return .standard }
        guard observation.lastUsage == delta else { return nil }
        return .highContext
    }
    #endif

    private func canonicalModelID(_ value: String?) -> String? {
        guard let value else { return nil }
        let normalized = value.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !normalized.isEmpty,
              normalized.utf8.count <= 128,
              normalized.unicodeScalars.allSatisfy({
                  CharacterSet.alphanumerics.contains($0) || ".-_".unicodeScalars.contains($0)
              })
        else { return nil }
        return normalized
    }

}

private extension Data {
    var isCodexImportCandidate: Bool {
        #if CODERIM_RUST_ACCOUNTING
        withUnsafeBytes { cr_codex_import_candidate($0.bindMemory(to: UInt8.self).baseAddress, $0.count) }
        #else
        func containsASCII(_ string: String) -> Bool { range(of: Data(string.utf8)) != nil }
        return containsASCII("\"token_count\"") || containsASCII("\"session_meta\"")
            || containsASCII("\"task_started\"") || containsASCII("\"turn_context\"")
            || (containsASCII("\"response_item\"") && containsASCII("\"input_image\""))
        #endif
    }
}
