using System.Globalization;
using System.Collections.Concurrent;
using System.Diagnostics;
using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;

namespace CodeRim.Core.Services;

public sealed class UsageScanner
{
    public const int MaximumSourceCount = 50_000;
    public const int MaximumEventCount = 1_000_000;
    public const int MaximumEventsPerSource = 500_000;
    public const long MaximumSourceBytes = 512L * 1_024 * 1_024;
    public const long MaximumBytesPerScan = 4L * 1_024 * 1_024 * 1_024;
    public const long MaximumTotalSourceBytes = 32L * 1_024 * 1_024 * 1_024;
    /// A work budget per scan, not a hard deadline: it includes discovery, no new source starts after it,
    /// and MaximumSourceBytes bounds how far the source in progress can run past it.
    public static readonly TimeSpan MaximumScanDuration = TimeSpan.FromSeconds(30);

    private readonly IReadOnlyList<string> roots;
    private string provider = "codex";
    private byte[]? projectKey;
    private readonly bool requireCompleteSources;
    private readonly Dictionary<string, CachedFile> cache = new(StringComparer.OrdinalIgnoreCase);
    private static long contentVersions;
    private long contentVersion = Interlocked.Increment(ref contentVersions);
    private readonly ConcurrentQueue<string> invalidatedPaths = new();
    private readonly int maximumSourceCount;
    private readonly UsageScanBudget budget;
    private readonly long maximumTotalSourceBytes;
    private readonly TimeSpan maximumScanDuration;
    private readonly Action<string>? sourceParsed;
    private int invalidationGeneration;
    private int appliedInvalidationGeneration;

    public UsageScanner(IEnumerable<string>? roots = null)
        : this(
            roots,
            MaximumSourceCount,
            MaximumEventCount,
            MaximumEventsPerSource,
            MaximumSourceBytes,
            MaximumBytesPerScan,
            MaximumScanDuration,
            MaximumTotalSourceBytes)
    {
    }

    public UsageScanner(string provider, IEnumerable<string>? roots = null, byte[]? projectKey = null, bool requireCompleteSources = false) : this(roots ?? DefaultRoots(provider))
    {
        if (provider is not ("codex" or "claude")) throw new ArgumentException("Unknown local provider", nameof(provider));
        this.provider = provider;
        this.projectKey = projectKey;
        this.requireCompleteSources = requireCompleteSources;
    }

    internal UsageScanner(
        IEnumerable<string>? roots,
        int maximumSourceCount,
        int maximumEventCount,
        int maximumEventsPerSource,
        long maximumSourceBytes,
        long maximumBytesPerScan,
        TimeSpan maximumScanDuration,
        long maximumTotalSourceBytes = MaximumTotalSourceBytes,
        Action<string>? sourceParsed = null)
    {
        this.roots = (roots ?? DefaultRoots()).Select(Path.GetFullPath).ToArray();
        this.sourceParsed = sourceParsed;
        this.maximumSourceCount = Math.Max(1, maximumSourceCount);
        var sourceBytes = Math.Max(CodexJsonlParser.MaximumLineBytes + 1L, maximumSourceBytes);
        budget = new(sourceBytes, Math.Max(sourceBytes, maximumBytesPerScan),
            Math.Max(1, maximumEventCount), Math.Max(1, maximumEventsPerSource));
        this.maximumTotalSourceBytes = Math.Max(sourceBytes, maximumTotalSourceBytes);
        this.maximumScanDuration = maximumScanDuration > TimeSpan.Zero
            ? maximumScanDuration
            : TimeSpan.FromSeconds(1);
    }

    public static IReadOnlyList<string> DefaultRoots(string provider = "codex")
    {
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        if (provider == "claude") return [Path.Combine(Environment.GetEnvironmentVariable("CLAUDE_CONFIG_DIR") ?? Path.Combine(profile, ".claude"), "projects")];
        var codex = CodexHomeDirectory.Resolve(Environment.GetEnvironmentVariable("CODEX_HOME"), profile);
        return
        [
            Path.Combine(codex, "sessions"),
            Path.Combine(codex, "archived_sessions")
        ];
    }

