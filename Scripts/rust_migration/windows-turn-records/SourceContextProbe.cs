using System.Diagnostics;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;
using CodeRim.Core.Services;

internal static class SourceContextProbe
{
    internal static async Task Import(string directory, string database)
    {
        var scan = await new UsageScanner("codex", [directory], new byte[32]).ScanAsync(WeekStart.Monday);
        var saved = new UsageRepository(database).Merge("codex", scan.Events, scan.Sessions);
        Console.WriteLine(JsonSerializer.Serialize(new { rows = saved.Count, scan.Sessions }));
    }

    internal static void Run(string path)
    {
        var inputs = JsonSerializer.Deserialize<Dictionary<string, string[][]>>(File.ReadAllText(path))!;
        var tokens = Enumerable.Range(1, 100).Select(i => JsonSerializer.SerializeToUtf8Bytes(new
        {
            type = "event_msg", ordinal = i, timestamp = DateTimeOffset.UnixEpoch.AddSeconds(1800000000 + i),
            payload = new { type = "token_count", info = new {
                last_token_usage = new { input_tokens = 15, cached_input_tokens = 2, output_tokens = 6 },
                total_token_usage = new { input_tokens = 15 * i, cached_input_tokens = 2 * i, output_tokens = 6 * i }
            }}
        })).ToArray();
        _ = CodexJsonlParser.Parse(tokens[0]);
        var states = new Dictionary<string, List<object>>();
        var samples = new List<object>();
        foreach (var (name, encoded) in inputs)
        {
            var batches = encoded.Select(seq => seq.Select(Convert.FromBase64String).ToArray()).ToArray();
            var checks = new List<object>();
            foreach (var rows in batches)
            foreach (bool strict in new[] { false, true })
            {
                try
                {
                    var source = Source(strict);
                    for (int i = 0; i < rows.Length; i++)
                    {
                        source.Consume(rows[i], false);
                        source.Consume(tokens[i], false);
                    }
                    var result = source.Complete();
                    checks.Add(new { result.Partial, result.UncountedUsage, result.Events, result.Details });
                }
                catch (Exception error) { checks.Add(new { exception = error.GetType().FullName }); }
            }
            states[name] = checks;
            if (!name.StartsWith("cost-", StringComparison.Ordinal)) continue;
            long Fold(int repeats)
            {
                long checksum = 0;
                for (int i = 0; i < repeats; i++)
                foreach (var rows in batches)
                {
                    var source = Source(false);
                    foreach (var row in rows) source.Consume(row, false);
                    source.Consume(tokens[0], false);
                    var result = source.Complete();
                    checksum += result.Events.Count + result.Events.Sum(e => e.Model.Length + e.Project.Length)
                        + (result.Details?.ProjectName?.Length ?? 0);
                }
                return checksum;
            }
            Fold(20);
            int records = 500 * batches.Sum(b => b.Length);
            for (int sample = 0; sample < 5; sample++)
            {
                var before = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                var checksum = Fold(500);
                var us = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
                var used = GC.GetAllocatedBytesForCurrentThread() - before;
                samples.Add(new { name, records, checksum, us, used });
            }
        }
        Console.WriteLine(JsonSerializer.Serialize(new { states, samples }));
    }

    private static UsageLogSession Source(bool strict) =>
        new("rollout-fixture.jsonl", 500, "codex", new byte[32], strict);
}
