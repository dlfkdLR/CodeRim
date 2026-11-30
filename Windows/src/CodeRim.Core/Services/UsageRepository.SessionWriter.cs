#if CODERIM_RUST_ACCOUNTING
using System.Diagnostics;
using CodeRim.Core.Domain;
using Microsoft.Data.Sqlite;
using SQLitePCL;

namespace CodeRim.Core.Services;

public sealed partial class UsageRepository
{
    private sealed class NativeSessionWriter(sqlite3 database, RustSessionWriter writer, int timeout) : IDisposable
    {
        private sqlite3_stmt? link, metadata, attachment, repair;

        internal static NativeSessionWriter? TryOpen(SqliteConnection connection, string provider, int timeout)
        {
            if (provider is null || !(OperatingSystem.IsWindows() || OperatingSystem.IsMacOS())) return null;
            var version = raw.sqlite3_libversion();
            var source = raw.sqlite3_sourceid();
            var writer = RustSessionWriter.Open(in version.GetPinnableReference(), in source.GetPinnableReference(), provider);
            return writer == null ? null : new(connection.Handle!, writer, timeout);
        }

        internal void Write(SessionDetails session, SqliteCommand command, string provider)
        {
            Execute(ref link, LinkSql, SessionWriteKind.Link, session.Id, session.ParentId, 0, 0);
            Execute(ref metadata, MetadataSql, SessionWriteKind.Metadata, session.Id, session.ProjectName,
                session.StartedAt?.UtcTicks ?? -1, session.ProjectObservedAt?.UtcTicks ?? -1);
            foreach (var image in session.Attachments)
            {
                if (image.Count <= 0) continue;
                // Let SqliteParameter report its original missing-value error on invalid callers.
                if (image.Id is null) WriteManagedAttachment(command, provider, session.Id, image);
                else Execute(ref attachment, AttachmentSql, SessionWriteKind.Attachment, image.Id, session.Id, image.OccurredAt.UtcTicks, image.Count);
            }
        }

        internal void WriteRepair(string id, DateTimeOffset time) =>
            Execute(ref repair, RepairMarkSql, SessionWriteKind.Repair, id, null, time.UtcTicks, 0);

        private void Execute(ref sqlite3_stmt? statement, string sql, SessionWriteKind kind, string id, string? value, long ticks, long detail)
        {
            long timeoutMs = timeout == 0 ? -1 : timeout * 1000L;
            if (statement == null)
            {
                long start = Stopwatch.GetTimestamp();
                while (true)
                {
                    int rc = raw.sqlite3_prepare_v2(database, sql, out var prepared);
                    if (rc == raw.SQLITE_OK)
                    {
                        statement = prepared;
                        break;
                    }
                    using (prepared)
                    {
                        if (rc is not (raw.SQLITE_BUSY or raw.SQLITE_LOCKED or raw.SQLITE_LOCKED_SHAREDCACHE)
                            || (timeoutMs >= 0 && Stopwatch.GetElapsedTime(start).TotalMilliseconds >= timeoutMs))
                            SqliteException.ThrowExceptionForRC(rc, database);
                    }
                    Thread.Sleep(150);
                }
            }
            // All cursors and the write transaction belong to this call. The connection and
            // statements are released only after the synchronous Rust call has returned.
            int result = writer.Execute(statement.DangerousGetHandle(), kind, id, value, ticks, detail, timeoutMs);
            SqliteException.ThrowExceptionForRC(result, database);
        }

        public void Dispose()
        {
            repair?.Dispose();
            attachment?.Dispose();
            metadata?.Dispose();
            link?.Dispose();
            writer.Dispose();
        }
    }
}
#endif