    public Task<ScanResult> ScanAsync(
        WeekStart weekStart,
        CancellationToken cancellationToken = default) =>
        Task.Run(() => Scan(weekStart, DateTimeOffset.Now, cancellationToken), cancellationToken);

    internal Task<ScanResult> ScanAsync(
        WeekStart weekStart,
        DateTimeOffset now,
        CancellationToken cancellationToken = default) =>
        Task.Run(() => Scan(weekStart, now, cancellationToken), cancellationToken);

    public void InvalidateCachedSources() => Interlocked.Increment(ref invalidationGeneration);

    public void InvalidateCachedSource(string path)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        invalidatedPaths.Enqueue(Path.GetFullPath(path));
    }

    internal ScanResult Scan(
        WeekStart weekStart,
        DateTimeOffset now,
        CancellationToken cancellationToken = default)
    {
        var startingCount = cache.Count;
        KeyValuePair<string, CachedFile>[]? originalFiles = null;
        // Warm scans only compare file stamps. Save the original owners on the
        // first potential mutation so cancellation and repeated paths keep the same version rules.
        void BeforeCacheChange()
        {
            if (startingCount != 0) originalFiles ??= cache.ToArray();
        }
        var currentInvalidationGeneration = Volatile.Read(ref invalidationGeneration);
        if (currentInvalidationGeneration != appliedInvalidationGeneration)
        {
            BeforeCacheChange();
            cache.Clear();
            while (invalidatedPaths.TryDequeue(out _))
            {
            }
            appliedInvalidationGeneration = currentInvalidationGeneration;
        }
        else
        {
            while (invalidatedPaths.TryDequeue(out var invalidatedPath))
            {
                BeforeCacheChange();
                cache.Remove(invalidatedPath);
            }
        }

        var scanStartedAt = Stopwatch.GetTimestamp();
        var discovery = UsageSourceDiscovery.Discover(roots, requireCompleteSources, maximumSourceCount, budget.SourceBytes, maximumTotalSourceBytes, cancellationToken);
        var sources = discovery.Sources;
        var partial = discovery.ResourceLimitReached;
        // Gaps no record marks: something not read at all. A file read in part marks its records instead
        // (below), so only the ranges holding them are partial.
        var gaps = partial;
        var hasMoreWork = false;
        var resourceLimitReached = discovery.ResourceLimitReached;
        var scannedBytes = 0L;

        if (cache.Count > 0 && !HasSameSourcePaths(sources))
        {
            var activePaths = new HashSet<string>(sources, cache.Comparer);
            foreach (var stale in cache.Keys.Where(path => !activePaths.Contains(path)).ToArray())
            {
                BeforeCacheChange();
                cache.Remove(stale);
            }
        }
        var cachedEventCount = cache.Values.Sum(value => value.Events.Count + (value.Details?.Attachments.Count ?? 0));

        foreach (var source in sources)
        {
            cancellationToken.ThrowIfCancellationRequested();
            try
            {
                var before = FileStamp.Read(source);
                if (cache.TryGetValue(source, out var cached) && cached.Stamp == before)
                {
                    partial |= cached.Partial; gaps |= cached.Partial && cached.Events.Count == 0;
                    continue;
                }

                var previousEventCount = (cached?.Events.Count ?? 0) + (cached?.Details?.Attachments.Count ?? 0);
                var retainedEventCount = cachedEventCount - previousEventCount;
                var capacity = budget.Capacity(before.Length, scannedBytes, retainedEventCount,
                    scannedBytes > 0 && Stopwatch.GetElapsedTime(scanStartedAt) >= maximumScanDuration);
                if (capacity == UsageScanBudget.Deferred)
                {
                    hasMoreWork = true;
                    break;
                }
                if (capacity <= 0)
                {
                    BeforeCacheChange();
                    cache.Remove(source);
                    cachedEventCount = retainedEventCount;
                    partial = gaps = true;
                    resourceLimitReached = true;
                    if (capacity == UsageScanBudget.Oversized) continue;
                    break;
                }

                var parsed = UsageSourceReader.Read(source, capacity,
                    before.Length,
                    provider, projectKey, requireCompleteSources, cancellationToken);
                scannedBytes += before.Length;
                if (parsed.ResourceLimitReached)
                {
                    BeforeCacheChange();
                    cache.Remove(source);
                    cachedEventCount = retainedEventCount;
                    partial = gaps = true;
                    resourceLimitReached = true;
                    break;
                }

                sourceParsed?.Invoke(source);
                var after = FileStamp.Read(source);
                var changed = before != after;
                var sameFile = parsed.Identity == SourceFileIdentity.TryRead(source);
                if (changed)
                {
                    // A writer may append while we parse a frozen prefix. Keep a
                    // verified prefix useful, and retry its tail on the next scan.
                    hasMoreWork = true;
                    partial = gaps = true;
                    var canVerify = budget.CanVerify(before.Length, after.Length, scannedBytes,
                        after.CreationTimeTicks == before.CreationTimeTicks);
                    if (canVerify && sameFile)
                    {
                        scannedBytes += before.Length;
                        sameFile = UsageSourceReader.VerifyPrefix(source, before.Length, parsed, cancellationToken);
                    }
                    else sameFile = false;
                }
                if (!sameFile || parsed.PrefixHash is null)
                {
                    BeforeCacheChange();
                    cache.Remove(source);
                    cachedEventCount = retainedEventCount;
                    partial = gaps = true;
                    hasMoreWork = true;
                    continue;
                }


                // A file read only in part (a baseline that could not be confirmed, a missing or decreasing counter,
                // a malformed accounting row) marks what it did yield. The mark is stored with each record, so the
                // periods they fall in stay partial after the file is gone; the file's own flag lasts only as long
                // as the file.
                var yielded = parsed.UncountedUsage ? parsed.Events.Select(e => e.Repaired ? e : e with { Repaired = true }).ToList() : parsed.Events;
                BeforeCacheChange();
                cache[source] = new CachedFile(before, yielded, parsed.Partial, parsed.Details);
                cachedEventCount = retainedEventCount + parsed.Events.Count + (parsed.Details?.Attachments.Count ?? 0);
                partial |= parsed.Partial; gaps |= parsed.Partial && parsed.Events.Count == 0;
            }
            catch (Exception error) when (error is IOException
                                          or UnauthorizedAccessException
                                          or System.Security.SecurityException)
            {
                BeforeCacheChange();
                cache.Remove(source);
                cachedEventCount = cache.Values.Sum(value => value.Events.Count + (value.Details?.Attachments.Count ?? 0));
                partial = gaps = true;
            }
        }

        var events = MergeEvents(out var mergeCapped);
        partial |= mergeCapped;
        gaps |= mergeCapped;
        resourceLimitReached |= mergeCapped;
        if (startingCount != cache.Count
            || originalFiles is not null && originalFiles.Any(entry => !cache.TryGetValue(entry.Key, out var current) || !ReferenceEquals(current, entry.Value)))
            contentVersion = Interlocked.Increment(ref contentVersions);
        // Attachments become visible as their time arrives, which changes the stored sessions too.
#if CODERIM_RUST_ACCOUNTING
        var dueAttachments = 0;
        var codexSessions = provider == "claude" ? [] : VisibleCodexSessions(now, out dueAttachments);
#else
        var dueAttachments = provider == "claude" ? 0 : cache.Values.Sum(x => x.Details?.Attachments.Count(a => a.OccurredAt <= now) ?? 0);
        var codexSessions = provider == "claude" ? [] : cache.Values.Where(x => x.Details is not null).Select(x => x.Details! with {
            Attachments = x.Details!.Attachments.Where(a => a.OccurredAt <= now).ToArray() }).ToArray();
#endif
        var snapshot = UsageAggregation.Aggregate(events, now, weekStart, partial || hasMoreWork, sourcesPartial: gaps || hasMoreWork);
        var status = resourceLimitReached
            ? "Local session data limit reached"
            : hasMoreWork
                ? "Importing local history…"
                : snapshot.Quality switch
                {
                    DataQuality.Exact => snapshot.UpdatedAt is null ? "No Codex usage found" : "Updated just now",
                    DataQuality.Partial => snapshot.UpdatedAt is null ? "No Codex usage found" : "Updated just now",
                    DataQuality.Unavailable => sources.Count == 0 ? "Codex sessions not found" : "No Codex usage found",
                    _ => "Unable to read local usage"
                };
        return new ScanResult(snapshot, sources.Count, status.Replace("Codex", provider == "claude" ? "Claude Code" : "Codex", StringComparison.Ordinal), hasMoreWork) { Events = events,
            ContentVersion = contentVersion.ToString(CultureInfo.InvariantCulture) + ":" + dueAttachments.ToString(CultureInfo.InvariantCulture),
            Sessions = provider == "claude" ? ClaudeSessions(events) : codexSessions };
    }

