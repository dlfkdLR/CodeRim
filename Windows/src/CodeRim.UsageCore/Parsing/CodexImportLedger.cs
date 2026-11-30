using System.Runtime.InteropServices;
using CodeRim.Core.Domain;
#if CODERIM_RUST_ACCOUNTING
using static CodeRim.Core.Domain.RustAccountingLibrary;
#endif

namespace CodeRim.Core.Parsing;

internal readonly record struct CodexTokenEffect(TokenUsage? Delta, PricingContext? Pricing,
    bool Enrich, bool Partial, bool Uncounted, bool Repaired);

internal struct CodexImportLedger
{
#if CODERIM_RUST_ACCOUNTING
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Watermark(RawUsage High, long Ticks, long HasHigh, long HasTicks, long Quality);
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Ledger(Watermark Counters, long Boundary, long Started, uint Flags);
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Sample(RawUsage Cumulative, RawUsage Last, long At, long HasCumulative, long HasLast);
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct TokenRow(Sample Sample, RawUsage PriorEvent, long Ordinal, long Threshold, int HasOrdinal, int CanEnrich);
    [Flags]
    private enum Decision : uint { Append = 1, Enrich = 2, Partial = 4, Uncounted = 8, Repaired = 16, Standard = 32, High = 64 }
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Effect(RawUsage Delta, Decision Flags);

    private Ledger state;
    static CodexImportLedger() => RustAccountingLibrary.EnsureResolverInstalled();
    internal readonly bool SawMetadata => (state.Flags & 1) != 0;

    // Both calls do bounded, allocation-free integer work. Neither enters managed code.
    [SuppressGCTransition, DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_windows_ledger_boundary", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern int Boundary(ref Ledger state, uint kind, long ordinal, long ticks, int hasOrdinal, int inherits);
    [SuppressGCTransition, DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_windows_ledger_token", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern Effect Consume(ref Ledger state, in TokenRow row);

    internal bool Metadata(SessionMetadata data) => Boundary(ref state, 0, data.SubagentHistoryStartOrdinal.GetValueOrDefault(),
        data.OccurredAt?.UtcTicks ?? -1, data.SubagentHistoryStartOrdinal.HasValue ? 1 : 0, data.InheritsHistory ? 1 : 0) != 0;
    internal void Task(TaskStartedMetadata data) => _ = Boundary(ref state, 1, data.Ordinal.GetValueOrDefault(),
        data.StartedAt?.UtcTicks ?? -1, data.Ordinal.HasValue ? 1 : 0, 0);
    internal bool Attachment(long? ordinal, DateTimeOffset at) => Boundary(ref state, 2, ordinal.GetValueOrDefault(),
        at.UtcTicks, ordinal.HasValue ? 1 : 0, 0) != 0;

    internal CodexTokenEffect Token(TokenObservation row, UsageEvent? last, string sessionID)
    {
        bool canEnrich = row.LastUsage?.CacheWriteInputTokens is not null && last is not null
            && last.Usage.CacheWriteInputTokens is null && last.SessionId == sessionID;
        var sample = new Sample(RawUsage.From(row.CumulativeUsage), RawUsage.From(row.LastUsage), row.OccurredAt.UtcTicks,
            row.CumulativeUsage.HasValue ? 1 : 0, row.LastUsage.HasValue ? 1 : 0);
        var effect = Consume(ref state, new TokenRow(sample, canEnrich ? RawUsage.From(last!.Usage) : default,
            row.Ordinal.GetValueOrDefault(), TokenUsage.HighContextInputThreshold, row.Ordinal.HasValue ? 1 : 0, canEnrich ? 1 : 0));
        var flags = effect.Flags;
        return new((flags & Decision.Append) != 0 ? effect.Delta.ToUsage() : null,
            (flags & Decision.Standard) != 0 ? PricingContext.Standard : (flags & Decision.High) != 0 ? PricingContext.HighContext : null,
            (flags & Decision.Enrich) != 0, (flags & Decision.Partial) != 0, (flags & Decision.Uncounted) != 0,
            (flags & Decision.Repaired) != 0);
    }
#else
    private UsageNormalizationState state;
    private long? boundary;
    private DateTimeOffset? started;
    private bool inherits, replay;
    internal bool SawMetadata { get; private set; }
    internal bool Metadata(SessionMetadata data)
    {
        if (SawMetadata) { replay = inherits; return false; }
        SawMetadata = true;
        boundary = data.SubagentHistoryStartOrdinal;
        started = data.OccurredAt;
        replay = inherits = data.InheritsHistory;
        return true;
    }

    internal void Task(TaskStartedMetadata data)
    {
        if (!replay) return;
        if (boundary.HasValue) replay = !(data.Ordinal > boundary);
        else if (started.HasValue && data.StartedAt.HasValue)
            replay = data.StartedAt.Value.ToUnixTimeSeconds() < started.Value.ToUnixTimeSeconds();
    }

    internal bool Attachment(long? ordinal, DateTimeOffset at)
    {
        if (replay && (boundary.HasValue ? ordinal > boundary : at >= started)) replay = false;
        return !replay;
    }

    internal CodexTokenEffect Token(TokenObservation row, UsageEvent? last, string sessionID)
    {
        if (replay && row.Ordinal > boundary) replay = false;
        var prior = state;
        var result = UsageNormalizer.Normalize(row, prior);
        state = result.State;
        bool enrich = !replay && result.Delta is null && (prior.LastObservedAt is null || row.OccurredAt >= prior.LastObservedAt)
            && row.CumulativeUsage is { } current && prior.CumulativeHighWaterMark is { } previous
            && SameCounts(current, previous) && row.LastUsage is { CacheWriteInputTokens: not null } enriched && enriched.IsValid
            && last is not null && last.SessionId == sessionID && last.Usage.CacheWriteInputTokens is null && SameCounts(last.Usage, enriched);
        var delta = !replay && result.Delta is { } value && (!value.IsZero || result.Repaired) ? result.Delta : null;
        bool partial = state.Quality == DataQuality.Partial;
        PricingContext? pricing = delta.HasValue && delta.Value.InputTokens <= TokenUsage.HighContextInputThreshold ? PricingContext.Standard
            : delta.HasValue && row.LastUsage == delta ? PricingContext.HighContext : null;
        return new(delta, pricing, enrich, partial, partial && !result.Repaired && result.Diagnostic is not null, result.Repaired);
    }

    private static bool SameCounts(TokenUsage a, TokenUsage b) => a.InputTokens == b.InputTokens
        && a.CachedInputTokens == b.CachedInputTokens && a.OutputTokens == b.OutputTokens;
#endif
}
