using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Core.Parsing;

var mode = args[0];
var root = Path.GetFullPath(args[1]);
var database = Path.GetFullPath(args[2]);
var moment = new DateTimeOffset(2026, 5, 16, 12, 0, 0, TimeSpan.Zero);
var output = new List<object>();

if (mode == "reopen")
{
    var repository = new UsageRepository(database);
    foreach (var provider in new[] { "codex", "claude" })
        output.Add(new { provider, events = Events(repository.Read(provider)), sessions = Sessions(repository.ReadSessionDetails(provider)) });
}
else if (mode == "stored-sessions")
{
    var repository = new UsageRepository(database);
    foreach (var provider in args.Skip(3))
    {
        try
        {
            var rows = repository.ReadSessionDetails(provider);
            var aliases = rows.GroupBy(x => x.Id).SelectMany(g =>
                g.Skip(1).Select(x => ReferenceEquals(g.First().Attachments, x.Attachments)));
            output.Add(new { provider, digest = Sessions(rows), count = rows.Count,
                images = rows.Sum(x => x.Attachments.Count), aliases = aliases.ToArray(),
                mutable = rows.All(x => x.Attachments is IList<AttachmentObservation> { IsReadOnly: false }) });
        }
        catch (Exception error)
        {
            output.Add(new { provider, error = error.GetType().Name, error.Message });
        }
    }
}
else if (mode == "stored-session-cost")
{
    var repository = new UsageRepository(database);
    using var process = Process.GetCurrentProcess();
    foreach (var provider in args.Skip(3))
    {
        for (int i = 0; i < 10; i++)
        {
            long bytes = GC.GetAllocatedBytesForCurrentThread();
            var cpu = process.TotalProcessorTime;
            long start = Stopwatch.GetTimestamp();
            var rows = repository.ReadSessionDetails(provider);
            double elapsed = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
            long allocated = GC.GetAllocatedBytesForCurrentThread() - bytes;
            double cpuUs = (process.TotalProcessorTime - cpu).TotalMicroseconds;
            if (i >= 2) output.Add(new { provider, elapsed, allocated, cpuUs,
                links = rows.Count, images = rows.Sum(r => r.Attachments.Count) });
        }
    }
}
else if (mode == "warm-directory")
{
    int count = int.Parse(args[3]);
    Directory.CreateDirectory(root);
    for (int i = 0; i < count; i++)
    {
        var path = Path.Combine(root, $"source-{i:D4}.jsonl");
        if (File.Exists(path)) continue;
        var header = JsonSerializer.Serialize(new { type = "session_meta", payload = new { id = $"session-{i}" } });
        const string token = """{"type":"event_msg","timestamp":"2026-05-16T11:59:00Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1},"last_token_usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1}}}}""";
        File.WriteAllText(path, i % 5 == 0 ? header + "\n" + token + "\n" : header + "\n");
    }
    var scanner = new UsageScanner("codex", [root], new byte[32]);
    var first = scanner.Scan(WeekStart.Monday, moment);
    if (first.Events.Count != (count + 4) / 5 || first.Sessions.Count != count)
        throw new InvalidDataException($"Expected {(count+4)/5} events and {count} sessions, got {first.Events.Count} and {first.Sessions.Count}.");
    for (int warmup = 0; warmup < 3; warmup++) scanner.Scan(WeekStart.Monday, moment);
    using var process = Process.GetCurrentProcess();
    for (int i = 0; i < 9; i++)
    {
        var begin = process.TotalProcessorTime;
        var bytes = GC.GetAllocatedBytesForCurrentThread();
        var start = Stopwatch.GetTimestamp();
        var scan = scanner.Scan(WeekStart.Monday, moment);
        var microseconds = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
        var allocated = GC.GetAllocatedBytesForCurrentThread() - bytes;
        var cpu = (process.TotalProcessorTime - begin).TotalMicroseconds;
        if (scan.ContentVersion != first.ContentVersion) throw new InvalidDataException("Unchanged directory changed version");
        output.Add(new { scan.SourceCount, n = scan.Events.Count, sessions = scan.Sessions.Count,
            eventHash = Events(scan.Events), sessionHash = Sessions(scan.Sessions), microseconds, allocated, cpu });
    }
}
else if (mode == "revision")
{
    using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
    long[] counts = [long.MinValue, -3, -1, 0, 1, 4, long.MaxValue];
    var rng = new Random(464);
    for (int i = 0; i < 16_384; i++)
    {
        long Count() => counts[rng.Next(counts.Length)];
        UsageEvent Event(string id) => new("key", moment.AddTicks(rng.Next(3)).ToOffset(TimeSpan.FromHours(rng.Next(-12,13))),
            new TokenUsage(Count(), Count(), Count(), rng.Next(4) == 0 ? null : Count()), id, id, id, "claude", id)
            { Repaired = rng.Next(4) == 0, ImportParentSessionId = rng.Next(2) == 0 ? null : "first",
                PricingContext = rng.Next(2) == 0 ? PricingContext.HighContext : null };
        var merged = ClaudeJsonlParser.Merge(Event("first"), Event("next"));
        hash.AppendData(JsonSerializer.SerializeToUtf8Bytes(Row(merged)));
    }
    output.Add(new { revisions = 16_384, digest = Convert.ToHexString(hash.GetHashAndReset()) });
}
else
{
    Directory.CreateDirectory(root);
    var bench = mode is "bench" or "heap";
    foreach (var provider in new[] { "codex", "claude" })
    {
        var sources = Path.Combine(root, provider);
        Directory.CreateDirectory(sources);
        string Source(string name) => Path.Combine(sources, name + ".jsonl");
        var count = bench ? (args.Length > 3 ? int.Parse(args[3]) : 2048) : 96;
        void Write(string path, int size, int revision, bool named = true)
        {
            var lines = new List<string>();
            if (provider == "codex")
                lines.Add(named ? """{"type":"session_meta","payload":{"id":"scan-merge","cwd":"C:/work/shared"}}"""
                    : """{"type":"session_meta","payload":{"id":"scan-merge"}}""");
            for (int i = 1; i <= size; i++)
            {
                var timestamp = moment.AddSeconds(i - 3200).AddTicks(i).ToOffset(TimeSpan.FromHours(revision)).ToString("O");
                if (provider == "claude")
                    lines.Add(JsonSerializer.Serialize(new {
                        type = "assistant", timestamp, sessionId = "s-" + i % 17, cwd = "C:/p/" + revision,
                        message = new { role = "assistant", model = "claude-sonnet-4-6", id = "item-" + i,
                            usage = new { input_tokens = i % 5 + revision, output_tokens = i % 7 - Math.Min(i % 7,revision),
                                cache_read_input_tokens = revision, cache_creation_input_tokens = 5 - revision } } }));
                else
                    lines.Add(JsonSerializer.Serialize(new { type = "event_msg", timestamp, ordinal = i,
                        payload = new { type = "token_count", info = new {
                            total_token_usage = new { input_tokens = 17 * i, cached_input_tokens = 2 * i, output_tokens = 3 * i },
                            last_token_usage = new { input_tokens = 17, cached_input_tokens = 2, output_tokens = 3 } } } }));
            }
            File.WriteAllLines(path, lines);
        }
        var active = Source("active");
        var copy = Source("archived");
        var agent = Source("agent-fixture");
        Write(active, count, 0);
        File.Copy(active, copy, overwrite:true);
        Write(agent, count - 1, 2);
        var scanner = new UsageScanner(provider, [sources], new byte[32]);
        string? priorVersion = null;
        if (mode == "heap")
        {
            var before = GC.GetTotalMemory(forceFullCollection: true);
            var initial = ReadAndDrop(scanner, moment);
            var retained = GC.GetTotalMemory(forceFullCollection: true);
            var samples = new List<object>();
            for (var trial = 0; trial < 6; trial++)
            {
                GC.Collect(2, GCCollectionMode.Forced, blocking: true, compacting: true);
                GC.WaitForPendingFinalizers();
                var startBytes = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                var after = ReadAndDrop(scanner, moment);
                var elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
                var allocated = GC.GetAllocatedBytesForCurrentThread() - startBytes;
                if (after != initial || initial != count) throw new InvalidDataException("Post-GC scan lost events");
                samples.Add(new { elapsedUs, allocated });
            }
            output.Add(new { provider, initial, copiedSources = 3, retainedManagedBytes = retained - before, samples });
            GC.KeepAlive(scanner);
            continue;
        }
        if (bench)
        {
            for (int i = 0; i < 13; i++)
            {
                var allocated = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                var sample = scanner.Scan(WeekStart.Monday, moment);
                var elapsed = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
                var bytes = GC.GetAllocatedBytesForCurrentThread() - allocated;
                if (sample.Events.Count < count || sample.SourceCount != 3) throw new InvalidDataException($"Benchmark {provider} found {sample.Events.Count} rows in {sample.SourceCount} sources: {sample.StatusMessage}");
                output.Add(new { provider, i, count = sample.Events.Count, elapsed, bytes });
            }
            continue;
        }
        async Task Capture(string stage, DateTimeOffset now, WeekStart week = WeekStart.Monday)
        {
            var result = await scanner.ScanAsync(week, now);
            var count = result.Events.Count;
            var digest = Events(result.Events);
            output.Add(new { provider, stage, result.SourceCount, result.StatusMessage, result.HasMoreWork,
                count, digest, result.Snapshot, sessions = Sessions(result.Sessions), sameVersion = priorVersion == result.ContentVersion });
            if (stage == "first" && count < 96) throw new InvalidDataException("No distinct accounting history");
            priorVersion = result.ContentVersion;
            new UsageRepository(database).Merge(provider, result.Events, result.Sessions);
            // The existing API returns a mutable List behind IReadOnlyList. Consumers
            // cannot change the next scan by clearing or replacing these references.
            if (result.Events is List<UsageEvent> callerList) callerList.Clear();
        }
        await Capture("first", moment);
        await Capture("cached", moment);
        await Capture("new-week", moment.AddDays(3), WeekStart.Sunday);
        Write(copy, count + 12, 3);
        scanner.InvalidateCachedSource(copy);
        await Capture("revised", moment);
        File.Delete(agent);
        await Capture("agent-gone", moment);
        Write(agent, 33, 1);
        scanner.InvalidateCachedSources();
        await Capture("rediscovered", moment);
        foreach (var p in Directory.EnumerateFiles(sources)) File.Delete(p);
        await Capture("empty", moment);
        Write(active, 1, 0);
        await Capture("returned", moment);
        using var cancel = new CancellationTokenSource();
        cancel.Cancel();
        try { await scanner.ScanAsync(WeekStart.Monday, moment, cancel.Token); throw new InvalidDataException("Cancellation was ignored"); }
        catch (OperationCanceledException) { }
        await Capture("after-cancellation", moment);
        if (provider == "codex")
        {
            Write(active, 11, 0, named: false);
            var bounded = new UsageScanner([sources], 20, 7, 7, UsageScanner.MaximumSourceBytes,
                UsageScanner.MaximumBytesPerScan, UsageScanner.MaximumScanDuration);
            foreach (var phase in new[] { "cap", "resume" })
            {
                if (phase == "resume") Write(active, 3, 0, named: false);
                var scan = await bounded.ScanAsync(WeekStart.Monday, moment);
                output.Add(new { phase, scan.SourceCount, scan.StatusMessage, scan.HasMoreWork, events = Events(scan.Events), scan.Snapshot });
            }
            Write(active, 3, 0, named: false);
            Write(copy, 2, 0, named: false);
            using var interrupt = new CancellationTokenSource();
            var interruptNextFile = false;
            var interrupted = new UsageScanner([sources], 100, 100, 100, UsageScanner.MaximumSourceBytes,
                UsageScanner.MaximumBytesPerScan, UsageScanner.MaximumScanDuration, sourceParsed: _ =>
                {
                    if (interruptNextFile) interrupt.Cancel();
                });
            var starting = await interrupted.ScanAsync(WeekStart.Monday, moment);
            Write(active, 6, 0, named: false);
            Write(copy, 5, 0, named: false);
            interruptNextFile = true;
            try { await interrupted.ScanAsync(WeekStart.Monday, moment, interrupt.Token); throw new InvalidDataException("Mid-scan cancellation was ignored"); }
            catch (OperationCanceledException) { }
            interruptNextFile = false;
            var recovered = await interrupted.ScanAsync(WeekStart.Monday, moment);
            if (starting.Events.Count != 3 || recovered.Events.Count != 6) throw new InvalidDataException("Interrupted source revisions were lost");
            output.Add(new { stage = "reparse-after-interruption", before = Events(starting.Events), after = Events(recovered.Events), recovered.Snapshot });
        }
    }
}
Console.WriteLine(JsonSerializer.Serialize(output));

static object Row(UsageEvent e) => new { e.EventKey, at = e.OccurredAt.ToString("O"), e.Usage, e.Model, e.Project,
    e.SessionId, e.Provider, e.ProjectId, e.ImportParentSessionId, e.PricingContext, e.Repaired };
static string Digest<T>(T value) => Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(value)));
static string Events(IEnumerable<UsageEvent> rows) => Digest(rows.Select(Row));
static string Sessions(IEnumerable<SessionDetails> rows) => Digest(rows);

[System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
static int ReadAndDrop(UsageScanner scanner, DateTimeOffset now) => scanner.Scan(WeekStart.Monday, now).Events.Count;
