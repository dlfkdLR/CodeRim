using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

internal static class ModelRows
{
    private static readonly DateTimeOffset Day = new(2026, 3, 10, 0, 0, 0, TimeSpan.Zero);
    private static readonly string[] Names = ["gpt-6-astra", "gpt-5.6", "unknown", "gpt-5.6-sol", "gpt-5.5", "e\u0301", "é", "", "모델"];

    private static UsageEvent[] Rows(int size, int distinct)
    {
        var rows = new UsageEvent[size];
        for (int i = 0; i < size; i++)
        {
            int slot = i % distinct;
            var name = slot < Names.Length ? Names[slot] : "model-" + slot;
            rows[i] = new UsageEvent("event-" + i, Day.AddHours(i % 24), new TokenUsage(1000 + i, i % 10, i % 7, 5),
                name, "project-" + i % 3, "session-prefix-" + i % 5, "codex", "project-id-" + i % 3)
                { PricingContext = i % 3 == 0 ? PricingContext.HighContext : PricingContext.Standard };
        }
        return rows;
    }

    private static string Signature(IEnumerable<UsageEvent> events, string dimension)
    {
        try
        {
            var rows = UsageAnalytics.Group(events, dimension);
            var bytes = JsonSerializer.SerializeToUtf8Bytes(rows.Select(r => new {
                r.Name, r.Tokens, cost = r.Cost is decimal v ? decimal.GetBits(v) : null, r.Partial
            }));
            return rows.GetType().Name + "/" + rows.Count + "/" + Convert.ToHexString(SHA256.HashData(bytes));
        }
        catch (Exception ex) when (ex is ArgumentException or NullReferenceException or OverflowException)
        {
            return ex.GetType().Name + "/" + ex.Message;
        }
    }

    internal static string SparseSignature() => Signature(Rows(512, 512), "model");

    private static string EntitySignature(UsageEvent[] events, bool includeCost)
    {
        string stage = "total";
        try
        {
#if CODERIM_PREPARED_ENTITY
            using var prepared = UsageAnalytics.TryPrepareEntity(events);
            var total = prepared?.Total ?? events.Aggregate(TokenUsage.Zero, (sum, item) => sum.Add(item.Usage));
            stage = "cost";
            var cost = includeCost ? prepared?.Estimate() ?? UsageAnalytics.Estimate(events) : null;
            stage = "models";
            var models = prepared?.ModelRows() ?? UsageAnalytics.Group(events, "model");
#else
            var total = events.Aggregate(TokenUsage.Zero, (sum, item) => sum.Add(item.Usage));
            stage = "cost";
            var cost = includeCost ? UsageAnalytics.Estimate(events) : null;
            stage = "models";
            var models = UsageAnalytics.Group(events, "model");
#endif
            var bytes = JsonSerializer.SerializeToUtf8Bytes(new {
                total, amount = cost?.Amount is decimal amount ? decimal.GetBits(amount) : null,
                excludedTokens = cost?.ExcludedTokens, excludedModels = cost?.ExcludedModels,
                models = models.Select(m => new { m.Name, m.Tokens, m.Partial, amount = m.Cost is decimal d ? decimal.GetBits(d) : null })
            });
            return Convert.ToHexString(SHA256.HashData(bytes));
        }
        catch (Exception error) when (error is ArgumentException or NullReferenceException or OverflowException)
        {
            return stage + "/" + error.GetType().Name + "/" + error.Message;
        }
    }

    internal static Dictionary<string, string> EntityStates()
    {
        var cases = new Dictionary<string, string>();
        foreach (var size in new[] { 0, 1, 511, 512, 513, 4096, 8193 })
        foreach (bool includeCost in new[] { false, true })
        {
            var rows = Rows(size, 9);
            var key = size + "/" + includeCost;
            cases[key] = EntitySignature(rows, includeCost);
            if (size == 0) continue;
            rows[^1] = rows[^1] with { Usage = new TokenUsage(long.MaxValue, 0, long.MaxValue) };
            cases[key + "/saturated"] = EntitySignature(rows, includeCost);
            rows[^1] = rows[^1] with { Model = null!, Usage = new TokenUsage(25, 0, 5) };
            cases[key + "/null-model"] = EntitySignature(rows, includeCost);
            rows[^1] = null!;
            cases[key + "/null-event"] = EntitySignature(rows, includeCost);
        }
        return cases;
    }

    internal static Dictionary<string, string> States()
    {
        var output = new Dictionary<string, string>();
        foreach (int size in new[] { 0, 1, 31, 32, 128, 511, 512, 513, 1024, 8193 })
        {
            var rows = Rows(size, 9);
            foreach (string dimension in new[] { "model", "", "project", "session", "day" })
                output[size + "/" + dimension] = Signature(rows, dimension);
            output[size + "/list"] = Signature(rows.ToList(), "model");
            output[size + "/iterator"] = Signature(rows.Select(x => x), "model");
            output[size + "/distinct"] = Signature(Rows(size, Math.Max(1, size)), "model");
            if (size == 0) continue;
            var original = rows[0];
            foreach (var (label, usage) in new (string, TokenUsage)[] {
                ("zero", TokenUsage.Zero), ("negative", new(-7, 2, 9)), ("overflow", new(long.MaxValue, 10, long.MaxValue, 0)),
                ("unknown-write", new(42, 3, 5)), ("invalid-cache", new(2, 10, 0, 1)) })
            {
                rows[0] = original with { Usage = usage, PricingContext = (PricingContext)91 };
                output[size + "/" + label] = Signature(rows, "model");
                rows[0] = rows[0] with { Model = null! };
                output[size + "/null-" + label] = Signature(rows, "model");
            }
            rows[0] = null!;
            output[size + "/null-row"] = Signature(rows, "model");
        }
        return output;
    }

    internal static object Cost()
    {
        var output = new List<object>();
        foreach (var (size, cardinality) in new[] { (511,9), (512,1), (512,9), (4096,9), (4096,4096), (8193,8193) })
        {
            var rows = Rows(size, cardinality);
            var samples = new List<object>();
            for (int i = 0; i < 9; i++)
            {
                long before = GC.GetAllocatedBytesForCurrentThread();
                var timer = Stopwatch.StartNew();
                var result = UsageAnalytics.Group(rows, "model");
                timer.Stop();
                var allocated = GC.GetAllocatedBytesForCurrentThread() - before;
                if (result.Count != cardinality) throw new InvalidDataException("Model count changed");
                samples.Add(new { elapsedUs = timer.Elapsed.TotalMicroseconds, allocated });
            }
            output.Add(new { size, cardinality, samples });
        }
        return output;
    }
}
