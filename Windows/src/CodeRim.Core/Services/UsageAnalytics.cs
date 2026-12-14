using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

public sealed record CostSummary(decimal? Amount, long ExcludedTokens, IReadOnlyList<string> ExcludedModels)
{
    public bool IsPartial => ExcludedModels.Count > 0;
    public string Label => IsPartial ? "Estimated API cost subtotal" : "Estimated API cost";
}
public sealed record ModelPrice(string Model, decimal InputUSDPerMillionTokens, decimal CachedInputUSDPerMillionTokens,
    decimal OutputUSDPerMillionTokens, decimal? CacheWriteInputMultiplier, decimal? HighContextInputMultiplier, decimal? HighContextOutputMultiplier);
public sealed record AnalyticsRow(string Name, long Tokens, decimal? Cost, bool Partial);
public interface IEntityUsageSummary : IDisposable
{
    TokenUsage Total { get; }
    CostSummary Estimate();
    IReadOnlyList<AnalyticsRow> ModelRows();
}
public static class UsageAnalytics
{
    public const long HighContextInputThreshold = TokenUsage.HighContextInputThreshold;
    public const string CatalogVersion = "2026-09-14";
    private static readonly Dictionary<string, ModelPrice> Prices = ProviderCatalog.ReadResource<ModelPrice[]>("pricing.json").ToDictionary(x => x.Model, StringComparer.Ordinal);
    public static CostSummary Estimate(IEnumerable<UsageEvent> events, IReadOnlySet<string>? excludingModels = null)
    {
        MissingCostExports missing = default;
        return Estimate(events, ref missing, excludingModels);
    }

    // Partial installations may support only some exports. Retry each missing
    // binding on the next request, without throwing again for every bucket.
    internal struct MissingCostExports
    {
#if CODERIM_RUST_ACCOUNTING
        internal bool Table;
        internal bool Timeline;
        internal bool Model;
#endif
    }

    internal static CostSummary Estimate(IEnumerable<UsageEvent> events, ref MissingCostExports missing,
        IReadOnlySet<string>? excludingModels = null)
    {
        // A derived List may reimplement IEnumerable and yield rows even with an empty backing list.
        if (events is UsageEvent[] { Length: 0 }
            || events is List<UsageEvent> { Count: 0 } list && list.GetType() == typeof(List<UsageEvent>))
            return new CostSummary(0m, 0, []);
#if CODERIM_RUST_ACCOUNTING
        // Small queries can reuse a loaded bridge. Building a table for one or two
        // events can cost more than grouping them locally.
        if (!missing.Table && events is UsageEvent[] { Length: >= 3 and <= 1_000_000 } rows
            && (rows.Length >= 512 || RustAccountingLoadState.IsLoaded))
        {
            using var table = RustModelCost.TrySummarizeModels(rows);
            if (table is not null) return PriceTable(table, excludingModels);
            missing.Table = true;
        }
#endif
        return EstimateGroups(events, excludingModels, ref missing);
    }

    private static CostSummary EstimateGroups(IEnumerable<UsageEvent> events, IReadOnlySet<string>? excludingModels,
        ref MissingCostExports missing)
    {
        decimal amount = 0;
        long excluded = 0;
        List<string>? models = null;
        var any = false;
        foreach (var group in events.GroupBy(item => item.Model, StringComparer.Ordinal))
        {
#if CODERIM_RUST_ACCOUNTING
            if (!missing.Model && group is ICollection<UsageEvent> { Count: >= 32 })
            {
                if (RustModelCost.TrySummarize(group) is { } summary)
                {
                    any |= AddPricedModel(group.Key, summary, excludingModels, ref models, ref amount, ref excluded);
                    continue;
                }
                missing.Model = true;
            }
#endif
            var usage = group.Aggregate(TokenUsage.Zero, (sum, item) => sum.Add(item.Usage));
            var valid = usage.IsValid && group.All(item => item.Usage.IsValid);
            if (valid && usage.IsZero) continue;
            // Unknown large-request context remains a gap; a known request uses
            // its own pricing tier. Coverage stays model-wide for the range.
            if (!valid || !CoveredPrice(group.Key, usage, excludingModels, out var price)
                || (price.HighContextInputMultiplier is not null && group.Any(item =>
                    item.PricingContext is not (null or PricingContext.Standard or PricingContext.HighContext)
                    || item.PricingContext is null && item.Usage.InputTokens > HighContextInputThreshold)))
            {
                Exclude(group.Key, usage, ref models, ref excluded);
                continue;
            }
            any = true;
            if (group is IList<UsageEvent> { Count: 1 } single)
            {
                amount += TierCost(usage, price, single[0].PricingContext == PricingContext.HighContext);
                continue;
            }
            foreach (var tier in group.GroupBy(item => item.PricingContext == PricingContext.HighContext))
            {
                var tierUsage = tier.Aggregate(TokenUsage.Zero, (sum, item) => sum.Add(item.Usage));
                amount += TierCost(tierUsage, price, tier.Key);
            }
        }
        return FinishEstimate(any, amount, excluded, models);
    }

