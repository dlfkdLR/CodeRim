#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;
using Microsoft.Data.Sqlite;
using SQLitePCL;

namespace CodeRim.Core.Services;

public sealed partial class UsageRepository
{
    // Validate date values while stepping the first statement, before opening the next snapshot.
    // Negative ticks represent SQL NULL. Every representable UTC timestamp has nonnegative ticks.
    private readonly record struct StoredLink(string Id, string? Parent, long Started, string? Project, long Observed)
    {
        internal SessionDetails Restore(List<AttachmentObservation>? images) => new(Id, Parent, images ?? [])
        {
            StartedAt = Started < 0 ? null : new DateTimeOffset(Started, TimeSpan.Zero),
            ProjectName = Project,
            ProjectObservedAt = Observed < 0 ? null : new DateTimeOffset(Observed, TimeSpan.Zero)
        };
    }

    private static long SessionTicks(SqliteDataReader reader, int column)
    {
        long value = raw.sqlite3_column_int64(reader.Handle!, column);
        return value == 0 && reader.IsDBNull(column) ? -1 : DateTimeOffset.FromUnixTimeMilliseconds(value).UtcTicks;
    }

    private static SessionDetails[] ReadStoredSessions(SqliteCommand command)
    {
        var links = new List<StoredLink>();
        using (var reader = command.ExecuteReader())
            while (reader.Read())
            {
                var statement = reader.Handle!;
                var id = raw.sqlite3_column_text(statement, 0).utf8_to_string() ?? reader.GetString(0);
                links.Add(new(id, raw.sqlite3_column_text(statement, 1).utf8_to_string(),
                    SessionTicks(reader, 2), raw.sqlite3_column_text(statement, 3).utf8_to_string(), SessionTicks(reader, 4)));
            }

        command.CommandText = "SELECT id,session,time,count FROM attachments WHERE provider=$provider";
        Dictionary<RustStoredSessions.Key, List<AttachmentObservation>>? known = null;
        Dictionary<string, List<AttachmentObservation>>? other = null;
        using (var reader = command.ExecuteReader())
            while (reader.Read())
            {
                var statement = reader.Handle!;
                // Request UTF-8 before its byte count. sqlite3_column_blob would return
                // the database's internal encoding for old UTF-16 databases.
                var text = raw.sqlite3_column_text(statement, 1);
                bool hasKey = false;
                RustStoredSessions.Key key = default;
                if (raw.sqlite3_column_bytes(statement, 1) == 64)
                    hasKey = RustStoredSessions.TryKey(MemoryMarshal.CreateReadOnlySpan(in text.GetPinnableReference(), 64), out key);

                string? session = null;
                if (!hasKey)
                {
                    session = reader.GetString(1);
                    hasKey = RustStoredSessions.TryKey(session, out key);
                }

                List<AttachmentObservation>? group;
                if (hasKey)
                {
                    known ??= [];
                    if (!known.TryGetValue(key, out group)) known.Add(key, group = []);
                }
                else
                {
                    other ??= new(StringComparer.Ordinal);
                    if (!other.TryGetValue(session!, out group)) other.Add(session!, group = []);
                }
                var id = raw.sqlite3_column_text(statement, 0).utf8_to_string() ?? reader.GetString(0);
                long when = raw.sqlite3_column_int64(statement, 2);
                if (when == 0 && reader.IsDBNull(2)) when = reader.GetInt64(2);
                var occurred = DateTimeOffset.FromUnixTimeMilliseconds(when);
                long count = raw.sqlite3_column_int64(statement, 3);
                // Delegate out-of-range and NULL diagnostics to the provider.
                int value = count is < int.MinValue or > int.MaxValue || (count == 0 && reader.IsDBNull(3))
                    ? reader.GetInt32(3) : (int)count;
                group.Add(new(id, occurred, value));
            }

        var result = new SessionDetails[links.Count];
        for (int i = 0; i < links.Count; i++)
        {
            var link = links[i];
            var images = known != null && RustStoredSessions.TryKey(link.Id, out var key)
                ? known.GetValueOrDefault(key) : other?.GetValueOrDefault(link.Id);
            result[i] = link.Restore(images);
        }
        return result;
    }
}
#endif
