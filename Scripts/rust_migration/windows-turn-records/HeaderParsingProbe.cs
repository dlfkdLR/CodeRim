using System.Diagnostics;
using System.Text.Json;
using CodeRim.Core.Parsing;

internal static class HeaderParsingProbe
{
    private static readonly byte[] Token = """{"type":"event_msg","timestamp":"2026-03-02T12:01:00.0000001Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":7,"cached_input_tokens":1,"output_tokens":3}}}}"""u8.ToArray();

    internal static void Run(string query)
    {
        _ = CodexJsonlParser.Parse(Token);
        var request = JsonSerializer.Deserialize<Request>(File.ReadAllText(query))!;
        var states = new List<object>();
        foreach (var encoded in request.Rows)
        {
            byte[] line = Convert.FromBase64String(encoded);
            byte[] source = new byte[line.Length + 21];
            line.CopyTo(source, 13);
            try
            {
                var parsed = CodexJsonlParser.Parse(source.AsMemory(13, line.Length));
                var importer = new UsageLogSession("rollout-sample.jsonl", 24, "codex", new byte[32], false);
                importer.Consume(line, false);
                importer.Consume(Token, false);
                var result = importer.Complete();
                states.Add(new { parsed, result.Partial, result.ResourceLimitReached, result.Events });
            }
            catch (Exception error) { states.Add(new { error = error.GetType().Name }); }
        }

        var costs = new Dictionary<string, object>();
        foreach (var (workload, encoded) in request.CostRows)
        {
            var rows = encoded.Select(Convert.FromBase64String).ToArray();
            long Fold(int repeats)
            {
                long sum = 0;
                for (var i = 0; i < repeats; i++)
                    foreach (var line in rows)
                    {
                        var p = CodexJsonlParser.Parse(line);
                        sum += (int)p.Kind + (p.SessionMetadata?.Id?.Length ?? 0) + (p.TaskStarted?.Ordinal ?? 0);
                    }
                return sum;
            }
            Fold(300);
            var before = GC.GetAllocatedBytesForCurrentThread();
            var start = Stopwatch.GetTimestamp();
            var checksum = Fold(3000);
            var elapsed = Stopwatch.GetElapsedTime(start);
            var allocated = GC.GetAllocatedBytesForCurrentThread() - before;
            costs[workload] = new { microseconds = elapsed.TotalMicroseconds, allocated, checksum, records = 3000 * rows.Length };
        }
        Console.WriteLine(JsonSerializer.Serialize(new { states, costs, loaded = AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true }));
    }

    private sealed record Request(string[] Rows, Dictionary<string,string[]> CostRows);
}