    internal static CostSummary EstimateBucket(ReadOnlySpan<UsageEvent> rows, IReadOnlySet<string>? excluding,
        ref MissingCostExports missing, out TokenUsage usage)
    {
        if (rows.IsEmpty)
        {
            usage = TokenUsage.Zero;
            return new CostSummary(0m, 0, []);
        }
#if CODERIM_RUST_ACCOUNTING
        if (!missing.Timeline && RustAccountingLoadState.IsLoaded)
        {
            using var table = RustModelCost.TrySummarizeBucket(rows, out usage);
            if (table is not null) return PriceTable(table, excluding);
            missing.Timeline = true;
        }
#endif
        usage = TokenUsage.Zero;
        foreach (var row in rows) usage = usage.Add(row.Usage);
        return Estimate(rows.ToArray(), ref missing, excluding);
    }

#if CODERIM_RUST_ACCOUNTING
    private static CostSummary PriceTable(RustModelCost.ModelTable table, IReadOnlySet<string>? excluding)
    {
        decimal amount = 0;
        long excluded = 0;
        List<string>? models = null;
        var any = false;
        for (int i = 0; i < table.Names.Count; i++)
            any |= AddPricedModel(table.Names[i], table[i], excluding, ref models, ref amount, ref excluded);
        return FinishEstimate(any, amount, excluded, models);
    }

    private static bool AddPricedModel(string name, RustModelCost.Summary summary, IReadOnlySet<string>? excludingModels,
        ref List<string>? models, ref decimal amount, ref long excluded)
    {
        var total = summary.Total.ToUsage();
        var coverage = AddModelCharge(name, summary, total, excludingModels, ref amount);
        if (coverage == ModelCoverage.Excluded) Exclude(name, total, ref models, ref excluded);
        return coverage == ModelCoverage.Priced;
    }

    private enum ModelCoverage { Empty, Priced, Excluded }

    private static ModelCoverage AddModelCharge(string name, RustModelCost.Summary summary, TokenUsage total,
        IReadOnlySet<string>? excludingModels, ref decimal amount)
    {
        var validRows = !summary.Flags.HasFlag(RustModelCost.Status.InvalidUsage) && total.IsValid;
        if (validRows && total.IsZero) return ModelCoverage.Empty;
        if (!validRows || !CoveredPrice(name, total, excludingModels, out var price)
            || price.HighContextInputMultiplier is not null && summary.Flags.HasFlag(RustModelCost.Status.UnknownContext))
            return ModelCoverage.Excluded;
        bool firstHigh = summary.Flags.HasFlag(RustModelCost.Status.FirstHigh);
        if (firstHigh) amount += TierCost(summary.High.ToUsage(), price, true);
        if (summary.Flags.HasFlag(RustModelCost.Status.Standard)) amount += TierCost(summary.Standard.ToUsage(), price, false);
        if (!firstHigh && summary.Flags.HasFlag(RustModelCost.Status.High)) amount += TierCost(summary.High.ToUsage(), price, true);
        return ModelCoverage.Priced;
    }

    private static AnalyticsRow[] GroupModels(RustModelCost.ModelTable table)
    {
        var rows = new AnalyticsRow[table.Names.Count];
        for (int index = 0; index < rows.Length; index++)
        {
            var name = table.Names[index];
            var summary = table[index];
            var total = summary.Total.ToUsage();
            decimal amount = 0;
            var coverage = AddModelCharge(name, summary, total, null, ref amount);
            var partial = coverage == ModelCoverage.Excluded;
            rows[index] = new AnalyticsRow(name, total.TotalTokens, partial ? null : amount, partial);
        }
        Array.Sort(rows, static (left, right) => {
            int order = right.Tokens.CompareTo(left.Tokens);
            return order != 0 ? order : StringComparer.Ordinal.Compare(left.Name, right.Name);
        });
        return rows;
    }
#endif