#if CODERIM_RUST_ACCOUNTING
    private CachedFile[] lastMergedSources = [];
    private UsageEvent[]? lastOriginalEvents;
    private WeakReference<UsageEvent[]>? lastMergedEvents;
    private bool lastMergeCapped;

    private bool HasSameMergeSources()
    {
        if (lastMergedSources.Length != cache.Count) return false;
        var index = 0;
        foreach (var file in cache.Values)
            if (!ReferenceEquals(file, lastMergedSources[index++])) return false;
        return true;
    }
#endif

    private bool HasSameSourcePaths(List<string> sources)
    {
        if (cache.Count != sources.Count) return false;
        int index = 0;
        // Discovery is sorted. An unchanged cache often already has that order.
        // Different orders and repeated paths go through normal set membership.
        foreach (var path in cache.Keys)
            if (!cache.Comparer.Equals(path, sources[index++])) return false;
        return true;
    }

    private List<UsageEvent> MergeEvents(out bool capped)
    {
#if CODERIM_RUST_ACCOUNTING
        // The source records are replaced after a reparse. Include order because the
        // first copy supplies metadata, even if the set of files stays the same.
        if (HasSameMergeSources())
        {
            var retained = lastOriginalEvents;
            if (retained is not null || (lastMergedEvents is not null && lastMergedEvents.TryGetTarget(out retained)))
            {
                capped = lastMergeCapped;
                return new List<UsageEvent>(retained);
            }
        }
        bool synthesized = false;
#endif
        capped = false;
        var merged = new Dictionary<string, UsageEvent>(StringComparer.Ordinal);
        foreach (var cached in cache.Values)
        {
            foreach (var usageEvent in cached.Events)
            {
                if (provider == "claude")
                {
                    if (merged.TryGetValue(usageEvent.EventKey, out var claudeExisting))
                    {
#if CODERIM_RUST_ACCOUNTING
                        var revision = WindowsUsageMerge.Claude(claudeExisting, usageEvent, reuseUnchangedOwner: true);
                        synthesized |= !ReferenceEquals(revision, claudeExisting) && !ReferenceEquals(revision, usageEvent);
                        merged[usageEvent.EventKey] = revision;
#else
                        merged[usageEvent.EventKey] = ClaudeJsonlParser.Merge(claudeExisting, usageEvent);
#endif
                    }
                    else merged.Add(usageEvent.EventKey, usageEvent);
                    continue;
                }
                if (merged.TryGetValue(usageEvent.EventKey, out var existing))
                {
#if CODERIM_RUST_ACCOUNTING
                    var revision = WindowsUsageMerge.Codex(existing, usageEvent);
                    synthesized |= !ReferenceEquals(revision, existing);
                    merged[usageEvent.EventKey] = revision;
#else
                    existing = existing with { Repaired = existing.Repaired || usageEvent.Repaired };
                    if (existing.Usage.InputTokens == usageEvent.Usage.InputTokens
                        && existing.Usage.CachedInputTokens == usageEvent.Usage.CachedInputTokens
                        && existing.Usage.OutputTokens == usageEvent.Usage.OutputTokens)
                        existing = existing with {
                            Usage = existing.Usage.CacheWriteInputTokens is null && usageEvent.Usage.CacheWriteInputTokens is not null ? usageEvent.Usage : existing.Usage,
                            PricingContext = usageEvent.PricingContext ?? existing.PricingContext };
                    merged[usageEvent.EventKey] = existing;
#endif
                    continue;
                }

                if (merged.Count >= budget.TotalEvents)
                {
                    capped = true;
                    break;
                }

                merged.Add(usageEvent.EventKey, usageEvent);
            }
        }

        var events = merged.Values.Take(budget.TotalEvents).ToList();
#if CODERIM_RUST_ACCOUNTING
        lastMergedSources = cache.Values.ToArray();
        // The parsed files already own unmodified records. Retain their order across
        // collections, but let a collection reclaim materialized mixed revisions.
        var snapshot = events.ToArray();
        lastOriginalEvents = synthesized ? null : snapshot;
        if (!synthesized) lastMergedEvents = null;
        else if (lastMergedEvents is null) lastMergedEvents = new(snapshot);
        else lastMergedEvents.SetTarget(snapshot);
        lastMergeCapped = capped;
#endif
        return events;
    }

    internal static SessionDetails[] ClaudeSessions(List<UsageEvent> events) =>
