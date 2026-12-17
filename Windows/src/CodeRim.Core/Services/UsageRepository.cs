using System.Globalization;
using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;
using Microsoft.Data.Sqlite;

namespace CodeRim.Core.Services;

/// Durable numeric history. No credentials, full paths, prompts or response bodies.
public sealed partial class UsageRepository
{
    private const string DeleteHistory = "DELETE FROM events WHERE provider=$provider; DELETE FROM attachments WHERE provider=$provider; DELETE FROM session_links WHERE provider=$provider; DELETE FROM session_metadata WHERE provider=$provider; DELETE FROM repaired_events WHERE provider=$provider";
    private readonly string connectionString;
    private readonly string databasePath;
    public UsageRepository(string path)
    {
        databasePath = Path.GetFullPath(path);
        Directory.CreateDirectory(Path.GetDirectoryName(databasePath)!);
        // Only initialization may create history. Later reads must not recreate
        // the file if it disappears between the import and the session query.
        var options = new SqliteConnectionStringBuilder { DataSource = databasePath, Pooling = false };
        using var connection = new SqliteConnection(options.ToString());
        connection.Open();
        options.Mode = SqliteOpenMode.ReadWrite;
        connectionString = options.ToString();
        using var command = connection.CreateCommand();
        // The schema carries a version from now on. A database written by a newer CodeRim is read as far
        // as its known columns allow and never written, so an older build cannot break what it does not know.
        var version = ReadSchemaVersion(command);
        if (version > SchemaVersion) { IsNewerSchema = true; return; }
        command.CommandText = "PRAGMA journal_mode=WAL";
        command.ExecuteNonQuery();
        // A normal open must not take a writer lock. Pin the schema and all
        // additive changes to one snapshot, reserving writes for older layouts.
        using var migration = connection.BeginTransaction(deferred: version == SchemaVersion);
        command.Transaction = migration;
        version = ReadSchemaVersion(command);
        if (version > SchemaVersion) { IsNewerSchema = true; return; }
        command.CommandText = """
            CREATE TABLE IF NOT EXISTS events (
                provider TEXT NOT NULL, id TEXT NOT NULL, time INTEGER NOT NULL,
                input INTEGER NOT NULL, cached INTEGER NOT NULL, output INTEGER NOT NULL, written INTEGER,
                model TEXT NOT NULL, project TEXT NOT NULL, session TEXT NOT NULL, projectId TEXT NOT NULL,
                highContext INTEGER CHECK(highContext IN (0,1)),
                PRIMARY KEY(provider,id));
            CREATE INDEX IF NOT EXISTS events_date ON events(provider,time);
            CREATE INDEX IF NOT EXISTS events_session ON events(provider,session,time);
            CREATE TABLE IF NOT EXISTS exclusions(provider TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY(provider,id));
            CREATE TABLE IF NOT EXISTS cutoffs (provider TEXT PRIMARY KEY, time INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS session_links(provider TEXT NOT NULL, id TEXT NOT NULL, parentId TEXT, PRIMARY KEY(provider,id));
            CREATE TABLE IF NOT EXISTS session_metadata(provider TEXT NOT NULL, id TEXT NOT NULL,
                started INTEGER, project TEXT, projectTime INTEGER, PRIMARY KEY(provider,id));
            CREATE TABLE IF NOT EXISTS repaired_events(provider TEXT NOT NULL, id TEXT NOT NULL, time INTEGER NOT NULL,
                PRIMARY KEY(provider,id));
            CREATE TABLE IF NOT EXISTS attachments(provider TEXT NOT NULL, id TEXT NOT NULL, session TEXT NOT NULL,
                time INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(provider,id));
            """;
        command.ExecuteNonQuery();
        command.CommandText = "PRAGMA table_info(events)";
        var hasContext = false;
        using (var columns = command.ExecuteReader())
            while (columns.Read()) if (columns.GetString(1) == "highContext") { hasContext = true; break; }
        if (!hasContext)
        {
            command.CommandText = "ALTER TABLE events ADD COLUMN highContext INTEGER CHECK(highContext IN (0,1))";
            command.ExecuteNonQuery();
        }
        if (version < SchemaVersion)
        {
            command.CommandText = "PRAGMA user_version = " + SchemaVersion.ToString(CultureInfo.InvariantCulture);
            command.ExecuteNonQuery();
        }
        migration.Commit();
    }

