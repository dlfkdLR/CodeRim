using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Services;

internal static class ImportProbe
{
    internal static void Run(string root)
    {
        var states = new Dictionary<string, List<object>>();
        var costs = new List<object>();
        foreach (var path in Directory.GetFiles(root, "*.jsonl").Order())
        {
            string name = Path.GetFileNameWithoutExtension(path);
            long size = new FileInfo(path).Length;
            string provider = name.StartsWith("claude", StringComparison.Ordinal) ? "claude" : "codex";
            var rows = new List<object>();
            foreach (bool strict in new[] { false, true })
            foreach (var (limit, budget) in new[] {
                (5000, size), (1, size), (5000, Math.Max(0, size - 1)), (5000, Math.Min(size, 65536L))
            }.Distinct())
            {
                var read = UsageSourceReader.Read(path, limit, budget, provider, new byte[32], strict, CancellationToken.None);
                bool verified = UsageSourceReader.VerifyPrefix(path, budget, read, CancellationToken.None);
                rows.Add(new { strict, limit, budget, read.Partial, read.ResourceLimitReached, read.UncountedUsage,
                    read.Details, count = read.Events.Count,
                    eventHash = Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(read.Events))),
                    prefix = read.PrefixHash is null ? null : Convert.ToHexString(read.PrefixHash), verified });
            }
            states.Add(name, rows);
            if (name.Contains("boundary-", StringComparison.Ordinal)) continue;
            int repeats = size > 60000 ? 3 : 60;
            for (int sample = 0; sample < 5; sample++)
            {
                var before = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                int checksum = 0;
                for (int i = 0; i < repeats; i++)
                {
                    var read = UsageSourceReader.Read(path, 5000, size, provider, new byte[32], false, CancellationToken.None);
                    checksum += read.Events.Count + (read.Partial ? 1 : 0) + (read.PrefixHash?[0] ?? 0);
                }
                double us = Stopwatch.GetElapsedTime(start).TotalMicroseconds / repeats;
                long used = (GC.GetAllocatedBytesForCurrentThread() - before) / repeats;
                costs.Add(new { name, us, used, checksum });
            }
        }
        Console.WriteLine(JsonSerializer.Serialize(new { states, costs }));
    }
}
