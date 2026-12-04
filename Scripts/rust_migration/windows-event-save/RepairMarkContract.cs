using System.Diagnostics;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using Microsoft.Data.Sqlite;

internal static class RepairMarkContract
{
    internal static object Run(string[] args)
    {
        string path = args[0], provider = args[2], mode = args[3];
        var history = new UsageRepository(path);
        var start = DateTimeOffset.UnixEpoch.AddDays(5);
        UsageEvent Event(string id, long delta, bool marked) =>
            new(id, start.AddTicks(delta), new TokenUsage(20, 3, 6), "m", "p", "session", provider, "project")
            { Repaired = marked };
        void Sql(string sql)
        {
            using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = path, Pooling = false }.ToString());
            connection.Open();
            using var command = connection.CreateCommand();
            command.CommandText = sql;
            command.ExecuteNonQuery();
        }
        if (args[1] == "repair-cost")
        {
            int count = int.Parse(args[4]);
            var rows = Enumerable.Range(0, count).Select(i => Event($"event-{i}", i * 70L, i % 11 == 0)).ToArray();
            Console.Error.WriteLine($"repair-cost {mode} ({count} rows) seed");
            history.Merge(provider, rows);
            var samples = new List<object>();
            for (int i = 0; i < 5; i++)
            {
                if (mode == "damaged")
                {
                    Console.Error.WriteLine($"repair-cost damaged prepare {i + 1}/5");
                    Sql("UPDATE events SET input=1000000, cached=-3");
                }
                Console.Error.WriteLine($"repair-cost {mode} merge {i + 1}/5");
                var clock = Stopwatch.GetTimestamp();
                long allocated = GC.GetAllocatedBytesForCurrentThread();
                var result = history.Merge(provider, rows);
                long bytes = GC.GetAllocatedBytesForCurrentThread() - allocated;
                double elapsedUs = Stopwatch.GetElapsedTime(clock).TotalMicroseconds;
                int expected = mode == "damaged" ? count : (count+10)/11;
                if (result.Count != count || history.LastWriteRepairedEvents != expected) throw new InvalidDataException("Repair counts changed.");
                if (i > 0) samples.Add(new { elapsedUs, bytes });
            }
            return samples;
        }

        string[] ids = ["first", "corrupt", "repeat", "gone", "nul\0end", "é", "e\u0301", "한글"];
        if (mode == "seed")
        {
            history.Merge(provider, ids.Select(id => Event(id, 1, false)));
            Sql("""
                CREATE TABLE repair_audit(sequence INTEGER PRIMARY KEY, kind TEXT, id TEXT, time INTEGER);
                CREATE TRIGGER mark_insert AFTER INSERT ON repaired_events BEGIN
                  INSERT INTO repair_audit(kind,id,time) VALUES('insert',NEW.id,NEW.time);
                  DELETE FROM events WHERE NEW.id='first' AND id='gone' AND provider=NEW.provider;
                END;
                CREATE TRIGGER mark_update AFTER UPDATE ON repaired_events BEGIN
                  INSERT INTO repair_audit(kind,id,time) VALUES('update',NEW.id,NEW.time);
                END;
                UPDATE events SET input=1000000,cached=-3 WHERE id='corrupt' OR id='repeat';
                CREATE TRIGGER redamage AFTER UPDATE OF input ON events WHEN NEW.id='repeat' BEGIN
                  UPDATE events SET input=1000000,cached=-3 WHERE provider=NEW.provider AND id=NEW.id;
                END;
                """);
            return new { seeded = ids.Length };
        }
        if (mode == "ordinary")
            return history.Merge(provider, [Event("ordinary", 0, false)]).Count;
        var repeat = Event("repeat", 1, false);
        var inputs = new[] { Event("first", 3, true), Event("corrupt", 2, false), repeat,
            repeat with { OccurredAt = repeat.OccurredAt.ToOffset(TimeSpan.FromHours(7)) },
            repeat with { OccurredAt = start.AddTicks(2) }, repeat with { Repaired = true }, repeat with { Repaired = true },
            Event("gone", 1001, true), Event("nul\0end", 27_000, true), Event("é", 33_000, true),
            Event("e\u0301", 29_999, true), Event("한글", 21_000, true) };
        try
        {
            var result = mode == "rebuild" ? history.Rebuild(provider, inputs) : history.Merge(provider, inputs);
            return new { count = result.Count, repairs = history.LastWriteRepairedEvents,
                partial = new[] { -1, 0, 1, 2, 3, 4 }.Select(ms => history.HasRepairedEventsSince(provider, start.AddMilliseconds(ms))) };
        }
        catch (SqliteException e)
        {
            return new { e.Message, e.SqliteErrorCode, e.SqliteExtendedErrorCode, repairs = history.LastWriteRepairedEvents };
        }
    }
}