    private static long ReadSchemaVersion(SqliteCommand command)
    {
        command.CommandText = "PRAGMA user_version";
        return Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture);
    }

    /// The schema this build reads and writes. Raise it with each migration added above.
    public const long SchemaVersion = 2; // 2: repaired_events
    /// The database was written by a newer CodeRim: readable, but every write is refused.
    public bool IsNewerSchema { get; }
    private void RequireCurrentSchema(SqliteCommand? command = null)
    {
        if (IsNewerSchema || (command is not null && ReadSchemaVersion(command) > SchemaVersion))
            throw new InvalidDataException("Local history was saved by a newer version of CodeRim. Update CodeRim to keep it current.");
    }

    /// Number of rows corrected by the last write. A snapshot uses only repairs within its own periods.
    public int LastWriteRepairedEvents { get; private set; }

    private static bool IsValidRow(long uncached, long cached, long output, long? written, bool repairOverflow)
        => uncached >= 0 && cached >= 0 && output >= 0 && written is null or >= 0
            && (!repairOverflow || uncached <= long.MaxValue - cached - written.GetValueOrDefault());

    // Raw storage operations preserve the original counters for recovery and inspection.
    // Only the ForAggregation operations can return history for a usage snapshot.
    public IReadOnlyList<UsageEvent> Merge(string provider, IEnumerable<UsageEvent> events, IEnumerable<SessionDetails>? sessions = null)
        => Write(provider, events, sessions, replace: false, forAggregation: false);

    public IReadOnlyList<UsageEvent> MergeForAggregation(string provider, IEnumerable<UsageEvent> events, IEnumerable<SessionDetails>? sessions = null)
        => Write(provider, events, sessions, replace: false, forAggregation: true);

    /// Replaces derived statistics atomically; cleared history remains excluded.
    public IReadOnlyList<UsageEvent> Rebuild(string provider, IEnumerable<UsageEvent> events, IEnumerable<SessionDetails>? sessions = null)
        => Write(provider, events, sessions, replace: true, forAggregation: false);

    public IReadOnlyList<UsageEvent> RebuildForAggregation(string provider, IEnumerable<UsageEvent> events, IEnumerable<SessionDetails>? sessions = null)
        => Write(provider, events, sessions, replace: true, forAggregation: true);

    private List<UsageEvent> Write(string provider, IEnumerable<UsageEvent> events, IEnumerable<SessionDetails>? sessions, bool replace, bool forAggregation)
    {
        ArgumentNullException.ThrowIfNull(events);
        RequireCurrentSchema();
        using var connection = Open();
        using var transaction = connection.BeginTransaction();
        using var command = connection.CreateCommand();
        command.Transaction = transaction;
        RequireCurrentSchema(command);
        // Check before MIN can mask an invalid date or a rebuild can discard it.
        RequireHistoryDates(command, provider);
        if (replace)
        {
            command.CommandText = DeleteHistory;
            command.Parameters.AddWithValue("$provider", provider); command.ExecuteNonQuery(); command.Parameters.Clear();
        }
        // Inputs are disjoint in storage so revisions from copied Claude histories cannot lose cache reads/writes.
        // Elsewhere two copies of one event (logs copied with different baselines) each carry a whole, valid
        // split of their input; the larger total keeps its split as it is (ties: more cache reads, then writes).
        // Mixing the two copies' maxima would pair one copy's cache reads with the other's cache writes and
        // could leave less than nothing uncached.
        const string takesNew = "(excluded.input+excluded.cached+COALESCE(excluded.written,0) > input+cached+COALESCE(written,0)"
            + " OR (excluded.input+excluded.cached+COALESCE(excluded.written,0) = input+cached+COALESCE(written,0)"
            + " AND (excluded.cached > cached OR (excluded.cached = cached AND COALESCE(excluded.written,0) > COALESCE(written,0)))))";
        command.CommandText = """
            INSERT INTO events(provider,id,time,input,cached,output,written,model,project,session,projectId,highContext)
            SELECT $provider,$id,$time,$input,$cached,$output,$written,$model,$project,$session,$projectId,$context
            WHERE NOT EXISTS(SELECT 1 FROM exclusions WHERE provider=$provider AND id=$id) AND $time > COALESCE((SELECT time FROM cutoffs WHERE provider=$provider),-1)
            ON CONFLICT(provider,id) DO UPDATE SET
                time=MIN(time,excluded.time),
                input=CASE WHEN provider='claude' THEN MAX(input,excluded.input) WHEN TAKES_NEW THEN excluded.input ELSE input END,
                cached=CASE WHEN provider='claude' THEN MAX(cached,excluded.cached) WHEN TAKES_NEW THEN excluded.cached ELSE cached END,
                highContext=CASE WHEN provider='codex' THEN COALESCE(excluded.highContext,highContext) ELSE NULL END,
                model=CASE WHEN provider='claude' AND session=$parent THEN excluded.model ELSE model END,
                project=CASE WHEN provider='claude' AND session=$parent THEN excluded.project ELSE project END,
                projectId=CASE WHEN provider='claude' AND session=$parent THEN excluded.projectId ELSE projectId END,
                session=CASE WHEN provider='claude' AND session=$parent THEN excluded.session ELSE session END,
                output=MAX(output,excluded.output),
                written=CASE WHEN provider!='claude' THEN CASE WHEN TAKES_NEW THEN excluded.written ELSE written END
                    WHEN written IS NULL THEN excluded.written WHEN excluded.written IS NULL THEN written ELSE MAX(written,excluded.written) END
            RETURNING input, cached, output, written;
            """.Replace("TAKES_NEW", takesNew, StringComparison.Ordinal);
        // Whole-split upserts only overflow when the retained input was already corrupt.
        // Claude takes per-column maxima, so even two valid splits can overflow together.
        // Never replace that history with a smaller input. The final snapshot check will
        // roll the transaction back. Raw recovery retains the original repair policy.
        bool repairOverflow = forAggregation && provider != "claude";
        using var fix = connection.CreateCommand();
        fix.Transaction = transaction;
        fix.CommandText = "UPDATE events SET input=$input, cached=$cached, output=$output, written=$written WHERE provider=$provider AND id=$id";
        var importedLinks = new Dictionary<string, string?>(StringComparer.Ordinal);
        HashSet<(string Id, DateTimeOffset Time)>? repairedKeys = null;
        var repairedRows = new List<(string Id, DateTimeOffset Time)>();
        // Bind the first matching event normally and reuse its parameters for later rows.
        // Empty or entirely filtered imports do not need an event statement's parameters.
        var parameters = command.Parameters;
        static void SetParameter(SqliteParameterCollection parameters, int ordinal, string name, object? value)
        {
            if (ordinal < parameters.Count) parameters[ordinal].Value = value;
            else parameters.AddWithValue(name, value);
        }
#if CODERIM_RUST_ACCOUNTING
        // The normal scanner publishes a List; arrays also occur on rebuilds. Keep
        // small imports and caller-defined enumerables on their original path.
        bool useEventWriter = events is UsageEvent[] { Length: >= 16 }
            || events is List<UsageEvent> list && list.GetType() == typeof(List<UsageEvent>) && list.Count >= 16;
        using var eventWriter = useEventWriter ? NativeSessionWriter.TryOpen(connection, provider, command.CommandTimeout) : null;
#endif
        foreach (var usageEvent in events)
        {
            if (usageEvent.Provider != provider) continue;
            // Persist disjoint, valid counters even if a log contains a damaged delta.
#if CODERIM_RUST_ACCOUNTING
            var storedUsage = RustStoredUsage.Prepare(RustAccountingLibrary.RawUsage.From(usageEvent.Usage), usageEvent.Repaired ? 1 : 0);
            var wasRepaired = storedUsage.Repaired != 0;
            var exclusive = storedUsage.Exclusive;
            var cached = storedUsage.Cached;
            var output = storedUsage.Output;
            long? written = storedUsage.HasWritten != 0 ? storedUsage.Written : null;
#else
            var usage = usageEvent.Usage;
            var wasRepaired = usageEvent.Repaired || !usage.IsValid;
            if (wasRepaired) usage = usage.ClampedToValid();
            var exclusive = usage.UncachedInputTokens;
            var cached = usage.CachedInputTokens;
            var output = usage.OutputTokens;
            var written = usage.CacheWriteInputTokens;
#endif
            if (wasRepaired)
            {
                var repair = (usageEvent.EventKey, usageEvent.OccurredAt);
                repairedRows.Add(repair);
                repairedKeys?.Add(repair);
            }
            if (provider == "claude" && usageEvent.ImportParentSessionId is { } parent)
            {
                importedLinks[usageEvent.SessionId] = parent; importedLinks.TryAdd(parent, null);
            }
            int context = provider == "codex" && usageEvent.PricingContext is PricingContext.Standard or PricingContext.HighContext
                ? (int)usageEvent.PricingContext.Value : -1;
            bool stored;
#if CODERIM_RUST_ACCOUNTING
            if (eventWriter != null && NativeSessionWriter.HasEventParameters(usageEvent))
                stored = eventWriter.Upsert(command, usageEvent, storedUsage, context, repairOverflow);
            else
#endif
            {
                SetParameter(parameters, 0, "$provider", provider);
                SetParameter(parameters, 1, "$id", usageEvent.EventKey);
                SetParameter(parameters, 2, "$time", usageEvent.OccurredAt.ToUnixTimeMilliseconds());
                SetParameter(parameters, 3, "$input", exclusive);
                SetParameter(parameters, 4, "$cached", cached);
                SetParameter(parameters, 5, "$output", output);
                SetParameter(parameters, 6, "$written", (object?)written ?? DBNull.Value);
                SetParameter(parameters, 7, "$context", context >= 0 ? context : DBNull.Value);
                SetParameter(parameters, 8, "$model", usageEvent.Model);
                SetParameter(parameters, 9, "$project", usageEvent.Project);
                SetParameter(parameters, 10, "$session", usageEvent.SessionId);
                SetParameter(parameters, 11, "$parent", (object?)usageEvent.ImportParentSessionId ?? DBNull.Value);
                SetParameter(parameters, 12, "$projectId", usageEvent.ProjectId);
                using var reader = command.ExecuteReader();
                stored = !reader.Read() || IsValidRow(reader.GetInt64(0), reader.GetInt64(1), reader.GetInt64(2), reader.IsDBNull(3) ? null : reader.GetInt64(3), repairOverflow);
            }
            if (!stored)
            {
                fix.Parameters.Clear();
                fix.Parameters.AddWithValue("$provider", provider);
                fix.Parameters.AddWithValue("$id", usageEvent.EventKey);
                fix.Parameters.AddWithValue("$input", exclusive);
                fix.Parameters.AddWithValue("$cached", cached);
                fix.Parameters.AddWithValue("$output", output);
                fix.Parameters.AddWithValue("$written", (object?)written ?? DBNull.Value);
                fix.ExecuteNonQuery();
                if (!wasRepaired)
                {
                    // Only a damaged stored row needs membership lookup. The ordered list
                    // still records each already-marked input, including repeated observations.
                    repairedKeys ??= new(repairedRows);
                    var repair = (usageEvent.EventKey, usageEvent.OccurredAt);
                    if (repairedKeys.Add(repair)) repairedRows.Add(repair);
                }
            }
        }
        IEnumerable<SessionDetails> ImportedSessions()
        {
            foreach (var item in sessions ?? []) { importedLinks.Remove(item.Id); yield return item; }
            foreach (var (id, parent) in importedLinks) yield return new SessionDetails(id, parent, []);
        }
        using (var sessionRows = ImportedSessions().GetEnumerator())
        {
            if (sessionRows.MoveNext())
            {
#if CODERIM_RUST_ACCOUNTING
                using var writer = NativeSessionWriter.TryOpen(connection, provider, command.CommandTimeout);
#endif
                do
                {
                    var session = sessionRows.Current;
#if CODERIM_RUST_ACCOUNTING
                    if (writer != null) writer.Write(session, command, provider);
                    else
#endif
                        WriteManagedSession(command, provider, session);
                }
                while (sessionRows.MoveNext());
            }
        }
        // The correction is kept with the history it affects, so the period stays partial even after the
        // source logs that showed the inconsistency are gone.
        if (repairedRows.Count != 0)
        {
#if CODERIM_RUST_ACCOUNTING
            using var writer = NativeSessionWriter.TryOpen(connection, provider, command.CommandTimeout);
            if (writer != null)
            {
                foreach (var (id, time) in repairedRows) writer.WriteRepair(id, time);
            }
            else
#endif
            {
                foreach (var (id, time) in repairedRows)
                {
                    command.Parameters.Clear();
                    command.CommandText = RepairMarkSql;
                    command.Parameters.AddWithValue("$provider", provider);
                    command.Parameters.AddWithValue("$id", id);
                    command.Parameters.AddWithValue("$time", time.ToUnixTimeMilliseconds());
                    command.ExecuteNonQuery();
                }
            }
        }
        var result = Read(provider, connection, IsNewerSchema, forAggregation, transaction);
        transaction.Commit();
        LastWriteRepairedEvents = repairedRows.Count;
        return result;
    }

    private const string RepairMarkSql = "INSERT INTO repaired_events SELECT $provider,$id,$time WHERE EXISTS(SELECT 1 FROM events WHERE provider=$provider AND id=$id) ON CONFLICT(provider,id) DO UPDATE SET time=MIN(time,excluded.time)";

    private const string LinkSql = "INSERT INTO session_links VALUES($provider,$id,$parent) ON CONFLICT(provider,id) DO UPDATE SET parentId=COALESCE(excluded.parentId,parentId)";

    private const string MetadataSql = """
        INSERT INTO session_metadata(provider,id,started,project,projectTime)
        VALUES($provider,$id,CASE WHEN $provider='claude' THEN
            (SELECT MIN(time) FROM events WHERE provider=$provider AND session=$id) ELSE $started END,
            CASE WHEN $provider='claude' THEN
                (SELECT project FROM events WHERE provider=$provider AND session=$id AND projectId!='unknown' ORDER BY time DESC,project ASC LIMIT 1) ELSE $project END,
            CASE WHEN $provider='claude' THEN
                (SELECT MAX(time) FROM events WHERE provider=$provider AND session=$id AND projectId!='unknown') ELSE $projectTime END)
        ON CONFLICT(provider,id) DO UPDATE SET
            started=CASE WHEN provider='claude' THEN excluded.started ELSE COALESCE(started,excluded.started) END,
            project=CASE WHEN provider='claude' THEN excluded.project WHEN excluded.project IS NOT NULL AND (project IS NULL OR
                COALESCE(excluded.projectTime,-9223372036854775808)>COALESCE(projectTime,-9223372036854775808) OR
                COALESCE(excluded.projectTime,-9223372036854775808)=COALESCE(projectTime,-9223372036854775808) AND excluded.project<project)
                THEN excluded.project ELSE project END,
            projectTime=CASE WHEN provider='claude' THEN excluded.projectTime WHEN excluded.project IS NOT NULL AND (project IS NULL OR
                COALESCE(excluded.projectTime,-9223372036854775808)>COALESCE(projectTime,-9223372036854775808))
                THEN excluded.projectTime ELSE projectTime END;
        """;

    private const string AttachmentSql = """
        INSERT INTO attachments(provider,id,session,time,count)
        SELECT $provider,$id,$session,$time,$count
        WHERE NOT EXISTS(SELECT 1 FROM exclusions WHERE provider=$provider AND id=$id)
            AND $time > COALESCE((SELECT time FROM cutoffs WHERE provider=$provider),-1)
        ON CONFLICT(provider,id) DO UPDATE SET count=MAX(count,excluded.count);
        """;

    private static void WriteManagedSession(SqliteCommand command, string provider, SessionDetails session)
    {
        command.Parameters.Clear();
        command.CommandText = LinkSql;
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$id", session.Id);
        command.Parameters.AddWithValue("$parent", (object?)session.ParentId ?? DBNull.Value);
        command.ExecuteNonQuery();
        command.Parameters.Clear();
        command.CommandText = MetadataSql;
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$id", session.Id);
        command.Parameters.AddWithValue("$started", (object?)session.StartedAt?.ToUnixTimeMilliseconds() ?? DBNull.Value);
        command.Parameters.AddWithValue("$project", (object?)session.ProjectName ?? DBNull.Value);
        command.Parameters.AddWithValue("$projectTime", (object?)session.ProjectObservedAt?.ToUnixTimeMilliseconds() ?? DBNull.Value);
        command.ExecuteNonQuery();
        foreach (var attachment in session.Attachments)
        {
            if (attachment.Count <= 0) continue;
            WriteManagedAttachment(command, provider, session.Id, attachment);
        }
    }

    private static void WriteManagedAttachment(SqliteCommand command, string provider, string sessionId, AttachmentObservation attachment)
    {
        command.CommandText = AttachmentSql;
        command.Parameters.Clear();
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$id", attachment.Id);
        command.Parameters.AddWithValue("$session", sessionId);
        command.Parameters.AddWithValue("$time", attachment.OccurredAt.ToUnixTimeMilliseconds());
        command.Parameters.AddWithValue("$count", attachment.Count);
        command.ExecuteNonQuery();
    }

    // Keep both event range probes on the (provider,time) index. Session dates
    // are not indexed. Check them in SQLite without materializing session objects.
    private static void RequireHistoryDates(SqliteCommand command, string provider)
    {
        command.CommandText = """
            SELECT time FROM events WHERE provider=$provider AND time<$min
            UNION ALL SELECT time FROM events WHERE provider=$provider AND time>$max
            UNION ALL SELECT time FROM attachments WHERE provider=$provider AND time NOT BETWEEN $min AND $max
            UNION ALL SELECT CASE WHEN started NOT BETWEEN $min AND $max THEN started ELSE projectTime END
                FROM session_metadata WHERE provider=$provider
                  AND (started NOT BETWEEN $min AND $max OR projectTime NOT BETWEEN $min AND $max)
            -- A malformed cutoff can silently filter out every insert after a rebuild's DELETE.
            -- Only an explicit Clear may replace it. Return a sentinel even for NULL or a large BLOB.
            UNION ALL SELECT 0 FROM cutoffs WHERE provider=$provider
                AND (typeof(time) <> 'integer' OR time NOT BETWEEN $min AND $max)
            LIMIT 1
            """;
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$min", DateTimeOffset.MinValue.ToUnixTimeMilliseconds());
        command.Parameters.AddWithValue("$max", DateTimeOffset.MaxValue.ToUnixTimeMilliseconds());
        if (command.ExecuteScalar() is { } invalid)
        {
            // Keep the public reader's exception and parameter for out-of-range milliseconds.
            if (invalid is long milliseconds) _ = DateTimeOffset.FromUnixTimeMilliseconds(milliseconds);
            throw new InvalidDataException("Local history contains an invalid date.");
        }
        command.Parameters.Clear();
    }

    /// A cached scan must still detect a damaged restore without creating a missing file.
    /// Validate the stored dates and probe the repair ledger in the same read transaction.
    public void EnsureHistoryReadable(string provider)
    {
        using var connection = new SqliteConnection(new SqliteConnectionStringBuilder(connectionString)
            { Mode = SqliteOpenMode.ReadOnly }.ToString());
        connection.Open();
        using var probe = connection.BeginTransaction(deferred: true);
        using var command = connection.CreateCommand();
        command.Transaction = probe;
        RequireCurrentSchema(command);
        RequireHistoryDates(command, provider);
        command.CommandText = """
            SELECT e.time,r.time FROM events e
            LEFT JOIN repaired_events r ON r.provider=e.provider AND r.id=e.id
            WHERE e.provider=$provider LIMIT 1
            """;
        command.Parameters.AddWithValue("$provider", provider);
        command.ExecuteScalar();
        probe.Commit();
    }

    /// Whether a stored event at or after `since` had to be corrected when it was saved.
    public bool HasRepairedEventsSince(string provider, DateTimeOffset since)
    {
        using var connection = Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT EXISTS(SELECT 1 FROM repaired_events r JOIN events e ON e.provider=r.provider AND e.id=r.id WHERE r.provider=$provider AND r.time>=$since)";
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$since", since.ToUnixTimeMilliseconds());
        return Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture) != 0;
    }

    public IReadOnlyList<UsageEvent> Read(string provider) => Read(provider, forAggregation: false);

    public IReadOnlyList<UsageEvent> ReadForAggregation(string provider) => Read(provider, forAggregation: true);

    private List<UsageEvent> Read(string provider, bool forAggregation)
    {
        using var connection = Open();
        return Read(provider, connection, IsNewerSchema, forAggregation);
    }
    private static List<UsageEvent> Read(string provider, SqliteConnection connection, bool newerSchema, bool forAggregation, SqliteTransaction? transaction = null)
    {
        using var command = connection.CreateCommand();
        command.Transaction = transaction;
        // A row marked when it was saved keeps the mark: every range that holds it reads as partial, whenever
        // that range is looked at and whether or not its source files still exist.
        const string prefix = "SELECT e.id,e.time,e.input,e.cached,e.output,e.written,e.model,e.project,e.session,e.projectId,e.highContext,";
        const string mark = "EXISTS(SELECT 1 FROM repaired_events r WHERE r.provider=e.provider AND r.id=e.id)";
        const string suffix = " FROM events e WHERE e.provider=$provider ORDER BY e.time";
        const string legacy = prefix + mark + suffix;
#if CODERIM_RUST_ACCOUNTING
        // A clean ledger needs one table emptiness check for its entire statement snapshot.
        const string current = prefix + "CASE WHEN EXISTS(SELECT 1 FROM repaired_events) THEN " + mark + " ELSE 0 END" + suffix;
        command.CommandText = newerSchema ? legacy : current;
#else
        command.CommandText = legacy;
#endif
        command.Parameters.AddWithValue("$provider", provider);
        using var reader = command.ExecuteReader();
#if CODERIM_RUST_ACCOUNTING
        if (!newerSchema) return ReadStoredEvents(reader, provider, forAggregation);
#endif
        var result = new List<UsageEvent>();
        while (reader.Read())
            result.Add(CheckUsage(ReadEvent(reader, provider), forAggregation));
        return result;
    }

    // A damaged row can subtract from an otherwise valid period total. Check after
    // upserts have had a chance to repair it, but before publishing or committing.
    private static UsageEvent CheckUsage(UsageEvent item, bool forAggregation) => !forAggregation || item.Usage.IsValid
        ? item : throw new InvalidDataException("Local history contains invalid token counts.");

    private static UsageEvent ReadEvent(SqliteDataReader reader, string provider) =>
        new UsageEvent(reader.GetString(0), DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(1)),
            new TokenUsage(reader.GetInt64(2) + reader.GetInt64(3) + (reader.IsDBNull(5) ? 0 : reader.GetInt64(5)), reader.GetInt64(3), reader.GetInt64(4), reader.IsDBNull(5) ? null : reader.GetInt64(5)),
            reader.GetString(6), reader.GetString(7), reader.GetString(8), provider, reader.GetString(9)) {
                PricingContext = reader.IsDBNull(10) ? null : reader.GetInt64(10) switch { 0 => PricingContext.Standard, 1 => PricingContext.HighContext, _ => null },
                Repaired = reader.GetInt64(11) != 0 };

    public IReadOnlyList<SessionDetails> ReadSessionDetails(string provider)
    {
        using var connection = Open();
        // Keep session links and attachments on the same database snapshot.
        using var snapshot = connection.BeginTransaction(deferred: true);
        using var command = connection.CreateCommand();
        command.Transaction = snapshot;
        command.CommandText = "SELECT links.id,links.parentId,metadata.started,metadata.project,metadata.projectTime FROM session_links links LEFT JOIN session_metadata metadata ON metadata.provider=links.provider AND metadata.id=links.id WHERE links.provider=$provider";
        command.Parameters.AddWithValue("$provider", provider);
#if CODERIM_RUST_ACCOUNTING
        if (!IsNewerSchema) return ReadStoredSessions(command);
#endif
        var links = new List<SessionDetails>();
        using (var reader = command.ExecuteReader())
            while (reader.Read()) links.Add(new(reader.GetString(0), reader.IsDBNull(1) ? null : reader.GetString(1), []) {
                StartedAt = reader.IsDBNull(2) ? null : DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(2)),
                ProjectName = reader.IsDBNull(3) ? null : reader.GetString(3),
                ProjectObservedAt = reader.IsDBNull(4) ? null : DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(4)) });
        command.CommandText = "SELECT id,session,time,count FROM attachments WHERE provider=$provider";
        var images = new Dictionary<string, List<AttachmentObservation>>(StringComparer.Ordinal);
        using (var reader = command.ExecuteReader())
            while (reader.Read())
            {
                var session = reader.GetString(1);
                if (!images.TryGetValue(session, out var list)) images[session] = list = [];
                list.Add(new AttachmentObservation(reader.GetString(0), DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(2)), reader.GetInt32(3)));
            }
        return links.Select(x => x with { Attachments = images.GetValueOrDefault(x.Id) ?? [] }).ToArray();
    }

    public void Clear(string provider, DateTimeOffset cutoff) => Clear(provider, cutoff, null);

    // Run only after all deletion statements succeed. A failed publication rolls
    // back the records, exclusions and cutoff together. Do not reenter SQLite.
    public void Clear(string provider, DateTimeOffset cutoff, Action? beforeCommit)
    {
        RequireCurrentSchema();
        using var connection = Open();
        using var transaction = connection.BeginTransaction();
        using var command = connection.CreateCommand();
        command.Transaction = transaction;
        RequireCurrentSchema(command);
        // SQLite accepts TEXT and BLOB in a non-strict INTEGER column and sorts both above
        // every number. Only a representable Unix millisecond can extend a clear cutoff.
        command.CommandText = """
            INSERT OR IGNORE INTO exclusions SELECT provider,id FROM events WHERE provider=$provider;
            INSERT OR IGNORE INTO exclusions SELECT provider,id FROM attachments WHERE provider=$provider;
            """ + DeleteHistory + """
            ; INSERT INTO cutoffs(provider,time) VALUES($provider,$time)
            ON CONFLICT(provider) DO UPDATE SET time=excluded.time
            WHERE typeof(cutoffs.time) <> 'integer'
               OR cutoffs.time NOT BETWEEN $minTime AND $maxTime
               OR cutoffs.time < excluded.time
            """;
        command.Parameters.AddWithValue("$provider", provider);
        command.Parameters.AddWithValue("$time", cutoff.ToUnixTimeMilliseconds());
        command.Parameters.AddWithValue("$minTime", DateTimeOffset.MinValue.ToUnixTimeMilliseconds());
        command.Parameters.AddWithValue("$maxTime", DateTimeOffset.MaxValue.ToUnixTimeMilliseconds());
        command.ExecuteNonQuery();
        beforeCommit?.Invoke();
        transaction.Commit();
    }

    public LocalDataStatistics Statistics(string provider)
    {
        using var connection = Open(); using var command = connection.CreateCommand();
        command.CommandText = "SELECT COUNT(*), MIN(time), MAX(time) FROM events WHERE provider=$provider";
        command.Parameters.AddWithValue("$provider", provider); using var reader = command.ExecuteReader(); reader.Read();
        long bytes = 0;
        foreach (var path in new[] { databasePath, databasePath + "-wal" })
            if (File.Exists(path)) bytes = checked(bytes + new FileInfo(path).Length);
        return new(bytes, reader.GetInt64(0), reader.IsDBNull(1) ? null : DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(1)),
            reader.IsDBNull(2) ? null : DateTimeOffset.FromUnixTimeMilliseconds(reader.GetInt64(2)));
    }

    // A restored file can have identical length and timestamps. This identifies
    // a replacement, not writes to the same file or its WAL.
    public (uint Volume, ulong Index)? GetDatabaseFileId() =>
        SourceFileIdentity.TryRead(databasePath) is { } file ? (file.VolumeSerialNumber, file.FileIndex) : null;

    private SqliteConnection Open()
    {
        var connection = new SqliteConnection(connectionString);
        connection.Open();
        return connection;
    }
}

public sealed record LocalDataStatistics(long DatabaseBytes, long RecordCount, DateTimeOffset? OldestRecord, DateTimeOffset? NewestRecord);
