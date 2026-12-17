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
        repo.Merge("codex", [.. earlier, Past, Today]);
        repo.Merge("claude", [Past with { Provider = "claude" }]);
        Assert.Equal(-5, Execute($"UPDATE events SET {column}=-5 WHERE provider='codex' AND id='past' RETURNING {column}"));

        var restored = new UsageRepository(Database);
        Assert.Throws<InvalidDataException>(() => restored.Read("codex"));
        Assert.Throws<InvalidDataException>(() => restored.Merge("codex", [Today with { EventKey = "new" }]));
        Assert.Equal(0, Execute("SELECT COUNT(*) FROM events WHERE id='new'"));
        Assert.Equal(-5, Execute($"SELECT {column} FROM events WHERE provider='codex' AND id='past'"));
        Assert.Equal(Past.Usage, Assert.Single(restored.Read("claude")).Usage);

        // The ordinary same-key upsert already replaces these smaller counters.
        var recovered = restored.Merge("codex", [Past]);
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
        repo.Merge("codex", [Past, Today]);
        Assert.Equal(long.MaxValue, Execute($"UPDATE events SET input=9223372036854775807, {split} WHERE id='past' RETURNING input"));
        Assert.Throws<InvalidDataException>(() => repo.Read("codex"));

        // A 16-event array also exercises the optional native writer in a linked build.
        UsageEvent[] scan = [.. Enumerable.Range(0, preceding).Select(i => Today with { EventKey = $"other-{i}" }), Past];
        var recovered = repo.Merge("codex", scan);
        Assert.Equal(1, repo.LastWriteRepairedEvents);
        Assert.Equal(Past.Usage, Assert.Single(recovered, item => item.Repaired).Usage);
        var restored = new UsageRepository(Database);
        var again = restored.Merge("codex", [Past]);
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
        repo.Merge("codex", [largest]);
        Assert.Equal(largest.Usage, Assert.Single(repo.Merge("codex", [Past])).Usage);
        Assert.Equal(0, repo.LastWriteRepairedEvents);
    }

    public void Dispose() => Directory.Delete(directory, true);
}
