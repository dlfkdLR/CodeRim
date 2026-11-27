#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import Foundation

package enum RustUsageNormalizer {
    static func normalize(
        _ observation: CodexTokenObservation,
        state: UsageNormalizationState
    ) -> UsageNormalizationResult {
        if let previous = state.cumulativeHighWaterMark, let current = observation.cumulativeUsage,
           state.lastObservedAt.map({ !(observation.occurredAt < $0) }) ?? true {
            // Match the native rejection predicate exactly, including unordered Date values.
            let writesKnown = previous.cacheWriteInputTokens != nil && current.cacheWriteInputTokens != nil
            let increment = cr_try_token_increment(counters(previous), counters(current), writesKnown ? 1 : 0)
            if increment.input >= 0 {
                // A valid increment has no cached reads or writes when its input is zero.
                let delta = increment.input == 0 && increment.output == 0 ? nil : TokenUsage(
                    inputTokens: increment.input, cachedInputTokens: increment.cached,
                    cacheWriteInputTokens: writesKnown ? increment.written : nil, outputTokens: increment.output)
                return UsageNormalizationResult(delta: delta, state: UsageNormalizationState(
                    cumulativeHighWaterMark: current, lastObservedAt: observation.occurredAt, quality: state.quality),
                    diagnostic: nil)
            }
        }
        return normalizeFull(observation, state: state)
    }

    private static func counters(_ usage: TokenUsage) -> cr_increment_counts {
        cr_increment_counts(input: usage.inputTokens, cached: usage.cachedInputTokens, output: usage.outputTokens,
                            written: usage.cacheWriteInputTokens ?? 0)
    }

    private static func normalizeFull(_ observation: CodexTokenObservation,
                                      state: UsageNormalizationState) -> UsageNormalizationResult {
        let result = cr_normalize_apple(pack(state), pack(observation))
        guard let next = unpack(result.state), diagnostics.indices.contains(Int(result.diagnostic)) else {
            var failed = state
            failed.quality = .error
            return UsageNormalizationResult(delta: nil, state: failed,
                                            diagnostic: "unknown accounting result")
        }
        return UsageNormalizationResult(
            delta: result.has_delta == 0 ? nil : unpack(result.delta),
            state: next,
            diagnostic: diagnostics[Int(result.diagnostic)]
        )
    }

    package static func pack(_ state: UsageNormalizationState) -> cr_state {
        let highWater = pack(state.cumulativeHighWaterMark)
        return cr_state(high_water: highWater.raw, at: state.lastObservedAt?.timeIntervalSinceReferenceDate ?? 0,
                        has_high_water: highWater.present, has_at: state.lastObservedAt == nil ? 0 : 1,
                        quality: qualityCode(state.quality))
    }

    package static func pack(_ observation: CodexTokenObservation) -> cr_observation {
        let cumulative = pack(observation.cumulativeUsage)
        let last = pack(observation.lastUsage)
        return cr_observation(cumulative: cumulative.raw, last: last.raw,
                              at: observation.occurredAt.timeIntervalSinceReferenceDate,
                              has_cumulative: cumulative.present, has_last: last.present)
    }

    package static func unpack(_ state: cr_state) -> UsageNormalizationState? {
        guard let quality = decodeQuality(state.quality) else { return nil }
        return UsageNormalizationState(cumulativeHighWaterMark: state.has_high_water == 0 ? nil : unpack(state.high_water),
                                       lastObservedAt: state.has_at == 0 ? nil : Date(timeIntervalSinceReferenceDate: state.at),
                                       quality: quality)
    }

    private static func pack(_ usage: TokenUsage?) -> (raw: cr_usage, present: Int64) {
        guard let usage else { return (cr_usage(), 0) }
        var raw = cr_usage(input: usage.inputTokens, cached: usage.cachedInputTokens,
                           output: usage.outputTokens, written: 0, has_written: 0)
        if let written = usage.cacheWriteInputTokens {
            raw.written = written
            raw.has_written = 1
        }
        return (raw, 1)
    }

    package static func unpack(_ usage: cr_usage) -> TokenUsage {
        TokenUsage(inputTokens: usage.input, cachedInputTokens: usage.cached,
                   cacheWriteInputTokens: usage.has_written == 0 ? nil : usage.written,
                   outputTokens: usage.output)
    }

    private static func qualityCode(_ quality: DataQuality) -> Int64 {
        switch quality {
        case .exact: 0
        case .partial: 1
        case .stale: 2
        case .unavailable: 3
        case .error: 4
        }
    }

    private static func decodeQuality(_ value: Int64) -> DataQuality? {
        switch value {
        case 0: .exact
        case 1: .partial
        case 2: .stale
        case 3: .unavailable
        case 4: .error
        default: nil
        }
    }

    private static let diagnostics: [String?] = [
        nil,
        "out-of-order token snapshot ignored",
        "missing cumulative token usage",
        "initial cumulative baseline is unresolved",
        "cumulative counter restarted",
        "cumulative token usage decreased or interleaved",
        "inconsistent token delta clamped",
        "inconsistent token usage clamped",
        "cumulative token difference overflowed; baseline reset",
    ]
}
#endif
