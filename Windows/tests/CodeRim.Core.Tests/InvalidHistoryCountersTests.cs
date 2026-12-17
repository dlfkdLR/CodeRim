using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using Microsoft.Data.Sqlite;

namespace CodeRim.Core.Tests;

public sealed class InvalidHistoryCountersTests : IDisposable
{
    private readonly string directory = Directory.CreateTempSubdirectory("coderim-history-counts-").FullName;
    private string Database => Path.Combine(directory, "usage.sqlite");
    private static readonly DateTimeOffset Now = DateTimeOffset.UnixEpoch.AddDays(20_000);
    private static readonly UsageEvent Past = new("past", Now.AddDays(-45), new(15, 5, 5, 5));
    private static readonly UsageEvent Today = new("today", Now, new(100, 10, 100, 10));

    private long Execute(string sql)
    {
        using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = Database, Pooling = false }.ToString());
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = sql;
        return Assert.IsType<long>(command.ExecuteScalar());
    }

    [Theory]
    [InlineData("output", 0)]
    [InlineData("output", 16)]
    [InlineData("input", 0)]
    [InlineData("cached", 16)]
    [InlineData("written", 16)]
    public void DamagedHistoryCannotReduceTotalsOrCommitAnUnrelatedImport(string column, int preceding)
    {
        var repo = new UsageRepository(Database);
        // Row 17 takes the optional native reader in a linked build.
        var earlier = Enumerable.Range(0, preceding).Select(i =>
            new UsageEvent($"earlier-{i}", Past.OccurredAt.AddDays(-1), new(1, 0, 0)));
        repo.MergeForAggregation("codex", [.. earlier, Past, Today]);
        repo.MergeForAggregation("claude", [Past with { Provider = "claude" }]);
        Assert.Equal(-5, Execute($"UPDATE events SET {column}=-5 WHERE provider='codex' AND id='past' RETURNING {column}"));

        var restored = new UsageRepository(Database);
        Assert.Throws<InvalidDataException>(() => restored.ReadForAggregation("codex"));
        Assert.Throws<InvalidDataException>(() => restored.MergeForAggregation("codex", [Today with { EventKey = "new" }]));
        Assert.Equal(0, Execute("SELECT COUNT(*) FROM events WHERE id='new'"));
        Assert.Equal(-5, Execute($"SELECT {column} FROM events WHERE provider='codex' AND id='past'"));
        Assert.Equal(Past.Usage, Assert.Single(restored.ReadForAggregation("claude")).Usage);

        // The ordinary same-key upsert already replaces these smaller counters.
        var recovered = restored.MergeForAggregation("codex", [Past]);
        Assert.Equal(Past.Usage, Assert.Single(recovered, item => item.EventKey == Past.EventKey).Usage);
        Assert.Equal(0, restored.LastWriteRepairedEvents);
        var result = UsageAggregation.Aggregate(recovered, Now, WeekStart.Monday, false, TimeZoneInfo.Utc);
        Assert.Equal(100, result.Today.OutputTokens);
        Assert.Equal(105, result.AllTime.OutputTokens);
        Assert.Equal(DataQuality.Exact, result.Quality);
    }

    [Theory]
    [InlineData(0, "cached=1, written=NULL")]
    [InlineData(15, "cached=1, written=NULL")]
    [InlineData(15, "cached=0, written=1")]
    public void NormalImportRepairsAnUnrepresentableStoredInputSplit(int preceding, string split)
    {
        var repo = new UsageRepository(Database);
        repo.MergeForAggregation("codex", [Past, Today]);
        Assert.Equal(long.MaxValue, Execute($"UPDATE events SET input=9223372036854775807, {split} WHERE id='past' RETURNING input"));
        Assert.Throws<InvalidDataException>(() => repo.ReadForAggregation("codex"));

        // A 16-event array also exercises the optional native writer in a linked build.
        UsageEvent[] scan = [.. Enumerable.Range(0, preceding).Select(i => Today with { EventKey = $"other-{i}" }), Past];
        var recovered = repo.MergeForAggregation("codex", scan);
        Assert.Equal(1, repo.LastWriteRepairedEvents);
        Assert.Equal(Past.Usage, Assert.Single(recovered, item => item.Repaired).Usage);
        var restored = new UsageRepository(Database);
        var again = restored.MergeForAggregation("codex", [Past]);
        Assert.Equal(0, restored.LastWriteRepairedEvents);
        Assert.Equal(Past.EventKey, Assert.Single(again, item => item.Repaired).EventKey);
        var result = UsageAggregation.Aggregate(again, Now, WeekStart.Monday, false, TimeZoneInfo.Utc);
        Assert.Equal(DataQuality.Exact, result.Quality);
        Assert.True(result.HistoryRepaired);
        Assert.Equal("partial", CompanionFile.Local(result, Now).ForPeriod("all-time").State);
    }

    [Fact]
    public void LargestRepresentableSplitDoesNotTriggerRepair()
    {
        var repo = new UsageRepository(Database);
        var largest = Past with { Usage = new(long.MaxValue, 1, 5, 1) };
        repo.MergeForAggregation("codex", [largest]);
        Assert.Equal(largest.Usage, Assert.Single(repo.MergeForAggregation("codex", [Past])).Usage);
        Assert.Equal(0, repo.LastWriteRepairedEvents);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void DamageAfterWriteRollsBackSnapshotButRemainsReadableForRecovery(bool rebuild)
    {
        var repo = new UsageRepository(Database);
        repo.MergeForAggregation("codex", [Past with { Repaired = true }, Today]);
        Assert.Equal(1, repo.LastWriteRepairedEvents);
        Assert.Equal(1, Execute("""
            CREATE TRIGGER redamage AFTER INSERT ON repaired_events WHEN NEW.id='new' BEGIN
              UPDATE events SET cached=-3 WHERE provider=NEW.provider AND id=NEW.id;
            END;
            SELECT COUNT(*) FROM repaired_events;
            """));
        UsageEvent[] scan = [Today with { EventKey = "new", Repaired = true }, Today with { EventKey = "another", Repaired = true }];

        Assert.Throws<InvalidDataException>(() => rebuild
            ? repo.RebuildForAggregation("codex", scan)
            : repo.MergeForAggregation("codex", scan));
        Assert.Equal(1, repo.LastWriteRepairedEvents);
        Assert.Equal(1, Execute("SELECT COUNT(*) FROM repaired_events"));
        var restored = new UsageRepository(Database);
        var previous = restored.ReadForAggregation("codex");
        Assert.Equal([Past.EventKey, Today.EventKey], previous.Select(item => item.EventKey));
        Assert.Equal(Past.EventKey, Assert.Single(previous, item => item.Repaired).EventKey);

        // A recovery tool can still round-trip the damaged row and its repair mark.
        var raw = rebuild ? restored.Rebuild("codex", scan) : restored.Merge("codex", scan);
        var damaged = Assert.Single(raw, item => item.EventKey == "new");
        Assert.Equal(-3, damaged.Usage.CachedInputTokens);
        Assert.True(damaged.Repaired);
        Assert.Equal(2, restored.LastWriteRepairedEvents);
        Assert.Equal(damaged, Assert.Single(restored.Read("codex"), item => item.EventKey == "new"));
        Assert.Throws<InvalidDataException>(() => restored.ReadForAggregation("codex"));
    }

    [Theory]
    [InlineData(0)]
    [InlineData(15)]
    public void ClaudeOverflowCannotReplaceValidHistoryWithASmallerSplit(int preceding)
    {
        var repo = new UsageRepository(Database);
        var largest = Past with { Provider = "claude", Usage = new(long.MaxValue, long.MaxValue - 2, 1, 2) };
        repo.MergeForAggregation("claude", [largest]);
        var next = largest with { Usage = new(108, 12, 3) };
        UsageEvent[] scan = [.. Enumerable.Range(0, preceding).Select(i =>
            Today with { Provider = "claude", EventKey = $"other-{i}" }), next];

        Assert.Throws<InvalidDataException>(() => repo.MergeForAggregation("claude", scan));
        var restored = new UsageRepository(Database);
        Assert.Equal(largest.Usage, Assert.Single(restored.ReadForAggregation("claude")).Usage);
        Assert.Equal(0, Execute("SELECT COUNT(*) FROM repaired_events"));

        // The legacy storage path keeps the maxima and does not invent a repair mark.
        var raw = restored.Merge("claude", scan);
        Assert.False(Assert.Single(raw, item => item.EventKey == largest.EventKey).Usage.IsValid);
        Assert.Equal(0, restored.LastWriteRepairedEvents);
        Assert.Throws<InvalidDataException>(() => restored.ReadForAggregation("claude"));
        Assert.Equal(largest.Usage, Assert.Single(restored.RebuildForAggregation("claude", [largest])).Usage);
    }

    public void Dispose() => Directory.Delete(directory, true);
}
