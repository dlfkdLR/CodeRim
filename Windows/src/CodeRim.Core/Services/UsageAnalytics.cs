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
        // A derived List may reimplement IEnumerable and yield rows even with an empty backing list.
        if (events is UsageEvent[] { Length: 0 }
            || events is List<UsageEvent> { Count: 0 } list && list.GetType() == typeof(List<UsageEvent>))
            return new CostSummary(0m, 0, []);
#if CODERIM_RUST_ACCOUNTING
        if (events is UsageEvent[] { Length: >= 512 and <= 1_000_000 } rows)
        {
            using var table = RustModelCost.SummarizeModels(rows);
            return PriceTable(table, excludingModels);
        }
#endif
        decimal amount = 0;
        long excluded = 0;
        var models = new HashSet<string>(StringComparer.Ordinal);
        var any = false;
        foreach (var group in events.GroupBy(item => item.Model, StringComparer.Ordinal))
        {
#if CODERIM_RUST_ACCOUNTING
            if (group is ICollection<UsageEvent> { Count: >= 32 })
            {
                any |= AddPricedModel(group.Key, RustModelCost.Summarize(group), excludingModels, models, ref amount, ref excluded);
                continue;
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
                Exclude(group.Key, usage, models, ref excluded);
                continue;
            }
            any = true;
            foreach (var tier in group.GroupBy(item => item.PricingContext == PricingContext.HighContext))
            {
                var tierUsage = tier.Aggregate(TokenUsage.Zero, (sum, item) => sum.Add(item.Usage));
                amount += TierCost(tierUsage, price, tier.Key);
            }
        }
        return new CostSummary(any || models.Count == 0 ? amount : null, excluded, models.Order(StringComparer.Ordinal).ToArray());
    }
#if CODERIM_RUST_ACCOUNTING
    internal static CostSummary EstimateBucket(ReadOnlySpan<UsageEvent> rows, IReadOnlySet<string> excluding, out TokenUsage usage)
    {
        if (rows.IsEmpty)
        {
            usage = TokenUsage.Zero;
            return new CostSummary(0m, 0, []);
        }
        using var table = RustModelCost.SummarizeBucket(rows, out usage);
        return PriceTable(table, excluding);
    }

    private static CostSummary PriceTable(RustModelCost.ModelTable table, IReadOnlySet<string>? excluding)
    {
        decimal amount = 0;
        long excluded = 0;
        var models = new HashSet<string>(StringComparer.Ordinal);
        var any = false;
        for (int i = 0; i < table.Names.Count; i++)
            any |= AddPricedModel(table.Names[i], table[i], excluding, models, ref amount, ref excluded);
        return new CostSummary(any || models.Count == 0 ? amount : null, excluded, models.Order(StringComparer.Ordinal).ToArray());
    }

    private static bool AddPricedModel(string name, RustModelCost.Summary summary, IReadOnlySet<string>? excludingModels,
        HashSet<string> models, ref decimal amount, ref long excluded)
    {
        var total = summary.Total.ToUsage();
        var coverage = AddModelCharge(name, summary, total, excludingModels, ref amount);
        if (coverage == ModelCoverage.Excluded) Exclude(name, total, models, ref excluded);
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

    private static void Exclude(string name, TokenUsage usage, HashSet<string> models, ref long excluded)
    {
        excluded = new TokenUsage(excluded, 0, 0).Add(new TokenUsage(Math.Max(0, usage.TotalTokens), 0, 0)).InputTokens;
        models.Add(name);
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
                var table = RustModelCost.SummarizeBucket(events, out var total);
                return new EntitySummary(table, total);
            }
            catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException or InvalidDataException)
            {
                // A partial update can still provide the older model-table export.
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
            try
            {
                using var table = RustModelCost.SummarizeModels(rows);
                return GroupModels(table);
            }
            catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
            {
                // Mixed installations may still handle these model groups through the earlier path.
            }
        }
#endif
        return events
            .GroupBy(x => dimension switch { "project" => x.ProjectId, "session" => x.SessionId[..Math.Min(12, x.SessionId.Length)], "day" => x.OccurredAt.LocalDateTime.ToString("yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture), _ => x.Model })
            .Select(group => { var cost = Estimate(group); return new AnalyticsRow(dimension == "project" ? group.First().Project + " · " + group.Key[..Math.Min(6, group.Key.Length)] : group.Key, group.Aggregate(TokenUsage.Zero, (sum, x) => sum.Add(x.Usage)).TotalTokens, cost.Amount, cost.IsPartial); })
            .OrderByDescending(x => x.Tokens).ThenBy(x => x.Name, StringComparer.Ordinal).ToArray();
    }
}
