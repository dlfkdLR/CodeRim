using System.Text.Json;
using CodeRim.Core.Domain;
using Microsoft.Data.Sqlite;

namespace CodeRim.Core.Services;

/// <summary>Read-only display metadata. A catalogue entry never changes a task's live state.</summary>
public static partial class CodexActivityCatalogue
{
    private sealed record Thread(string Id, string? Title, string? Name, string? AgentName, string? Cwd, string? ProjectId, string? Parent, int Index = -1);
    public static IReadOnlyList<SessionActivity> Enrich(IReadOnlyList<SessionActivity> sessions, string statePath,
        CancellationToken cancellationToken = default) => Enrich(sessions, statePath, null, cancellationToken);
    public static IReadOnlyList<SessionActivity> Enrich(IReadOnlyList<SessionActivity> sessions, string statePath,
        string? desktopStore, CancellationToken cancellationToken = default)
    {
        var requested = sessions.Where(x => x.Provider == "codex" && x.RemoteHostId is null && ValidId(x.CodexThreadId))
            .Select(x => x.CodexThreadId!).Distinct(StringComparer.OrdinalIgnoreCase).Take(128).ToArray();
        if (requested.Length == 0 || !File.Exists(statePath)) return sessions;
        try
        {
            SqliteReadSafety.ValidateFiles(statePath);
            using var connection = new SqliteConnection(new SqliteConnectionStringBuilder {
                DataSource = statePath, Mode = SqliteOpenMode.ReadOnly, Pooling = false, DefaultTimeout = 1 }.ToString());
            connection.Open(); SqliteReadSafety.Configure(connection, cancellationToken);
            using var transaction = connection.BeginTransaction(deferred: true);
            SqliteReadSafety.ValidateStoredTable(connection, transaction, "threads", "id", "title", "cwd");
            var columns = new HashSet<string>(StringComparer.Ordinal);
            using (var schema = connection.CreateCommand())
            {
                schema.Transaction = transaction; schema.CommandText = "PRAGMA main.table_xinfo('threads')";
                using var reader = schema.ExecuteReader();
                while (reader.Read()) if (reader.GetInt64(6) == 0) columns.Add(reader.GetString(1));
            }
            // Only fixed known stored columns enter the SQL string.
            var name = columns.Contains("name") ? "substr(name,1,161)" : "NULL";
            var nickname = columns.Contains("agent_nickname") ? "substr(agent_nickname,1,161)" : "NULL";
            var source = columns.Contains("source") ? "substr(source,1,8193)" : "NULL";
            var project = columns.Contains("project_id") ? "substr(project_id,1,321)" : "NULL";
            var threads = new Dictionary<string, Thread>(StringComparer.OrdinalIgnoreCase);
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var pending = requested;
            var query = "SELECT id,substr(title,1,161),substr(cwd,1,4097)," + name + "," + nickname + "," + source + "," + project
                + " FROM threads WHERE id IN (";
            using (var command = connection.CreateCommand())
            {
                command.Transaction = transaction;
                for (var depth = 0; depth < 64 && pending.Length > 0; depth++)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    var next = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    BindThreadIds(command, pending, query, ") LIMIT 385");
                    seen.UnionWith(pending);
                    using var reader = command.ExecuteReader();
                    while (reader.Read())
                    {
                        cancellationToken.ThrowIfCancellationRequested();
                        string? Value(int index) => reader.IsDBNull(index) ? null : reader.GetString(index);
                        var id = Value(0); if (!ValidId(id)) continue;
                        var spawn = Spawn(Value(5), id!); var parent = spawn?.Parent;
                        if (!threads.TryAdd(id!, new(id!, Label(Value(1)), Label(Value(3)), Label(Value(4)) ?? spawn?.Nickname, Value(2), Value(6), parent, threads.Count)))
                            throw new InvalidDataException("Ambiguous local thread identity.");
                        if (parent is not null && !seen.Contains(parent)) next.Add(parent);
                    }
                    pending = next.Take(128).ToArray();
                }
            }
            var projects = ProjectNames(connection, transaction, threads.Values.Select(x => x.ProjectId), cancellationToken);
            var titles = DesktopTitles(desktopStore, seen, cancellationToken);
            string Title(string id) => threads.TryGetValue(id, out var thread)
                ? thread.Name ?? titles.GetValueOrDefault(id) ?? thread.Title ?? thread.AgentName ?? "Task " + id[..8]
                : titles.GetValueOrDefault(id) ?? "Task " + id[..8];
#if CODERIM_RUST_ACCOUNTING
            var parents = sessions.Count >= 32 && threads.Count >= 16 && RustAccountingLoadState.IsLoaded
                && (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS()) && threads.Values.Any(t => t.Parent != null)
                ? ResolveParents(threads) : null;
#endif
            string? MainParent(Thread thread)
            {
                var current = thread.Parent;
                if (current == null) return null;
#if CODERIM_RUST_ACCOUNTING
                if (parents != null) return parents[thread.Index];
#endif
                var visited = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { thread.Id };
                for (var depth = 0; current is not null && depth < 64; depth++)
                {
                    if (!visited.Add(current)) return null;
                    if (!threads.TryGetValue(current, out var ancestor) || ancestor.Parent is null) return current;
                    current = ancestor.Parent;
                }
                return null;
            }
            return sessions.Select(session =>
            {
                if (session.Provider != "codex" || session.RemoteHostId is not null || session.CodexThreadId is not { } id
                    || !threads.TryGetValue(id, out var thread)) return session;
                var parent = MainParent(thread);
                var title = Title(id);
                var projectName = thread.ProjectId is { } projectId ? projects.GetValueOrDefault(projectId) : null;
                return session with { Name = projectName ?? ProjectName(thread.Cwd, title), Detail = title,
                    ParentThreadId = parent, ParentThreadTitle = parent is null ? null : Title(parent) };
            }).ToArray();
        }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or SqliteException or ArgumentException
            or InvalidOperationException or FormatException or OverflowException)
        { cancellationToken.ThrowIfCancellationRequested(); return sessions; }
    }

