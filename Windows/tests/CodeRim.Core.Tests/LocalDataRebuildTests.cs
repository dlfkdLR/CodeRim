using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Tests;

public sealed class LocalDataRebuildTests : IDisposable
{
    private readonly string directory = Path.Combine(Path.GetTempPath(), "coderim-rebuild-" + Guid.NewGuid().ToString("N"));
    private readonly UsageRepository repository;
    private static readonly DateTimeOffset Time = DateTimeOffset.Parse("2026-09-01T00:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
    public LocalDataRebuildTests() { Directory.CreateDirectory(directory); repository = new UsageRepository(Path.Combine(directory, "usage.sqlite")); }
    private static UsageEvent Event(string id, long input = 100, string provider = "codex", int minute = 0)
        => new(id, Time.AddMinutes(minute), new(input, 0, 10, 0), "gpt-6-astra", "project", "session", provider);
    [Fact]
    public void FailedCompanionWriteRollsBackClearAndAllowsRetry()
    {
        SessionDetails[] sessions = [new("session", null, [new("image", Time, 1)])];
        repository.Merge("codex", [Event("existing")], sessions);
        repository.Merge("claude", [Event("other", provider: "claude")]);
        Assert.Throws<IOException>(() => repository.Clear("codex", Time.AddMinutes(5),
            () => throw new IOException("Snapshot unavailable.")));

        var reopened = new UsageRepository(Path.Combine(directory, "usage.sqlite"));
        Assert.Equal("existing", Assert.Single(reopened.Read("codex")).EventKey);
        Assert.Equal("image", Assert.Single(Assert.Single(reopened.ReadSessionDetails("codex")).Attachments).Id);
        // Rebuilding would filter both new and previously seen keys if the cutoff
        // or the exclusion rows survived the failed clear.
        Assert.Equal(2, reopened.Rebuild("codex", [Event("existing"), Event("new", minute: 2)], sessions).Count);
        Assert.Single(Assert.Single(reopened.ReadSessionDetails("codex")).Attachments);
        var publications = 0;
        reopened.Clear("codex", Time.AddMinutes(5), () => publications++);
        Assert.Equal(1, publications);
        Assert.Empty(reopened.Read("codex"));
        Assert.Empty(reopened.ReadSessionDetails("codex"));
        Assert.Equal("other", Assert.Single(reopened.Read("claude")).EventKey);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void RepeatedClearAfterClockRollbackKeepsTheLatestCutoffOnRestart(bool rebuild)
    {
        repository.Merge("claude", [Event("other", provider: "claude")]);
        foreach (var minute in new[] { 2, 10, 3 })
            repository.Clear("codex", Time.AddMinutes(minute));

        var restored = new UsageRepository(Path.Combine(directory, "usage.sqlite"));
        UsageEvent[] events = [Event("before", minute: 9), Event("at", minute: 10), Event("after", minute: 11)];
        SessionDetails[] sessions = [new("session", null, [
            new("before-image", Time.AddMinutes(9), 1), new("at-image", Time.AddMinutes(10), 1),
            new("after-image", Time.AddMinutes(11), 1)])];
        var result = rebuild ? restored.Rebuild("codex", events, sessions) : restored.Merge("codex", events, sessions);
        Assert.Equal("after", Assert.Single(result).EventKey);
        Assert.Equal("after-image", Assert.Single(Assert.Single(restored.ReadSessionDetails("codex")).Attachments).Id);
        Assert.Equal("other", Assert.Single(restored.Read("claude")).EventKey);
    }

    private void RestoreCutoff(object value)
    {
        using var connection = new Microsoft.Data.Sqlite.SqliteConnection("Data Source=" + Path.Combine(directory, "usage.sqlite") + ";Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "INSERT INTO cutoffs(provider,time) VALUES('codex',$time)";
        command.Parameters.AddWithValue("$time", value);
        command.ExecuteNonQuery();
    }

    [Theory]
    [InlineData("2026-09-02T00:00:00Z")]
    [InlineData(new byte[] { 0x31, 0x32 })]
    [InlineData(1900000000000.5)]
    [InlineData(253402300800000L)]
    public void ExplicitClearRecoversInvalidCutoffForEventsAndAttachments(object stored)
    {
        RestoreCutoff(stored);
        var path = Path.Combine(directory, "usage.sqlite");
        new UsageRepository(path).Clear("codex", Time);

        var restored = new UsageRepository(path);
        var after = Time.AddMilliseconds(1);
        var events = restored.Merge("codex", [Event("at"), Event("after") with { OccurredAt = after }],
            [new("session", null, [new("at-image", Time, 1), new("after-image", after, 1)])]);
        Assert.Equal("after", Assert.Single(events).EventKey);
        Assert.Equal("after-image", Assert.Single(Assert.Single(restored.ReadSessionDetails("codex")).Attachments).Id);
    }

    [Theory]
    [InlineData("2026-09-02T00:00:00Z")]
    [InlineData(new byte[] { 0x31, 0x32 })]
    [InlineData(1900000000000.5)]
    [InlineData(-62135596800001L)]
    [InlineData(253402300800000L)]
    public void DamagedCutoffBlocksRefreshAndRebuildWithoutLosingStoredHistory(object stored)
    {
        repository.Merge("codex", [Event("kept") with { Repaired = true }],
            [new("session", null, [new("kept-image", Time, 1)])]);
        RestoreCutoff(stored);
        var restored = new UsageRepository(Path.Combine(directory, "usage.sqlite"));

        Assert.Throws<InvalidDataException>(() => restored.EnsureHistoryReadable("codex"));
        Assert.Throws<InvalidDataException>(() => restored.Merge("codex", [Event("new")]));
        Assert.Throws<InvalidDataException>(() => restored.Rebuild("codex", [Event("replacement")]));
        Assert.Equal("kept", Assert.Single(restored.Read("codex")).EventKey);
        Assert.True(restored.HasRepairedEventsSince("codex", Time));
        Assert.Equal("kept-image", Assert.Single(Assert.Single(restored.ReadSessionDetails("codex")).Attachments).Id);
        Assert.Single(restored.Merge("claude", [Event("other", provider: "claude")]));
    }

    [Theory]
    [InlineData("-62135596800000", -62135596800000L)]
    [InlineData("1.900000000001e12", 1900000000001L)]
    [InlineData("253402300799999.0", 253402300799999L)]
    public void ClearHonorsValidIntegerAffinityCutoffsThroughTheFullUnixMillisecondRange(string stored, long expected)
    {
        RestoreCutoff(stored);
        repository.Clear("codex", DateTimeOffset.MinValue);
        using var connection = new Microsoft.Data.Sqlite.SqliteConnection("Data Source=" + Path.Combine(directory, "usage.sqlite") + ";Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT time FROM cutoffs WHERE provider='codex'";
        Assert.Equal(expected, Assert.IsType<long>(command.ExecuteScalar()));
    }

    [Theory]
    [InlineData("clear")]
    [InlineData("merge")]
    [InlineData("rebuild")]
    [InlineData("cache")]
    public void AnOpenRepositoryDetectsANewerHistoryBeforeWritingOrReusingACache(string operation)
    {
        repository.Merge("codex", [Event("kept")], [new("session", null, [new("image", Time, 1)])]);
        var path = Path.Combine(directory, "usage.sqlite");
        using (var connection = new Microsoft.Data.Sqlite.SqliteConnection("Data Source=" + path + ";Pooling=False"))
        {
            connection.Open();
            using var command = connection.CreateCommand();
            command.CommandText = "PRAGMA user_version = " + (UsageRepository.SchemaVersion + 1);
            command.ExecuteNonQuery();
        }

        Assert.Throws<InvalidDataException>(() =>
        {
            switch (operation)
            {
                case "clear": repository.Clear("codex", Time); break;
                case "merge": repository.Merge("codex", [Event("new")]); break;
                case "rebuild": repository.Rebuild("codex", [Event("new")]); break;
                case "cache": repository.EnsureHistoryReadable("codex"); break;
                default: throw new ArgumentOutOfRangeException(nameof(operation));
            }
        });
        var restored = new UsageRepository(path);
        Assert.True(restored.IsNewerSchema);
        Assert.Equal("kept", Assert.Single(restored.Read("codex")).EventKey);
        Assert.Equal("image", Assert.Single(Assert.Single(restored.ReadSessionDetails("codex")).Attachments).Id);
    }

    [Fact]
    public void RebuildReplacesInflatedDerivedCountersAndOldLinksWithoutTouchingOtherProvider()
    {
        repository.Merge("codex", [Event("same", 900), Event("removed")], [new("old-session", null, [new("image", Time, 2)])]);
        repository.Merge("claude", [Event("claude", provider: "claude")]);
        var result = repository.Rebuild("codex", [Event("same", 120)], [new("session", "parent", [new("new-image", Time, 1)])]);
        Assert.Equal(120, Assert.Single(result).Usage.InputTokens);
        var details = Assert.Single(repository.ReadSessionDetails("codex")); Assert.Equal("parent", details.ParentId);
        Assert.Equal("new-image", Assert.Single(details.Attachments).Id);
        Assert.Single(repository.Read("claude"));
    }
    [Fact]
    public void RebuildPreservesClearCutoffAndExplicitEventExclusions()
    {
        repository.Merge("codex", [Event("excluded")], [new("session", null, [new("excluded-image", Time, 1)])]);
        repository.Clear("codex", Time.AddMinutes(1));
        var rebuilt = repository.Rebuild("codex", [Event("excluded", minute: 2), Event("pre-cutoff"), Event("new", minute: 3)],
            [new("session", null, [new("excluded-image", Time.AddMinutes(3), 1), new("old-image", Time, 1), new("new-image", Time.AddMinutes(3), 2)])]);
        Assert.Equal("new", Assert.Single(rebuilt).EventKey);
        Assert.Equal("new-image", Assert.Single(Assert.Single(repository.ReadSessionDetails("codex")).Attachments).Id);
    }
    [Fact]
    public void FailedEnumerationRollsBackDeletedRowsAndPartialWrites()
    {
        repository.Merge("codex", [Event("original")], [new("original-session", null, [])]);
        static IEnumerable<UsageEvent> Broken()
        {
            yield return Event("replacement");
            throw new IOException("fixture read failure");
        }
        Assert.Throws<IOException>(() => repository.Rebuild("codex", Broken()));
        Assert.Equal("original", Assert.Single(repository.Read("codex")).EventKey);
        Assert.Equal("original-session", Assert.Single(repository.ReadSessionDetails("codex")).Id);
    }
    [Fact]
    public void StatisticsUseProviderRowsAndPersistAcrossRestart()
    {
        repository.Merge("codex", [Event("first"), Event("last", minute: 2)]);
        repository.Merge("claude", [Event("unrelated", provider: "claude", minute: 100)]);
        var restored = new UsageRepository(Path.Combine(directory, "usage.sqlite")).Statistics("codex");
        Assert.Equal(2, restored.RecordCount); Assert.True(restored.DatabaseBytes > 0);
        Assert.Equal(Time, restored.OldestRecord); Assert.Equal(Time.AddMinutes(2), restored.NewestRecord);
        repository.Clear("codex", Time.AddMinutes(3));
        var empty = repository.Statistics("codex"); Assert.Equal(0, empty.RecordCount); Assert.Null(empty.OldestRecord); Assert.Null(empty.NewestRecord);
    }
    [Fact]
    public async Task RebuildScannerRejectsRedirectedRootWithoutReplacingItsData()
    {
        var source = Path.Combine(directory, "source"); var redirected = Path.Combine(directory, "redirected"); Directory.CreateDirectory(source);
        if (OperatingSystem.IsWindows()) InstallTransactionTests.CreateJunction(redirected, source);
        else Directory.CreateSymbolicLink(redirected, source);
        try
        {
            Assert.True((File.GetAttributes(redirected) & FileAttributes.ReparsePoint) != 0);
            var scanner = new UsageScanner("codex", [redirected], requireCompleteSources: true);
            await Assert.ThrowsAsync<IOException>(() => scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken));
        }
        finally { Directory.Delete(redirected); }
    }
    [Theory]
    [InlineData("codex", "malformed fixture line")]
    [InlineData("codex", "{}")]
    [InlineData("codex", "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"}}")]
    [InlineData("claude", "malformed fixture line")]
    [InlineData("claude", "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":1}}}")]
    public async Task StrictRebuildMarksIgnoredCorruptionAsPartial(string provider, string line)
    {
        File.WriteAllText(Path.Combine(directory, "session.jsonl"), line + "\n");
        var scanner = new UsageScanner(provider, [directory], requireCompleteSources: true);
        var scan = await scanner.ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
        Assert.Equal(1, scan.SourceCount); Assert.Equal(DataQuality.Partial, scan.Snapshot.Quality);
    }
    [Theory]
    [InlineData("codex")]
    [InlineData("claude")]
    public async Task StrictRebuildAllowsWhitespaceAndOrdinaryNonusageMessages(string provider)
    {
        var usage = provider == "codex" ? """
            {"type":"event_msg","timestamp":"2026-09-01T00:00:01Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20},"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}
            """ : """
            {"type":"assistant","sessionId":"fixture","timestamp":"2026-09-01T00:00:01Z","message":{"id":"fixture-message","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":100,"output_tokens":20}}}
            """;
        File.WriteAllText(Path.Combine(directory, "session.jsonl"), "\n \t\r\n{\"type\":\"user\"}\n" + usage + "\n");
        var scan = await new UsageScanner(provider, [directory], requireCompleteSources: true).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
        Assert.Equal(DataQuality.Exact, scan.Snapshot.Quality); Assert.Equal(120, Assert.Single(scan.Events).Usage.TotalTokens);
    }
    [Theory]
    [InlineData("codex", "")]
    [InlineData("codex", "\n \t\r\n")]
    [InlineData("claude", "")]
    public async Task EmptyFileMakesMixedSourceInventoryIncomplete(string provider, string empty)
    {
        var good = provider == "codex" ? """
            {"type":"event_msg","timestamp":"2026-09-01T00:00:01Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20},"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}
            """ : """
            {"type":"assistant","sessionId":"fixture","timestamp":"2026-09-01T00:00:01Z","message":{"id":"fixture-message","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":100,"output_tokens":20}}}
            """;
        File.WriteAllText(Path.Combine(directory, "good.jsonl"), good + "\n");
        File.WriteAllText(Path.Combine(directory, "empty.jsonl"), empty);
        var scan = await new UsageScanner(provider, [directory], requireCompleteSources: true).ScanAsync(WeekStart.Monday, TestContext.Current.CancellationToken);
        Assert.Equal(2, scan.SourceCount); Assert.Single(scan.Events); Assert.Equal(DataQuality.Partial, scan.Snapshot.Quality);
    }
    public void Dispose() => Directory.Delete(directory, true);
}
