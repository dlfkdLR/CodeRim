#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import Foundation

enum RustCodexTokenParser {
    /// Unrecognized input delegates the entire line to the shipping parser.
    static func parse(_ line: Data, parseTimestamp: (String) -> Date?) -> CodexParsedLine? {
        line.withUnsafeBytes { buffer in
            let bytes = buffer.bindMemory(to: UInt8.self)
            let event = cr_parse_codex_event(bytes.baseAddress, bytes.count)
            return decode(event, bytes: bytes, parseTimestamp: parseTimestamp)
        }
    }

    // Common token rows are reduced in the Rust parser. A fallback token, metadata
    // or unusual JSON continues from the same parsed event or Foundation reader.
    static func parseForLedger(_ line: Data, state: inout cr_codex_ledger,
                               parseTimestamp: (String) -> Date?) -> (CodexParsedLine?, cr_codex_ledger_effect?, Double) {
        line.withUnsafeBytes { buffer in
            let bytes = buffer.bindMemory(to: UInt8.self)
            let result = cr_parse_codex_ledger_event(&state, bytes.baseAddress, bytes.count, PricingContext.highContextInputThreshold)
            if result.reduced != 0 {
                let parsed: CodexParsedLine = result.effect.action == CR_LEDGER_APPEND_EVENT
                    ? observation(result.event.token, at: Date(timeIntervalSinceReferenceDate: result.at)) : .ignored
                return (parsed, result.effect, result.at)
            }
            return (decode(result.event, bytes: bytes, parseTimestamp: parseTimestamp), nil, 0)
        }
    }

    private static func decode(_ event: cr_codex_event, bytes: UnsafeBufferPointer<UInt8>,
                               parseTimestamp: (String) -> Date?) -> CodexParsedLine? {
        func string(_ span: cr_json_span) -> String? {
            guard span.offset >= 0, span.length > 0, span.offset <= bytes.count,
                  span.length <= bytes.count - span.offset else { return nil }
            return String(decoding: bytes[span.offset..<(span.offset + span.length)], as: UTF8.self)
        }
        let metadata = event.metadata
        switch Int(event.kind) {
        case CR_EVENT_TOKEN:
            let token = event.token
            guard token.timestamp_length > 0, token.timestamp_length <= 64,
                  let timestamp = string(cr_json_span(offset: token.timestamp_offset, length: token.timestamp_length))
            else { return nil }
            guard let date = parseTimestamp(timestamp) else {
                return .malformed("token event is missing a valid timestamp")
            }
            return observation(token, at: date)
        case CR_EVENT_SESSION:
            return .sessionMetadata(SessionMetadata(
                id: string(metadata.id), model: string(metadata.model), workingDirectory: string(metadata.cwd),
                forkedFromID: string(metadata.fork_id), parentThreadID: string(metadata.parent),
                subagentHistoryStartOrdinal: metadata.has_ordinal == 0 ? nil : metadata.ordinal,
                occurredAt: string(metadata.timestamp).flatMap(parseTimestamp)
            ))
        case CR_EVENT_CONTEXT:
            return .turnContext(TurnContextMetadata(model: string(metadata.model), workingDirectory: string(metadata.cwd)))
        case CR_EVENT_TASK:
            guard let date = string(metadata.timestamp).flatMap(parseTimestamp) else {
                return .malformed("task start is missing a valid timestamp")
            }
            return .taskStarted(TaskStartedMetadata(
                occurredAt: date,
                startedAt: metadata.has_started_at == 0 ? nil : Date(timeIntervalSince1970: Double(metadata.started_at)),
                ordinal: metadata.has_ordinal == 0 ? nil : metadata.ordinal
            ))
        case CR_EVENT_IGNORED:
            return .ignored
        default:
            return nil
        }
    }

    private static func observation(_ token: cr_token_json, at date: Date) -> CodexParsedLine {
        .token(CodexTokenObservation(occurredAt: date, ordinal: token.has_ordinal == 0 ? nil : token.ordinal,
            lastUsage: token.has_last == 0 ? nil : RustUsageNormalizer.unpack(token.last),
            cumulativeUsage: token.has_cumulative == 0 ? nil : RustUsageNormalizer.unpack(token.cumulative)))
    }
}
#endif
