using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;
using CodeRim.Core.Services;
using System.Text.Json;

namespace CodeRim.Core.Tests;

public sealed class UsageScannerTests
{

    public static bool IsWindows => OperatingSystem.IsWindows();

    [Theory]
    [InlineData(0)]
    [InlineData(65536)]
    public void ShortReadDoesNotCertifyTheFrozenPrefix(int padding)
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "short.jsonl");
            var record = TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20) + "\n";
            var tail = TokenLine("2026-08-27T01:00:02Z", 2, 150, 90, 30) + "\n";
            File.WriteAllText(source, """{"type":"session_meta","payload":{"id":"short"}}""" + new string(' ', padding) + "\n" + record);
            var length = new FileInfo(source).Length + System.Text.Encoding.UTF8.GetByteCount(tail);
            var token = TestContext.Current.CancellationToken;
            var shortRead = UsageSourceReader.Read(source, 100, length, "codex", null, false, token);
            Assert.True(shortRead.Partial);
            Assert.False(shortRead.ResourceLimitReached);
            Assert.Null(shortRead.PrefixHash);
            File.AppendAllText(source, tail);
            var complete = UsageSourceReader.Read(source, 100, length, "codex", null, false, token);
            Assert.True(UsageSourceReader.VerifyPrefix(source, length, complete, token));
            Assert.Equal(2, complete.Events.Count);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact(Skip = "Requires native Windows file identity", SkipUnless = nameof(IsWindows))]
    public void RejectsIdenticalContentFromReplacedWindowsFileIdentity()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "identity.jsonl");
            File.WriteAllLines(source, [TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20)]);
            var length = new FileInfo(source).Length;
            var parsed = UsageSourceReader.Read(source, 100, length, "codex", null, false,
                TestContext.Current.CancellationToken);
            Assert.NotNull(parsed.Identity);
            var replacement = source + ".replacement";
            File.Copy(source, replacement); File.Move(replacement, source, overwrite: true);
            Assert.False(UsageSourceReader.VerifyPrefix(source, length, parsed, TestContext.Current.CancellationToken));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task ReadsStablePrefixWhileWriterContinuesAndThenCollectsTail()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "active.jsonl");
            File.WriteAllLines(source, ["""{"type":"session_meta","payload":{"id":"active"}}""",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20)]);
            var appendAfterRead = true;
            var scanner = new UsageScanner([root],
                UsageScanner.MaximumSourceCount, UsageScanner.MaximumEventCount,
                UsageScanner.MaximumEventsPerSource, UsageScanner.MaximumSourceBytes,
                UsageScanner.MaximumBytesPerScan, UsageScanner.MaximumScanDuration,
                sourceParsed: path =>
                {
                    if (!appendAfterRead) return;
                    appendAfterRead = false;
                    // Force append between the frozen read and post-read validation.
                    // Thread-pool scheduling cannot turn this into an unchanged-file test.
                    File.AppendAllText(path, TokenLine("2026-08-27T01:00:02Z", 2, 150, 90, 30) + "\n");
                });
            var active = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.False(appendAfterRead);
            Assert.Equal(120, active.Snapshot.AllTime.TotalTokens);
            Assert.Single(active.Events);
            Assert.True(active.HasMoreWork);
            Assert.Equal(DataQuality.Partial, active.Snapshot.Quality);
            var complete = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(180, complete.Snapshot.AllTime.TotalTokens);
            Assert.Equal(2, complete.Events.Count);
            Assert.Equal(DataQuality.Exact, complete.Snapshot.Quality);
            Assert.False(complete.HasMoreWork);
            var unchanged = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(180, unchanged.Snapshot.AllTime.TotalTokens);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task ContentVersionChangesOnlyWhenASourceChanges()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "session.jsonl");
            var line = """{"type":"event_msg","timestamp":"2026-09-01T00:00:01Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20},"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}""";
            File.WriteAllLines(source, ["""{"type":"session_meta","payload":{"id":"versioned"}}""", line]);
            var scanner = new UsageScanner([root]);
            var first = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            var again = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(first.ContentVersion, again.ContentVersion);
            File.AppendAllText(source, line.Replace("00:00:01", "00:00:02", StringComparison.Ordinal)
                .Replace("\"input_tokens\":100,\"cached_input_tokens\":0,\"output_tokens\":20},\"last", "\"input_tokens\":150,\"cached_input_tokens\":0,\"output_tokens\":30},\"last", StringComparison.Ordinal) + "\n");
            var appended = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.NotEqual(again.ContentVersion, appended.ContentVersion);
            Assert.NotEqual(appended.ContentVersion, (await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken)).ContentVersion);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task RepeatedRootsCannotHideRemovedFilesWhenCachedAndDiscoveredCountsMatch()
    {
        var root = CreateTemporaryDirectory();
        var cancel = TestContext.Current.CancellationToken;
        try
        {
            string first = Path.Combine(root, "a.jsonl"), second = Path.Combine(root, "b.jsonl");
            const string header = """{"type":"session_meta","payload":{"id":"fixture"}}""";
            await File.WriteAllTextAsync(first, header, cancel);
            await File.WriteAllTextAsync(second, header.Replace("fixture", "second", StringComparison.Ordinal), cancel);
            var scanner = new UsageScanner("codex", [root, root], new byte[32]);
            var before = await scanner.ScanAsync(WeekStart.Monday, cancel);
            Assert.Equal(2, before.Sessions.Count);

            File.Delete(second);
            scanner.InvalidateCachedSource(Path.Combine(root, "absent.jsonl"));
            var removed = await scanner.ScanAsync(WeekStart.Monday, cancel);
            Assert.Equal(before.Sessions[0].Id, Assert.Single(removed.Sessions).Id);
            Assert.NotEqual(before.ContentVersion, removed.ContentVersion);
            var same = await scanner.ScanAsync(WeekStart.Monday, cancel);
            Assert.Equal(removed.ContentVersion, same.ContentVersion);
        }
        finally { Directory.Delete(root, true); }
    }

    /// The normalizer turns an inconsistent delta into a valid one before the repository sees it. The
    /// repair still has to reach repaired_events through the real path, so the period stays partial
    /// once the log that showed it is gone.
    [Fact]
    public async Task ADeltaRepairedWhileParsingIsStoredAsRepaired()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            static string Line(string time, string total, string last) =>
                """{"type":"event_msg","timestamp":"2026-09-01T00:00:0""" + time + """Z","payload":{"type":"token_count","info":{"total_token_usage":"""
                + total + ""","last_token_usage":""" + last + "}}}";
            var source = Path.Combine(root, "session.jsonl");
            File.WriteAllLines(source, ["""{"type":"session_meta","payload":{"id":"repaired"}}""",
                Line("1", """{"input_tokens":100,"cached_input_tokens":20,"output_tokens":10}""", """{"input_tokens":100,"cached_input_tokens":20,"output_tokens":10}"""),
                // Cached input grew by 20 while input grew by 10: the delta (10,20,5) is inconsistent.
                Line("2", """{"input_tokens":110,"cached_input_tokens":40,"output_tokens":15}""", """{"input_tokens":10,"cached_input_tokens":20,"output_tokens":5}""")]);
            var scan = await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Contains(scan.Events, e => e.Repaired && e.Usage == new TokenUsage(10, 10, 5));
            var repository = new UsageRepository(Path.Combine(root, "usage.sqlite"));
            repository.Merge("codex", scan.Events);
            Assert.False(scan.Events[0].Repaired, "A repaired later delta does not damage an earlier exact row");
            Assert.Equal(1, repository.LastWriteRepairedEvents);

            File.Delete(source);
            var reopened = new UsageRepository(Path.Combine(root, "usage.sqlite"));
            Assert.True(reopened.HasRepairedEventsSince("codex", new DateTimeOffset(2026, 8, 31, 0, 0, 0, TimeSpan.Zero)));
        }
        finally { Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools(); Directory.Delete(root, true); }
    }

    [Fact]
    public async Task MissingRowsStillMarkTheFileWhenAnotherDeltaWasAlreadyRepaired()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            File.WriteAllLines(Path.Combine(root, "mixed.jsonl"), [
                TokenLine("2026-09-01T00:00:01Z", 1, 100, 20, 10),
                TokenLine("2026-09-01T00:00:02Z", 2, 110, 40, 15),
                """{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":-1}}}}"""]);
            var scan = await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(2, scan.Events.Count);
            Assert.All(scan.Events, e => Assert.True(e.Repaired));
            Assert.Equal(DataQuality.Partial, scan.Snapshot.Quality);
        }
        finally { Directory.Delete(root, true); }
    }

    /// Two copies of one session reach the same later counters from different earlier ones: one copy's
    /// delta is consistent, the other's had to be repaired. The event is marked repaired whichever copy
    /// is read first.
    [Theory]
    [InlineData("a-consistent.jsonl", "b-repaired.jsonl")]
    [InlineData("b-consistent.jsonl", "a-repaired.jsonl")]
    public async Task ARepairInEitherCopyMarksTheMergedEvent(string consistentName, string repairedName)
    {
        var root = CreateTemporaryDirectory();
        try
        {
            static string Line(string time, string total, string last) =>
                """{"type":"event_msg","timestamp":"2026-09-01T00:00:0""" + time + """Z","payload":{"type":"token_count","info":{"total_token_usage":"""
                + total + ""","last_token_usage":""" + last + "}}}";
            const string meta = """{"type":"session_meta","payload":{"id":"copied"}}""";
            const string later = """{"input_tokens":110,"cached_input_tokens":40,"output_tokens":15}""";
            const string laterLast = """{"input_tokens":10,"cached_input_tokens":10,"output_tokens":5}""";
            File.WriteAllLines(Path.Combine(root, consistentName), [meta,
                Line("1", """{"input_tokens":100,"cached_input_tokens":30,"output_tokens":10}""", """{"input_tokens":100,"cached_input_tokens":30,"output_tokens":10}"""),
                Line("2", later, laterLast)]);
            File.WriteAllLines(Path.Combine(root, repairedName), [meta,
                Line("1", """{"input_tokens":100,"cached_input_tokens":20,"output_tokens":10}""", """{"input_tokens":100,"cached_input_tokens":20,"output_tokens":10}"""),
                Line("2", later, laterLast)]);
            var scan = await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            var merged = Assert.Single(scan.Events, e => e.Usage == new TokenUsage(10, 10, 5));
            Assert.True(merged.Repaired);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task RepeatedSnapshotEnrichesCacheWriteWithoutAddingTokens()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "session.jsonl");
            var first = """{"type":"event_msg","timestamp":"2026-09-01T00:00:01Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20},"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}""";
            File.WriteAllLines(source, ["""{"type":"session_meta","payload":{"id":"enrichment","model":"gpt-5.6-sol"}}""", first]);
            var scanner = new UsageScanner([root]);
            var repository = new UsageRepository(Path.Combine(root, "usage.sqlite"));
            var initial = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            var saved = Assert.Single(repository.Merge("codex", initial.Events));
            Assert.Null(saved.Usage.CacheWriteInputTokens);
            File.Copy(source, Path.Combine(root, "a-archive.jsonl"));
            File.AppendAllText(source, first.Replace("00:00:01", "00:00:02", StringComparison.Ordinal)
                .Replace("\"output_tokens\":20", "\"output_tokens\":20,\"cache_write_input_tokens\":40", StringComparison.Ordinal) + "\n");
            // Cold discovery reads the archive first, so metadata must also
            // survive deduplication across copies, not just within one file.
            var after = await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            var updated = Assert.Single(repository.Merge("codex", after.Events));
            Assert.Equal(saved.EventKey, updated.EventKey);
            Assert.Equal(120, updated.Usage.TotalTokens);
            Assert.Equal(40, updated.Usage.CacheWriteInputTokens);
            Assert.Equal(0, UsageAnalytics.Estimate([updated]).ExcludedTokens);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task DuplicateEnrichmentPreservesFirstSeenOrderAndDistinctEvents()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var metadata = """{"type":"session_meta","payload":{"id":"ordered"}}""";
            var first = TokenLine("2026-09-01T00:00:01Z", 1, 100, 0, 20);
            File.WriteAllLines(Path.Combine(root, "a.jsonl"), [metadata, first]);
            File.WriteAllLines(Path.Combine(root, "b.jsonl"), [metadata,
                first.Replace("\"output_tokens\":20", "\"output_tokens\":20,\"cache_write_input_tokens\":40", StringComparison.Ordinal),
                TokenLineWithLast("2026-09-01T00:00:02Z", 150, 0, 30, 50, 0, 10, 2)]);
            var result = await new UsageScanner([root]).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(new long[] { 120, 60 }, result.Events.Select(x => x.Usage.TotalTokens));
            Assert.Equal(40, result.Events[0].Usage.CacheWriteInputTokens);
            Assert.Equal(2, result.Events.Select(x => x.EventKey).Distinct(StringComparer.Ordinal).Count());
            Assert.Equal(180, result.Snapshot.AllTime.TotalTokens);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("one\npartial", 99, "one", 1)]
    [InlineData("one\npartial", 6, "one", 1)]
    [InlineData("one\npartial", 4, "one", 0)]
    [InlineData("partial", 99, "", 1)]
    [InlineData("partial", 0, "", 0)]
    [InlineData("one\ntwo\n", 99, "one|two", 0)]
    public void BoundedReaderQuarantinesOnlyUnfinishedTail(string text, int budget, string complete, int quarantined)
    {
        using var stream = new MemoryStream(System.Text.Encoding.UTF8.GetBytes(text));
        var lines = BoundedLineReader.Read(stream, budget, TestContext.Current.CancellationToken).ToArray();
        Assert.Equal(complete, string.Join('|', lines.Where(x => !x.Oversized).Select(x => System.Text.Encoding.UTF8.GetString(x.Bytes!))));
        Assert.Equal(quarantined, lines.Count(x => x.Oversized));
        Assert.All(lines.Where(x => x.Oversized), line => Assert.Null(line.Bytes));
        Assert.Equal(Math.Min(budget, stream.Length), stream.Position);
    }
    [Theory]
    [InlineData(110, 15, 125)]
    [InlineData(100, 10, 110)]
    public async Task ScannerRepairsStayPartialAfterSourceDeletionReopenAndDuplicateMerge(long nextInput, long nextOutput, long total)
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "repaired.jsonl");
            File.WriteAllLines(source, ["""{"type":"session_meta","payload":{"id":"repaired"}}""",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 20, 10),
                TokenLine("2026-08-27T01:00:02Z", 2, nextInput, 40, nextOutput)]);
            File.Copy(source, Path.Combine(root, "copy.jsonl"));
            var scanner = new UsageScanner([root]);
            var scanned = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            Assert.Equal(DataQuality.Partial, scanned.Snapshot.Quality);
            var repaired = Assert.Single(scanned.Events, e => e.Repaired);
            Assert.Equal(new TokenUsage(nextInput - 100, nextInput - 100, nextOutput - 10), repaired.Usage);
            var path = Path.Combine(root, "usage.sqlite");
            var repository = new UsageRepository(path);
            repository.Merge("codex", scanned.Events);
            Assert.Equal(1, repository.LastWriteRepairedEvents);
            Assert.True(repository.HasRepairedEventsSince("codex", repaired.OccurredAt));
            repository.Merge("codex", scanned.Events.Select(e => e with { Repaired = false }));
            File.Delete(source); File.Delete(Path.Combine(root, "copy.jsonl"));
            var missing = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
            var retained = repository.Merge("codex", missing.Events);
            Assert.Equal(2, retained.Count);
            var reopened = new UsageRepository(path);
            Assert.True(reopened.HasRepairedEventsSince("codex", repaired.OccurredAt));
            var summary = UsageAggregation.Aggregate(retained, repaired.OccurredAt.AddMinutes(1), WeekStart.Monday,
                reopened.HasRepairedEventsSince("codex", repaired.OccurredAt));
            Assert.Equal(DataQuality.Partial, summary.Quality);
            Assert.Equal(total, summary.AllTime.TotalTokens);
            reopened.Rebuild("codex", scanned.Events);
            Assert.True(reopened.HasRepairedEventsSince("codex", repaired.OccurredAt));
            reopened.Rebuild("codex", scanned.Events.Select(e => e with { Repaired = false }));
            Assert.False(reopened.HasRepairedEventsSince("codex", repaired.OccurredAt));
            reopened.Clear("codex", repaired.OccurredAt.AddSeconds(-1));
            // The first id is cutoff-filtered and the second excluded, even with a later timestamp.
            Assert.Empty(reopened.Merge("codex", [scanned.Events[0], repaired with { OccurredAt = repaired.OccurredAt.AddDays(1) }]));
            Assert.False(reopened.HasRepairedEventsSince("codex", DateTimeOffset.MinValue));
        }
        finally { Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools(); Directory.Delete(root, true); }
    }

    [Fact]
    public async Task ExcludesInheritedReplayAndCountsFreshChildUsage()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var session = Path.Combine(root, "child.jsonl");
            await File.WriteAllLinesAsync(session,
            [
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"child\",\"parent_thread_id\":\"parent\",\"subagent_history_start_ordinal\":2}}",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20),
                TokenLine("2026-08-27T01:00:02Z", 2, 150, 90, 30),
                "{\"timestamp\":\"2026-08-27T01:00:03Z\",\"type\":\"event_msg\",\"ordinal\":3,\"payload\":{\"type\":\"task_started\",\"started_at\":1787792403}}",
                TokenLine("2026-08-27T01:00:04Z", 4, 180, 100, 40)
            ], cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner([root]);
            var result = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(30, 10, 10), result.Snapshot.AllTime);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task DeduplicatesAnArchivedSessionCopy()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var current = Path.Combine(root, "current.jsonl");
            var archived = Path.Combine(root, "archived.jsonl");
            var lines = new[]
            {
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"session-1\"}}",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20)
            };
            await File.WriteAllLinesAsync(current, lines, cancellationToken).ConfigureAwait(true);
            await File.WriteAllLinesAsync(archived, lines, cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner([root]);
            var result = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(100, 60, 20), result.Snapshot.AllTime);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task SeedsButDoesNotCountAnOrdinalFreeParentReplay()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var session = Path.Combine(root, "fork.jsonl");
            await File.WriteAllLinesAsync(session,
            [
                "{\"timestamp\":\"2026-08-27T00:00:10Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"child\",\"forked_from_id\":\"parent\"}}",
                "{\"timestamp\":\"2026-08-27T00:00:10Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"parent\"}}",
                "{\"timestamp\":\"2026-08-27T00:00:10.001Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"started_at\":1}}",
                TokenLineWithLast("2026-08-27T00:00:10.002Z", 5_000, 4_000, 500, 5_000, 4_000, 500),
                "{\"timestamp\":\"2026-08-27T00:00:10.100Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"started_at\":4000000000}}",
                TokenLineWithLast("2026-08-27T00:00:20Z", 5_100, 4_080, 520, 100, 80, 20)
            ], cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner([root]);
            var result = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(100, 80, 20), result.Snapshot.AllTime);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task RetriesAnIncompleteFinalLineAfterAppend()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var session = Path.Combine(root, "growing.jsonl");
            var metadata = "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"growing\"}}";
            var first = TokenLineWithLast("2026-08-27T01:00:01Z", 100, 60, 20, 100, 60, 20, 1);
            var second = TokenLineWithLast("2026-08-27T01:00:02Z", 150, 90, 30, 50, 30, 10, 2);
            await File.WriteAllTextAsync(session, $"{metadata}\n{first}\n{second}", cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner([root]);
            var beforeAppend = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);
            Assert.Equal(new TokenUsage(100, 60, 20), beforeAppend.Snapshot.AllTime);
            Assert.Equal(DataQuality.Partial, beforeAppend.Snapshot.Quality);

            await File.AppendAllTextAsync(session, "\n", cancellationToken).ConfigureAwait(true);
            var afterAppend = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);
            Assert.Equal(new TokenUsage(150, 90, 30), afterAppend.Snapshot.AllTime);
            Assert.Equal(DataQuality.Exact, afterAppend.Snapshot.Quality);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task InvalidatingTheCacheReprocessesASameStampRewrite()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var session = Path.Combine(root, "rewrite.jsonl");
            var metadata = "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"rewrite\"}}";
            var original = TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20);
            var replacement = TokenLine("2026-08-27T01:00:01Z", 1, 200, 60, 20);
            Assert.Equal(original.Length, replacement.Length);
            await File.WriteAllTextAsync(session, $"{metadata}\n{original}\n", cancellationToken).ConfigureAwait(true);
            var timestamp = File.GetLastWriteTimeUtc(session);

            var scanner = new UsageScanner([root]);
            var beforeRewrite = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);
            Assert.Equal(new TokenUsage(100, 60, 20), beforeRewrite.Snapshot.AllTime);

            await File.WriteAllTextAsync(session, $"{metadata}\n{replacement}\n", cancellationToken).ConfigureAwait(true);
            File.SetLastWriteTimeUtc(session, timestamp);
            scanner.InvalidateCachedSources();
            var afterRewrite = await scanner.ScanAsync(WeekStart.Monday, cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(200, 60, 20), afterRewrite.Snapshot.AllTime);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task UsesLocalCalendarBoundariesAndExcludesFutureEvents()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            DateTimeOffset LocalInstant(int day, int hour = 1, int second = 1) =>
                TimeZoneInfo.ConvertTimeToUtc(new DateTime(2026, 8, day, hour, 0, second, DateTimeKind.Unspecified), TimeZoneInfo.Local);
            string Stamp(int day) => LocalInstant(day).ToString("O", System.Globalization.CultureInfo.InvariantCulture);
            var now = LocalInstant(27, 12, 0);
            var session = Path.Combine(root, "periods.jsonl");
            await File.WriteAllLinesAsync(session,
            [
                JsonSerializer.Serialize(new { timestamp = LocalInstant(23, 1, 0), type = "session_meta", payload = new { id = "periods" } }),
                TokenLineWithLast(Stamp(23), 10, 5, 2, 10, 5, 2, 1),
                TokenLineWithLast(Stamp(24), 20, 10, 4, 10, 5, 2, 2),
                TokenLineWithLast(Stamp(27), 30, 15, 6, 10, 5, 2, 3),
                TokenLineWithLast(Stamp(28), 40, 20, 8, 10, 5, 2, 4)
            ], cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner([root]);
            var monday = await scanner.ScanAsync(WeekStart.Monday, now, cancellationToken).ConfigureAwait(true);
            var sunday = await scanner.ScanAsync(WeekStart.Sunday, now, cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(10, 5, 2), monday.Snapshot.Today);
            Assert.Equal(new TokenUsage(20, 10, 4), monday.Snapshot.Week);
            Assert.Equal(new TokenUsage(30, 15, 6), sunday.Snapshot.Week);
            Assert.Equal(new TokenUsage(30, 15, 6), monday.Snapshot.AllTime);
            Assert.Equal(
                LocalInstant(27),
                monday.Snapshot.UpdatedAt);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task DuplicateSourcesCannotBypassTheRawEventCacheLimit()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var first = Path.Combine(root, "a.jsonl");
            var duplicate = Path.Combine(root, "b.jsonl");
            var lines = new[]
            {
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"bounded-cache\"}}",
                TokenLineWithLast("2026-08-27T01:00:01Z", 100, 60, 20, 100, 60, 20, 1),
                TokenLineWithLast("2026-08-27T01:00:02Z", 150, 90, 30, 50, 30, 10, 2)
            };
            await File.WriteAllLinesAsync(first, lines, cancellationToken).ConfigureAwait(true);
            await File.WriteAllLinesAsync(duplicate, lines, cancellationToken).ConfigureAwait(true);

            var scanner = new UsageScanner(
                [root],
                maximumSourceCount: 10,
                maximumEventCount: 2,
                maximumEventsPerSource: 2,
                maximumSourceBytes: 2 * 1024 * 1024,
                maximumBytesPerScan: 8 * 1024 * 1024,
                maximumScanDuration: TimeSpan.FromSeconds(5));
            var result = await scanner.ScanAsync(
                WeekStart.Monday,
                new DateTimeOffset(2026, 8, 27, 12, 0, 0, TimeSpan.Zero),
                cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(150, 90, 30), result.Snapshot.AllTime);
            Assert.Equal(DataQuality.Partial, result.Snapshot.Quality);
            Assert.Equal("Local session data limit reached", result.StatusMessage);
            Assert.False(result.HasMoreWork);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task ScanByteBudgetContinuesWithoutReprocessingCachedSources()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var first = Path.Combine(root, "a.jsonl");
            var second = Path.Combine(root, "b.jsonl");
            var filler = new string('x', 600_000);
            await File.WriteAllLinesAsync(first,
            [
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"budget-a\"}}",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20),
                filler
            ], cancellationToken).ConfigureAwait(true);
            await File.WriteAllLinesAsync(second,
            [
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"budget-b\"}}",
                TokenLine("2026-08-27T01:00:02Z", 1, 200, 120, 40),
                filler
            ], cancellationToken).ConfigureAwait(true);

            var minimumSourceBudget = CodexJsonlParser.MaximumLineBytes + 1L;
            var scanner = new UsageScanner(
                [root],
                maximumSourceCount: 10,
                maximumEventCount: 10,
                maximumEventsPerSource: 10,
                maximumSourceBytes: minimumSourceBudget,
                maximumBytesPerScan: minimumSourceBudget,
                maximumScanDuration: TimeSpan.FromSeconds(5));
            var now = new DateTimeOffset(2026, 8, 27, 12, 0, 0, TimeSpan.Zero);

            var firstPass = await scanner.ScanAsync(
                WeekStart.Monday,
                now,
                cancellationToken).ConfigureAwait(true);
            Assert.True(firstPass.HasMoreWork);
            Assert.Equal(new TokenUsage(100, 60, 20), firstPass.Snapshot.AllTime);
            Assert.Equal("Importing local history…", firstPass.StatusMessage);

            var completed = await scanner.ScanAsync(
                WeekStart.Monday,
                now,
                cancellationToken).ConfigureAwait(true);
            Assert.False(completed.HasMoreWork);
            Assert.Equal(new TokenUsage(300, 180, 60), completed.Snapshot.AllTime);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    [Fact]
    public async Task TotalSourceByteLimitStopsBeforeUnboundedHistoryIsRead()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var root = CreateTemporaryDirectory();
        try
        {
            var first = Path.Combine(root, "a.jsonl");
            var second = Path.Combine(root, "b.jsonl");
            var filler = new string('x', 600_000);
            await File.WriteAllLinesAsync(first,
            [
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"total-budget-a\"}}",
                TokenLine("2026-08-27T01:00:01Z", 1, 100, 60, 20),
                filler
            ], cancellationToken).ConfigureAwait(true);
            await File.WriteAllLinesAsync(second,
            [
                "{\"timestamp\":\"2026-08-27T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"total-budget-b\"}}",
                TokenLine("2026-08-27T01:00:02Z", 1, 200, 120, 40),
                filler
            ], cancellationToken).ConfigureAwait(true);

            var minimumSourceBudget = CodexJsonlParser.MaximumLineBytes + 1L;
            var scanner = new UsageScanner(
                [root],
                maximumSourceCount: 10,
                maximumEventCount: 10,
                maximumEventsPerSource: 10,
                maximumSourceBytes: minimumSourceBudget,
                maximumBytesPerScan: 8 * 1024 * 1024,
                maximumScanDuration: TimeSpan.FromSeconds(5),
                maximumTotalSourceBytes: minimumSourceBudget);
            var result = await scanner.ScanAsync(
                WeekStart.Monday,
                new DateTimeOffset(2026, 8, 27, 12, 0, 0, TimeSpan.Zero),
                cancellationToken).ConfigureAwait(true);

            Assert.Equal(new TokenUsage(100, 60, 20), result.Snapshot.AllTime);
            Assert.Equal(DataQuality.Partial, result.Snapshot.Quality);
            Assert.Equal("Local session data limit reached", result.StatusMessage);
            Assert.False(result.HasMoreWork);
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    private static string CreateTemporaryDirectory()
    {
        var path = Path.Combine(Path.GetTempPath(), $"CodeRimTests-{Guid.NewGuid():N}");
        Directory.CreateDirectory(path);
        return path;
    }

    /// A file read only in part marks what it yielded; the mark is stored, so the period stays partial after
    /// the file is gone, and a range that does not hold those records is not made partial by them.
    [Fact]
    public async Task IncompleteHistoryStaysPartialAfterItsFileIsGoneAndOnlyInItsOwnRange()
    {
        var root = CreateTemporaryDirectory();
        try
        {
            var source = Path.Combine(root, "decreasing.jsonl");
            File.WriteAllLines(source, [
                "{\"timestamp\":\"2026-09-20T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"partial-file\"}}",
                TokenLineWithLast("2026-09-20T01:00:01Z", 100, 60, 20, 100, 60, 20, 1),
                TokenLineWithLast("2026-09-20T01:00:02Z", 80, 40, 10, 10, 5, 2, 2)]);
            var scan = await new UsageScanner("codex", [root]).ScanAsync(WeekStart.Monday,
                new DateTimeOffset(2026, 9, 20, 12, 0, 0, TimeSpan.Zero), CancellationToken.None).ConfigureAwait(true);
            Assert.Equal(DataQuality.Partial, scan.Snapshot.Quality);
            Assert.NotEmpty(scan.Events);
            Assert.All(scan.Events, e => Assert.True(e.Repaired, "the records of a file read in part are marked"));

            var repository = new UsageRepository(Path.Combine(root, "usage.sqlite"));
            repository.Merge("codex", scan.Events);
            File.Delete(source);
            var stored = repository.Read("codex");
            Assert.All(stored, e => Assert.True(e.Repaired));

            // Still September: the month holding the records is partial though no file says so any more.
            var september = UsageAggregation.Aggregate(stored, new DateTimeOffset(2026, 9, 25, 12, 0, 0, TimeSpan.Zero), WeekStart.Monday, partial: false);
            Assert.Equal(DataQuality.Partial, september.Quality);
            // October 12: the current week and month are exact, the 30-day range (from September 13) is partial,
            // the 7-day range is not.
            var now = new DateTimeOffset(2026, 10, 12, 12, 0, 0, TimeSpan.Zero);
            var october = UsageAggregation.Aggregate(stored, now, WeekStart.Monday, partial: false);
            Assert.Equal(DataQuality.Exact, october.Quality);
            var zone = TimeZoneInfo.Utc;
            var thirty = SettingsUsageAnalytics.Build(new AnalyticsSourceFrame(now, october, stored), AnalyticsRange.ThirtyDays, zone);
            Assert.Equal(DataQuality.Partial, thirty.Quality);
            var recent = stored.Select(e => e with { EventKey = "recent", OccurredAt = now.AddDays(-1), Repaired = false }).Take(1).ToArray();
            var seven = SettingsUsageAnalytics.Build(new AnalyticsSourceFrame(now, october, [.. stored, .. recent]), AnalyticsRange.SevenDays, zone);
            Assert.Equal(DataQuality.Exact, seven.Quality);
        }
        finally { Directory.Delete(root, true); }
    }

    private static string TokenLine(
        string timestamp,
        long ordinal,
        long input,
        long cached,
        long output) => TokenLineWithLast(
            timestamp,
            input,
            cached,
            output,
            input,
            cached,
            output,
            ordinal);

    private static string TokenLineWithLast(
        string timestamp,
        long input,
        long cached,
        long output,
        long lastInput,
        long lastCached,
        long lastOutput,
        long? ordinal = null) => JsonSerializer.Serialize(new
        {
            timestamp,
            type = "event_msg",
            ordinal,
            payload = new
            {
                type = "token_count",
                info = new
                {
                    total_token_usage = new
                    {
                        input_tokens = input,
                        cached_input_tokens = cached,
                        output_tokens = output
                    },
                    last_token_usage = new
                    {
                        input_tokens = lastInput,
                        cached_input_tokens = lastCached,
                        output_tokens = lastOutput
                    }
                }
            }
        });
}
