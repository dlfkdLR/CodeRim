using System.Buffers;
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

public sealed record DashboardEntityGroup(string Id, IEnumerable<UsageEvent> Events, long Total, DateTimeOffset LastActivity, long Sessions);

public static class DashboardEntityGroups
{
    public static IEnumerable<DashboardEntityGroup> Build(UsageEvent[] events, bool projects)
    {
#if CODERIM_RUST_ACCOUNTING
        if (events.Length is >= 64 and <= 1_000_000 && TryProject(events, projects) is { } groups) return groups;
#endif
        return events.GroupBy(row => projects ? row.ProjectId : row.SessionId)
            .Select(group => new DashboardEntityGroup(group.Key, group,
                group.Aggregate(TokenUsage.Zero, (sum, row) => sum.Add(row.Usage)).TotalTokens,
                group.Max(row => row.OccurredAt), group.Select(row => row.SessionId).Distinct(StringComparer.Ordinal).LongCount()));
    }

#if CODERIM_RUST_ACCOUNTING
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Event(long Ticks, long Input, long Output, int Group, int Session);
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Group(long Total, int Start, int Count, int Latest, int Sessions);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_entity_groups_v1", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern unsafe int Project(Event* input, nuint count, Group* groups, nuint groupCount, int* members, nuint capacity, nuint sessionCount);

    private static int Index(Dictionary<string, int> keys, string key)
    {
        ref int id = ref CollectionsMarshal.GetValueRefOrAddDefault(keys, key, out bool exists);
        if (!exists) id = keys.Count - 1;
        return id;
    }

    private static unsafe DashboardEntityGroup[]? TryProject(UsageEvent[] events, bool projects)
    {
        var sessions = new Dictionary<string, int>(StringComparer.Ordinal);
        var groups = projects ? new Dictionary<string, int>(StringComparer.Ordinal) : sessions;
        bool pooled = events.Length <= 65_536;
        var input = pooled ? ArrayPool<Event>.Shared.Rent(events.Length) : new Event[events.Length];
        var members = pooled ? ArrayPool<int>.Shared.Rent(events.Length) : new int[events.Length];
        try
        {
            for (int i = 0; i < events.Length; i++)
            {
                var row = events[i];
                if (row?.SessionId is null || projects && row.ProjectId is null) return null;
                int session = Index(sessions, row.SessionId);
                int group = projects ? Index(groups, row.ProjectId) : session;
                input[i] = new(row.OccurredAt.UtcTicks, row.Usage.InputTokens, row.Usage.OutputTokens, group, session);
            }
            RustAccountingLibrary.EnsureResolverInstalled();
            var summaries = new Group[groups.Count];
            fixed (Event* rows = input)
            fixed (Group* summary = summaries)
            fixed (int* indices = members)
                if (Project(rows, (nuint)events.Length, summary, (nuint)summaries.Length, indices, (nuint)events.Length, (nuint)sessions.Count) != 1)
                    throw new InvalidDataException("Could not project Windows dashboard entity groups.");

            var ordered = new UsageEvent[events.Length];
            for (int i = 0; i < ordered.Length; i++) ordered[i] = events[members[i]];
            var output = new DashboardEntityGroup[summaries.Length];
            foreach (var (key, index) in groups)
            {
                var group = summaries[index];
                output[index] = new(key, new ArraySegment<UsageEvent>(ordered, group.Start, group.Count), group.Total,
                    events[group.Latest].OccurredAt, group.Sessions);
            }
            return output;
        }
        finally
        {
            if (pooled)
            {
                ArrayPool<Event>.Shared.Return(input);
                ArrayPool<int>.Shared.Return(members);
            }
        }
    }
#endif
}
