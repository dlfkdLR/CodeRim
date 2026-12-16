using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using Microsoft.Data.Sqlite;

namespace CodeRim.Core.Tests;

public sealed class InvalidHistoryDateTests : IDisposable
{
    private readonly string directory = Directory.CreateTempSubdirectory("coderim-history-date-").FullName;
    private static readonly DateTimeOffset Time = DateTimeOffset.UnixEpoch.AddDays(20_000);
    private string Database => Path.Combine(directory, "usage.sqlite");
    private static UsageEvent Row(string id) => new(id, Time, new(17, 0, 2), SessionId: "s");

    private long Execute(string sql, long value)
    {
        using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = Database, Pooling = false }.ToString());
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = sql;
        command.Parameters.AddWithValue("$time", value);
        return Assert.IsType<long>(command.ExecuteScalar());
    }

    [Theory]
    [InlineData("events", "time", 253402300800000L)]
    [InlineData("events", "time", -62135596800001L)]
    [InlineData("attachments", "time", 253402300800000L)]
    [InlineData("session_metadata", "started", -62135596800001L)]
    [InlineData("session_metadata", "projectTime", 253402300800000L)]
    public void RejectsInvalidStoredDatesUntilRecoveredWithoutChangingRows(string table, string column, long invalid)
    {
        var repo = new UsageRepository(Database);
        var schema = Execute("PRAGMA schema_version", 0);
        repo.Merge("claude", [Row("other") with { Provider = "claude" }]);
        repo.Merge("codex", [Row("kept")], [new("s", null, [new("image", Time, 1)])
            { StartedAt = Time, ProjectName = "Project", ProjectObservedAt = Time }]);
        Assert.Equal(schema, Execute("PRAGMA schema_version", 0));
        var update = $"UPDATE {table} SET {column}=$time WHERE provider='codex' RETURNING {column}";
        Assert.Equal(invalid, Execute(update, invalid));
        var restored = new UsageRepository(Database);
        // All three readers must preserve the released platform exception and message.
        void AssertDateError(Action read)
        {
            var expected = Assert.Throws<ArgumentOutOfRangeException>(() => DateTimeOffset.FromUnixTimeMilliseconds(invalid));
            var actual = Assert.Throws<ArgumentOutOfRangeException>(read);
            Assert.Equal(expected.ParamName, actual.ParamName);
            Assert.Equal(expected.Message, actual.Message);
        }
        if (table == "events")
        {
            AssertDateError(() => restored.Read("codex"));
            AssertDateError(() => restored.Statistics("codex"));
        }
        else AssertDateError(() => restored.ReadSessionDetails("codex"));
        AssertDateError(() => restored.EnsureHistoryReadable("codex"));
        AssertDateError(() => restored.Merge("codex", [Row("kept"), Row("other")]));
        AssertDateError(() => restored.Rebuild("codex", [Row("other")]));
        Assert.Equal(invalid, Execute($"SELECT {column} FROM {table} WHERE provider='codex'", 0));
        Assert.Equal(1L, Execute("SELECT COUNT(*) FROM events WHERE provider='codex'", 0));
        restored.EnsureHistoryReadable("claude");
        Assert.Equal("other", Assert.Single(restored.Merge("claude", [])).EventKey);

        Assert.Equal(Time.ToUnixTimeMilliseconds(), Execute(update, Time.ToUnixTimeMilliseconds()));
        restored.EnsureHistoryReadable("codex");
        Assert.Equal("kept", Assert.Single(restored.Read("codex")).EventKey);
        Assert.Equal("image", Assert.Single(Assert.Single(restored.ReadSessionDetails("codex")).Attachments).Id);
        Assert.Equal(2, restored.Merge("codex", [Row("added")]).Count);
        Assert.Equal(schema, Execute("PRAGMA schema_version", 0));
    }

    [Fact]
    public void ExplicitClearStillWorksAndValidMaximumRemainsARepresentableFutureDate()
    {
        var repo = new UsageRepository(Database);
        repo.Merge("codex", [Row("kept"), Row("future") with { OccurredAt = DateTimeOffset.MaxValue }]);
        repo.EnsureHistoryReadable("codex");
        Assert.Equal(2, repo.Read("codex").Count);
        Assert.Equal(19, UsageAggregation.Aggregate(repo.Read("codex"), Time, WeekStart.Monday, false).AllTime.TotalTokens);
        Assert.Equal(long.MaxValue, Execute("UPDATE events SET time=$time WHERE id='future' RETURNING time", long.MaxValue));
        repo.Clear("codex", Time);
        Assert.Empty(repo.Read("codex"));
        Assert.Equal("after", Assert.Single(repo.Merge("codex", [Row("kept") with { OccurredAt = Time.AddMilliseconds(1) },
            Row("after") with { OccurredAt = Time.AddMilliseconds(1) }])).EventKey);
    }

    public void Dispose() => Directory.Delete(directory, true);
}