#if CODERIM_RUST_ACCOUNTING
    private static string?[]? ResolveParents(Dictionary<string, Thread> threads)
    {
        var edges = new int[threads.Count];
        var links = new string?[threads.Count];
        foreach (var thread in threads.Values)
        {
            links[thread.Index] = thread.Parent;
            edges[thread.Index] = thread.Parent is null ? -1
                : threads.TryGetValue(thread.Parent, out var parent) ? parent.Index : -2;
        }
        var roots = RustThreadSpawn.RootEdges(edges);
        if (roots is null) return null;
        var result = new string?[roots.Length];
        for (int i = 0; i < result.Length; i++)
            if (roots[i] >= 0) result[i] = links[roots[i]];
        return result;
    }
#endif

    private static bool ValidId(string? value) => Guid.TryParseExact(value, "D", out _);
    // Activity/parent references may use Guid's upper-case spelling while SQLite
    // stores the canonical lower-case spelling. Keep indexed equality lookups;
    // applying lower(id) or NOCASE to the column would force repeated full scans.
    private static string[] LookupIds(IEnumerable<string> ids) => ids
        .SelectMany(id => new[] { id, id.ToLowerInvariant(), id.ToUpperInvariant() }).Distinct(StringComparer.Ordinal).ToArray();
    private static void BindThreadIds(SqliteCommand command, string[] ids, string sql, string tail)
    {
        var lookups = LookupIds(ids);
        if (command.Parameters.Count == lookups.Length)
        {
            for (int i = 0; i < lookups.Length; i++) command.Parameters[i].Value = lookups[i];
            return;
        }
        command.Parameters.Clear();
        var names = new string[lookups.Length];
        for (int i = 0; i < lookups.Length; i++)
        {
            names[i] = "$id" + i;
            command.Parameters.AddWithValue(names[i], lookups[i]);
        }
        command.CommandText = sql + string.Join(",", names) + tail;
    }

    private static string? Label(string? value)
    {
        value = value?.Trim();
        return value is { Length: > 0 and <= 160 } && !value.Any(char.IsControl)
            && value.ToLowerInvariant() is not ("codex" or ".codex" or "unknown project" or "/") ? value : null;
    }
    private static (string Parent, string? Nickname)? Spawn(string? source, string id)
    {
        if (source is not { Length: > 0 and <= 8192 }) return null;
#if CODERIM_RUST_ACCOUNTING
        if (RustAccountingLoadState.IsLoaded && (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS())
            && RustThreadSpawn.TryRead(source, out string? parentId, out string? agent))
            return ValidId(parentId) && !string.Equals(parentId, id, StringComparison.OrdinalIgnoreCase)
                ? (parentId!, Label(agent)) : null;
#endif
        try
        {
            using var json = JsonDocument.Parse(source, new JsonDocumentOptions { MaxDepth = 16 });
            if (json.RootElement.ValueKind != JsonValueKind.Object || !json.RootElement.TryGetProperty("subagent", out var subagent)
                || subagent.ValueKind != JsonValueKind.Object || !subagent.TryGetProperty("thread_spawn", out var spawn)
                || spawn.ValueKind != JsonValueKind.Object || !spawn.TryGetProperty("parent_thread_id", out var parent)
                || parent.ValueKind != JsonValueKind.String) return null;
            var result = parent.GetString();
            var nickname = spawn.TryGetProperty("agent_nickname", out var value) && value.ValueKind == JsonValueKind.String ? Label(value.GetString()) : null;
            return ValidId(result) && !string.Equals(result, id, StringComparison.OrdinalIgnoreCase) ? (result!, nickname) : null;
        }
        catch (JsonException) { return null; }
    }
}