    private static bool CoveredPrice(string name, TokenUsage usage, IReadOnlySet<string>? excludingModels,
        [System.Diagnostics.CodeAnalysis.NotNullWhen(true)] out ModelPrice? price)
    {
        price = null;
        return excludingModels?.Contains(name) != true && Prices.TryGetValue(name == "gpt-5.6" ? "gpt-5.6-sol" : name, out price)
            && (price.CacheWriteInputMultiplier is null || usage.CacheWriteInputTokens is not null || usage.InputTokens <= 0);
    }

    private static void Exclude(string name, TokenUsage usage, ref List<string>? models, ref long excluded)
    {
        excluded = new TokenUsage(excluded, 0, 0).Add(new TokenUsage(Math.Max(0, usage.TotalTokens), 0, 0)).InputTokens;
        (models ??= []).Add(name);
    }

    // Both GroupBy and the Rust table's index visit each ordinal model name once.
    private static CostSummary FinishEstimate(bool any, decimal amount, long excluded, List<string>? models)
    {
        if (models is null) return new CostSummary(amount, excluded, []);
        var names = models.ToArray();
        Array.Sort(names, StringComparer.Ordinal);
        return new CostSummary(any ? amount : null, excluded, names);
    }

    private static decimal TierCost(TokenUsage usage, ModelPrice price, bool high)
    {
        var inputMultiplier = high ? price.HighContextInputMultiplier ?? 1 : 1;
        var outputMultiplier = high ? price.HighContextOutputMultiplier ?? 1 : 1;
        return ((usage.UncachedInputTokens * price.InputUSDPerMillionTokens
            + usage.CachedInputTokens * price.CachedInputUSDPerMillionTokens
            + (usage.CacheWriteInputTokens ?? 0) * price.InputUSDPerMillionTokens * (price.CacheWriteInputMultiplier ?? 1)) * inputMultiplier
            + usage.OutputTokens * price.OutputUSDPerMillionTokens * outputMultiplier) / 1_000_000m;
    }

#if CODERIM_RUST_ACCOUNTING
    private sealed class EntitySummary(RustModelCost.ModelTable source, TokenUsage total) : IEntityUsageSummary
    {
        private RustModelCost.ModelTable? table = source;
        private RustModelCost.ModelTable Table => table ?? throw new ObjectDisposedException(nameof(EntitySummary));
        public TokenUsage Total { get; } = total;
        public CostSummary Estimate() => PriceTable(Table, null);
        public IReadOnlyList<AnalyticsRow> ModelRows() => GroupModels(Table);
        public void Dispose()
        {
            table?.Dispose();
            table = null;
        }
    }
#endif
    public static IEntityUsageSummary? TryPrepareEntity(UsageEvent[] events)
    {
#if CODERIM_RUST_ACCOUNTING
        if (events.Length is >= 512 and <= 1_000_000)
        {
            try
            {
                var table = RustModelCost.TrySummarizeBucket(events, out var total);
                return table is null ? null : new EntitySummary(table, total);
            }
            catch (InvalidDataException)
            {
                // Leave the entity unprepared if the combined summary was rejected.
            }
        }
#endif
        return null;
    }

    public static IReadOnlyList<AnalyticsRow> Group(IEnumerable<UsageEvent> events, string dimension)
    {
#if CODERIM_RUST_ACCOUNTING
        if (dimension is not ("project" or "session" or "day") && events is UsageEvent[] { Length: >= 512 and <= 1_000_000 } rows)
        {
            using var table = RustModelCost.TrySummarizeModels(rows);
            if (table is not null) return GroupModels(table);
        }
#endif
        return events
            .GroupBy(x => dimension switch { "project" => x.ProjectId, "session" => x.SessionId[..Math.Min(12, x.SessionId.Length)], "day" => x.OccurredAt.LocalDateTime.ToString("yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture), _ => x.Model })
            .Select(group => { var cost = Estimate(group); return new AnalyticsRow(dimension == "project" ? group.First().Project + " · " + group.Key[..Math.Min(6, group.Key.Length)] : group.Key, group.Aggregate(TokenUsage.Zero, (sum, x) => sum.Add(x.Usage)).TotalTokens, cost.Amount, cost.IsPartial); })
            .OrderByDescending(x => x.Tokens).ThenBy(x => x.Name, StringComparer.Ordinal).ToArray();
    }
}