#if CODERIM_RUST_ACCOUNTING
        RustClaudeScanSessions.Project(events);
#else
        events.GroupBy(x => x.SessionId, StringComparer.Ordinal).Select(group =>
        {
            var named = group.Where(x => x.ProjectId != "unknown").OrderByDescending(x => x.OccurredAt)
                .ThenBy(x => x.Project, StringComparer.Ordinal).FirstOrDefault();
            return new SessionDetails(group.Key, group.Select(x => x.ImportParentSessionId).FirstOrDefault(x => x is not null), []) { StartedAt = group.Min(x => x.OccurredAt),
                ProjectName = named?.Project, ProjectObservedAt = named?.OccurredAt };
        }).ToArray();
#endif

#if CODERIM_RUST_ACCOUNTING
    private SessionDetails[] VisibleCodexSessions(DateTimeOffset now, out int observations)
    {
        observations = 0;
        if (cache.Count == 0) return [];
        var result = new SessionDetails[cache.Count];
        var used = 0;
        foreach (var file in cache.Values)
        {
            if (file.Details is not { } details) continue;
            var attachments = details.Attachments.Count == 0 ? [] : file.VisibleAttachments(now.UtcTicks);
            result[used++] = details with { Attachments = attachments };
            observations = checked(observations + attachments.Length);
        }
        if (used != result.Length) Array.Resize(ref result, used);
        return result;
    }
#endif

    private sealed record CachedFile(FileStamp Stamp, IReadOnlyList<UsageEvent> Events, bool Partial, SessionDetails? Details)
    {
#if CODERIM_RUST_ACCOUNTING
        // Replacing or invalidating this file drops its visibility window with it.
        private RustCodexAttachments? visibility;

        internal AttachmentObservation[] VisibleAttachments(long now)
        {
            var source = Details!.Attachments;
            if (source.Count == 0) return [];
            var current = Volatile.Read(ref visibility);
            if (current is null || !current.Contains(now))
            {
                current = RustCodexAttachments.Select(source, now);
                Volatile.Write(ref visibility, current);
            }
            return current.Materialize(source);
        }
#endif
    }
    private readonly record struct FileStamp(long Length, long LastWriteTicks, long CreationTimeTicks)
    {
        public static FileStamp Read(string path)
        {
            var info = new FileInfo(path);
            return new FileStamp(info.Length, info.LastWriteTimeUtc.Ticks, info.CreationTimeUtc.Ticks);
        }
    }

}
