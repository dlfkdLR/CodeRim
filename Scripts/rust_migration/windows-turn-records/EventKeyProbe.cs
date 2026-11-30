using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;
using CodeRim.Core.Services;

internal static class EventKeyProbe
{
    private static readonly Func<string, TokenObservation, string> Key = typeof(UsageLogSession)
        .GetMethod("EventKey", BindingFlags.NonPublic | BindingFlags.Static)!
        .CreateDelegate<Func<string, TokenObservation, string>>();

    internal static async Task Import(string directory, string database)
    {
        var scan = await new UsageScanner("codex", [directory], new byte[32]).ScanAsync(WeekStart.Monday);
        var rows = new UsageRepository(database).Merge("codex", scan.Events);
        Console.WriteLine(JsonSerializer.Serialize(new { input = scan.Events.Select(e => e.EventKey), stored = rows.Select(e => e.EventKey).Order() }));
    }

    internal static void Run()
    {
        string session = Convert.ToHexString(SHA256.HashData("fixture-session"u8));
        var inputs = Enumerable.Range(0, 1000).Select(i => new TokenObservation(
            DateTimeOffset.UnixEpoch.AddTicks(1_000_000_000_000_007 + 13 * i),
            i % 2 == 0 ? i : null,
            i % 4 == 1 ? null : new TokenUsage(i + 700, 47, 61, 21),
            i % 4 == 2 ? null : new TokenUsage(i + 100_000_000, 1056, 2005))).ToArray();
        var shapes = new Dictionary<string, string>();
        foreach (var culture in new[] { "en-US", "ko-KR", "ar-EG", "fa-IR" })
        {
            CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo(culture);
            using var history = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            foreach (var id in new[] { session, session.ToLowerInvariant(), "", "Σé/이름", new string('F', 65) })
                foreach (var entry in inputs.Take(151))
                    history.AppendData(Encoding.ASCII.GetBytes(Key(id, entry)));
            shapes[culture] = Convert.ToHexString(history.GetHashAndReset());
        }
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;

        var lines = Enumerable.Range(0, 490).Select(i => JsonSerializer.SerializeToUtf8Bytes(new
        {
            type = "event_msg", ordinal = i, timestamp = DateTimeOffset.UnixEpoch.AddSeconds(1_000_000 + i),
            payload = new { type = "token_count", info = new
            {
                last_token_usage = new { input_tokens = 70 + i, cached_input_tokens = 3, output_tokens = 6 },
                total_token_usage = new { input_tokens = (i + 1) * (140 + i) / 2, cached_input_tokens = (i + 1) * 3, output_tokens = (i + 1) * 6 }
            }}
        })).ToArray();
        long ImportFile(int count)
        {
            var source = new UsageLogSession("fixture.jsonl", 1000, "codex", null, false);
            source.Consume("""{"type":"session_meta","payload":{"id":"fixture-session"}}"""u8.ToArray(), false);
            for (int i = 0; i < count; i++) source.Consume(lines[i], false);
            var result = source.Complete();
            return result.Events.Count * 1000L + result.Events.Sum(e => (int)e.EventKey[3]);
        }

        var costs = new List<object>();
        foreach (var (label, count, repeats) in new[] { ("key", 1000, 10), ("one-event-file", 1, 250), ("48-event-file", 48, 55), ("490-event-file", 490, 7) })
        {
            long Fold(int passes)
            {
                long checksum = 0;
                for (int i = 0; i < passes; i++)
                {
                    if (label == "key")
                        foreach (var entry in inputs) checksum += Key(session, entry)[1];
                    else checksum += ImportFile(count);
                }
                return checksum;
            }
            Fold(3);
            for (int i = 0; i < 5; i++)
            {
                var before = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                var checksum = Fold(repeats);
                var elapsed = Stopwatch.GetElapsedTime(start);
                var managedBytes = GC.GetAllocatedBytesForCurrentThread() - before;
                costs.Add(new { label, calls = repeats * count, checksum, elapsedUs = elapsed.TotalMicroseconds, managedBytes });
            }
        }
        Console.WriteLine(JsonSerializer.Serialize(new { shapes, costs }));
    }
}
