using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Tests;

public sealed class UsagePeriodContractTests
{
    public static IEnumerable<object[]> Cases()
    {
        using var resource = typeof(UsagePeriodContractTests).Assembly.GetManifestResourceStream("usage-periods-v1.json")!;
        using var document = JsonDocument.Parse(resource);
        Assert.NotEmpty(document.RootElement.EnumerateArray());
        foreach (var item in document.RootElement.EnumerateArray())
            yield return [item.GetProperty("name").GetString()!, item.GetRawText()];
    }

    [Theory]
    [MemberData(nameof(Cases))]
    public void PreservesPeriodsAndPersistedRepairEvidence(string name, string json)
    {
        var fixture = JsonSerializer.Deserialize<Fixture>(json, JsonSerializerOptions.Web)!;
        Assert.Equal(name, fixture.Name);
        var root = Directory.CreateTempSubdirectory("coderim-period-contract-").FullName;
        try
        {
            var path = Path.Combine(root, "usage.sqlite");
            var events = fixture.Events.Select((row, index) => new UsageEvent(index.ToString(System.Globalization.CultureInfo.InvariantCulture),
                DateTimeOffset.FromUnixTimeSeconds(row.At), new TokenUsage(row.Tokens, 0, 0, 0)) { Repaired = row.Repaired }).ToArray();
            new UsageRepository(path).Merge("codex", events);
            var reopened = new UsageRepository(path);
            var saved = reopened.Read("codex");
            var snapshot = UsageAggregation.Aggregate(saved, DateTimeOffset.FromUnixTimeSeconds(fixture.Now),
                Enum.Parse<WeekStart>(fixture.WeekStart, ignoreCase: true), false,
                TimeZoneInfo.FindSystemTimeZoneById(fixture.TimeZone));
            long[] totals = [snapshot.Today.TotalTokens, snapshot.Week.TotalTokens,
                snapshot.Month.TotalTokens, snapshot.AllTime.TotalTokens];
            Assert.Equal(fixture.Expected.Totals, totals);
            Assert.Equal(fixture.Expected.UpdatedAt, snapshot.UpdatedAt?.ToUnixTimeSeconds());
            Assert.Equal(Enum.Parse<DataQuality>(fixture.Expected.Quality, ignoreCase: true), snapshot.Quality);
            Assert.Equal(fixture.Expected.HasRepairEvidence, reopened.HasRepairedEventsSince("codex", DateTimeOffset.UnixEpoch));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void StoredRepairsFollowThePublishedPeriodAndNotTheTimeOfTheRead()
    {
        var root = Directory.CreateTempSubdirectory("coderim-repair-period-").FullName;
        try
        {
            var repo = new UsageRepository(Path.Combine(root, "usage.sqlite"));
            var through = new DateTimeOffset(2026, 7, 1, 0, 0, 0, TimeSpan.Zero);
            UsageEvent[] rows = [
                new("previous-month", through.AddDays(-21), new(50, 0, 0)) { Repaired = true },
                new("this-week", through.AddDays(-1), new(100, 0, 0)),
                new("future", through.AddMilliseconds(1), new(10, 0, 0)) { Repaired = true }
            ];
            foreach (var saved in new[] { repo.Merge("codex", rows), repo.Rebuild("codex", rows), repo.Read("codex") })
            {
                UsageSnapshot At(DateTimeOffset at, bool missing = false) => LocalTokenPresentation.CompletedRead(
                    UsageAggregation.Aggregate(saved, at, WeekStart.Monday, missing, TimeZoneInfo.Utc));
                Assert.Equal(DataQuality.Partial, At(through.AddMilliseconds(-1)).Quality);
                var now = At(through);
                Assert.Equal(DataQuality.Exact, now.Quality);
                Assert.Equal(100, now.Week.TotalTokens);
                Assert.Equal(0, now.Month.TotalTokens);
                Assert.Equal(150, now.AllTime.TotalTokens);
                Assert.True(now.HistoryRepaired);
                var local = CompanionFile.Local(now, through);
                Assert.False(local.HistoryComplete);
                Assert.Equal("partial", local.ForPeriod("all-time").State);
                Assert.Equal("ready", local.ForPeriod("week").State);
                Assert.Equal(through.AddDays(-1), now.UpdatedAt);
                Assert.True(At(through, missing: true).SourcesPartial);
                Assert.Equal(DataQuality.Partial, At(through, missing: true).Quality);
                var due = At(through.AddMilliseconds(1));
                Assert.Equal(DataQuality.Partial, due.Quality);
                Assert.False(due.SourcesPartial);
                Assert.Equal(160, due.AllTime.TotalTokens);
            }
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void CacheCheckReadsBothTablesAndDoesNotCreateMissingHistory()
    {
        var root = Directory.CreateTempSubdirectory("coderim-repair-cache-").FullName;
        try
        {
            var path = Path.Combine(root, "usage.sqlite");
            var repo = new UsageRepository(path);
            repo.EnsureHistoryReadable("codex");
            repo.Merge("codex", [new("record", DateTimeOffset.UnixEpoch, new(10, 0, 0))]);
            repo.EnsureHistoryReadable("codex");
            using (var db = new Microsoft.Data.Sqlite.SqliteConnection(new Microsoft.Data.Sqlite.SqliteConnectionStringBuilder
                { DataSource = path, Pooling = false }.ToString()))
            {
                db.Open();
                using var drop = db.CreateCommand();
                drop.CommandText = "DROP TABLE repaired_events";
                drop.ExecuteNonQuery();
            }
            Assert.Throws<Microsoft.Data.Sqlite.SqliteException>(() => repo.EnsureHistoryReadable("codex"));
            File.Move(path, path + ".saved");
            Assert.Throws<Microsoft.Data.Sqlite.SqliteException>(() => repo.EnsureHistoryReadable("codex"));
            Assert.False(File.Exists(path));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void AllTimeRepairsSurviveBatchingAndCompanionRoundTripsWithoutChangingTheCalendar()
    {
        var now = DateTimeOffset.Now;
        var previous = new UsageEvent("old", now.AddDays(-45), new(50, 0, 0)) { Repaired = true };
        var later = previous with { OccurredAt = now.AddTicks(1) };
        var current = new UsageEvent("current", now, new(1, 0, 0));
        UsageSnapshot Aggregate(UsageEvent first) => UsageAggregation.Aggregate(
            [first, .. Enumerable.Repeat(current, 256), later], now, WeekStart.Monday, false);
        var snapshot = Aggregate(previous);
        var clean = Aggregate(previous with { Repaired = false });
        Assert.False(clean.HistoryRepaired);
        Assert.Null(CompanionFile.Local(clean, now).HistoryComplete);
        Assert.Equal(DataQuality.Exact, snapshot.Quality);
        Assert.Equal(306, snapshot.AllTime.TotalTokens);
        Assert.Equal(256, snapshot.Today.TotalTokens);
        var directory = Directory.CreateTempSubdirectory("coderim-all-time-");
        try
        {
            var path = Path.Combine(directory.FullName, "snapshot.json");
            foreach (var stale in new[] { false, true })
            {
                var local = CompanionFile.Local(stale ? LocalTokenPresentation.AfterFailure(snapshot) : snapshot, now);
                CompanionFile.Write(new(1, now, [new("codex", "Codex", true, local, new("codex", ReadingState.Unavailable, []))]), path);
                using var file = File.OpenRead(path);
                foreach (var saved in new[] { CompanionFile.Read(path), CompanionFile.ReadForCli(path), CompanionFile.ReadCliSnapshotStream(file) })
                {
                    var reading = saved.Providers.Single().LocalUsage!;
                    Assert.False(reading.HistoryComplete);
                    foreach (var period in new[] { "today", "week", "month" })
                        Assert.Equal(stale ? "stale" : "ready", reading.ForPeriod(period).State);
                    var lifetime = reading.ForPeriod("all-time");
                    Assert.Equal("partial", lifetime.State);
                    Assert.Equal(stale, lifetime.Stale);
                    Assert.Equal(306, lifetime.Totals["all-time"].TotalTokens);
                    Assert.DoesNotContain("historyComplete", JsonSerializer.Serialize(lifetime, CompanionFile.ExportJsonOptions));
                }
            }
        }
        finally { directory.Delete(true); }
    }

    [Fact]
    public void HistoryEvidenceKeepsTheOriginalEightMiBWriteLimitAndPreservesThePreviousFile()
    {
        const int limit = 8 * 1024 * 1024;
        var at = DateTimeOffset.UnixEpoch;
        var local = CompanionFile.Local(UsageSnapshot.Empty with { Quality = DataQuality.Exact, UpdatedAt = at }, at);
        var provider = new CompanionProvider("codex", "x", true, local, new("codex", ReadingState.Unavailable, []));
        var snapshot = new CompanionSnapshot(1, at, [provider]);
        var initial = JsonSerializer.SerializeToUtf8Bytes(snapshot, CompanionFile.JsonOptions).Length;
        var length = limit - initial + 1;
        var directory = Directory.CreateTempSubdirectory("coderim-history-size-");
        try
        {
            var path = Path.Combine(directory.FullName, "snapshot.json");
            CompanionSnapshot Marked(int n) => snapshot with
            {
                Providers = [provider with { Name = new string('x', n), LocalUsage = local with { HistoryComplete = false } }]
            };
            foreach (var n in new[] { length - 1, length })
            {
                CompanionFile.Write(Marked(n), path);
                Assert.InRange(new FileInfo(path).Length, 1L, limit);
                var saved = Assert.Single(CompanionFile.ReadForCli(path).Providers);
                Assert.Equal(n, saved.Name.Length);
                Assert.False(saved.LocalUsage!.HistoryComplete);
                Assert.Equal("partial", saved.LocalUsage.ForPeriod("all-time").State);
            }
            var before = System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(path));
            Assert.Throws<InvalidDataException>(() => CompanionFile.Write(Marked(length + 1), path));
            Assert.Equal(before, System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(path)));
        }
        finally { directory.Delete(true); }
    }

    private sealed record Fixture(string Name, long Now, string TimeZone, string WeekStart, Event[] Events, Expected Expected);
    private sealed record Event(long At, long Tokens, bool Repaired);
    private sealed record Expected(long[] Totals, string Quality, long? UpdatedAt, bool HasRepairEvidence);
}
