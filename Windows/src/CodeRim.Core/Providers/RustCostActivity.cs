#if CODERIM_RUST_ACCOUNTING
using CodeRim.Core.Domain;
using static CodeRim.Core.Services.RustCostActivityTotals;

namespace CodeRim.Core.Providers;

internal static class RustCostActivity
{
    internal static Totals Summarize(IReadOnlyList<ProviderCostEntry> entries)
    {
        var totals = new Totals();
        Span<Row> batch = stackalloc Row[BatchSize];
        for (int offset = 0; offset < entries.Count; offset += BatchSize)
        {
            int count = Math.Min(entries.Count - offset, BatchSize);
            for (int i = 0; i < count; i++)
            {
                var entry = entries[offset + i];
                batch[i] = new(entry.Cost ?? double.NaN, entry.EstimatedCost ?? double.NaN,
                    entry.InputTokens ?? -1, entry.OutputTokens ?? -1, entry.ReasoningTokens ?? -1, entry.Requests ?? -1);
            }
            Add(ref totals, batch[..count]);
        }

        return totals;
    }
}
#endif
