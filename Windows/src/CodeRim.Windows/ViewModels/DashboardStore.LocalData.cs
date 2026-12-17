using System.IO;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Windows.ViewModels;

internal sealed partial class DashboardStore
{
    internal Dictionary<string, int> SourceCounts { get; } = new(StringComparer.Ordinal);
    internal Dictionary<string, LocalDataStatistics> DataStatistics { get; } = new(StringComparer.Ordinal);
    internal Dictionary<string, string> DataOperationMessages { get; } = new(StringComparer.Ordinal);
    internal HashSet<string> RebuildingProviders { get; } = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Task> localDataTasks = new(StringComparer.Ordinal);
    private readonly Dictionary<string, bool> localDataClearOperations = new(StringComparer.Ordinal);
    internal bool LocalDataBusy(string id) => localRefreshing || RebuildingProviders.Contains(id);

    internal Task RebuildStatisticsAsync(string id) => StartLocalDataOperation(id, clear: false);
    internal Task ClearLocalHistoryAsync(string id) => StartLocalDataOperation(id, clear: true);
    private Task StartLocalDataOperation(string id, bool clear)
    {
        if (disposed || Synthetic || !scanners.ContainsKey(id)) return Task.CompletedTask;
        if (localDataTasks.TryGetValue(id, out var active)) return localDataClearOperations[id] == clear ? active
            : Task.FromException(new InvalidOperationException("A different local data operation is already running."));
        var epoch = LocalAnalyticsEpochs.GetValueOrDefault(id) + 1;
        LocalAnalyticsEpochs[id] = epoch; AnalyticsSources.Remove(id);
        RebuildingProviders.Add(id);
        DataOperationMessages[id] = clear ? "Clearing local history…" : "Rebuilding statistics…";
        var task = RunLocalDataOperationAsync(id, clear, epoch); localDataTasks[id] = task; localDataClearOperations[id] = clear; Changed(); return task;
    }
    private sealed class ClearPublicationException(Exception inner) : IOException("Could not publish cleared usage.", inner);

    private void RefreshPendingClear(object? sender, EventArgs args)
    {
        if (disposed) return;
        lock (companionWriteLock)
        {
            if (clearedCompanionProvider is null)
            {
                pendingClearSnapshot = CreateCompanionSnapshot(DateTimeOffset.Now);
                return;
            }
        }
        // The file has already been published. Apply the new provider selection
        // with the cleared usage still masked until the dispatcher resumes.
        TryPersist();
    }

    private void PublishClearedUsage(string id, CancellationToken cancellation)
    {
        lock (companionWriteLock)
        {
            cancellation.ThrowIfCancellationRequested();
            var snapshot = pendingClearSnapshot ?? throw new InvalidOperationException();
            var empty = CompanionFile.Local(UsageSnapshot.Empty, snapshot.GeneratedAt);
            var providers = snapshot.Providers.Select(p => p.Id == id ? p with { LocalUsage = empty } : p).ToArray();
            try { CompanionFile.Write(snapshot with { Providers = providers }); }
            catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException
                or System.Text.Json.JsonException or System.Security.SecurityException)
            { throw new ClearPublicationException(error); }
            // An intervening remote refresh must not undo this write while the
            // dispatcher's local state still reflects the previous reading.
            clearedCompanionProvider = id;
        }
    }

    private async Task RunLocalDataOperationAsync(string id, bool clear, long epoch)
    {
        await Task.Yield(); // Register the shared task before any synchronous completion.
        var entered = false; var committed = false;
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token);
        cancellation.CancelAfter(TimeSpan.FromMinutes(2));
        try
        {
            await refreshLock.WaitAsync(cancellation.Token).ConfigureAwait(true); entered = true;
            if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
            if (clear)
            {
                generations[id] = Generation(id) + 1;
                var cutoff = DateTimeOffset.Now;
                // Before the write, not after it succeeds: if what follows is cancelled or fails, the next
                // refresh must read the database again rather than republish the numbers held in memory.
                storedScans.Remove(id);
                // A new CLI reader must never see the old totals after commit, even
                // if the app exits before the dispatcher resumes. refreshLock admits
                // just one clear. No live account or UI state crosses to the worker.
                pendingClearSnapshot = CreateCompanionSnapshot(cutoff);
                settings.SettingsChanged += RefreshPendingClear;
                try
                {
                    await Task.Run(() => repository.Clear(id, cutoff, () => PublishClearedUsage(id, cancellation.Token)),
                        cancellation.Token).ConfigureAwait(true);
                    committed = true;
                }
                finally
                {
                    settings.SettingsChanged -= RefreshPendingClear;
                    pendingClearSnapshot = null;
                    var published = clearedCompanionProvider == id;
                    clearedCompanionProvider = null;
                    // A rejected SQLite COMMIT leaves the history intact. Rebuild
                    // from current account ownership, never restore an old file.
                    if (!committed && published) TryPersist();
                }
                if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
                scanners[id].InvalidateCachedSources(); Usage[id] = UsageSnapshot.Empty; Events.Remove(id); SessionDetails.Remove(id);
                if (id == "codex") CodexAnalyticsLabels = new Dictionary<string, CodexAnalyticsLabel>(StringComparer.OrdinalIgnoreCase);
                DataStatistics.Remove(id);
                PublishLocalAnalyticsRead(id, DateTimeOffset.Now, epoch, maintenance: true);
                var clearStatistics = await Task.Run(() => repository.Statistics(id), lifetime.Token).ConfigureAwait(true);
                if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
                DataStatistics[id] = clearStatistics;
                DataOperationMessages[id] = "Local history cleared."; return;
            }
            // A separate scanner preserves the last usable cache until a complete,
            // bounded read can atomically replace derived records.
            var scanner = new UsageScanner(id, projectKey: projectKey, requireCompleteSources: true);
            ScanResult? scan = null;
            for (var pass = 0; pass < 4; pass++)
            {
                scan = await scanner.ScanAsync(settings.Current.WeekStart, cancellation.Token).ConfigureAwait(true);
                if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
                if (!scan.HasMoreWork) break;
            }
            if (scan is not null) SourceCounts[id] = scan.SourceCount;
            if (scan is null || scan.SourceCount == 0 || scan.Events.Count == 0 || scan.HasMoreWork || scan.Snapshot.Quality == DataQuality.Partial)
            {
                DataOperationMessages[id] = scan?.SourceCount == 0 ? "No session files found. Existing statistics were retained."
                    : scan?.Events.Count == 0 ? "No usable usage records found. Existing statistics were retained."
                    : "Some session files could not be fully read. Existing statistics were retained.";
                return;
            }
            cancellation.Token.ThrowIfCancellationRequested();
            // As above: a rebuild whose follow-up is cancelled (the two-minute deadline) or fails leaves the next
            // refresh to re-read the rebuilt database, never to reuse the events from before it.
            storedScans.Remove(id);
            var events = await Task.Run(() => repository.RebuildForAggregation(id, scan.Events, scan.Sessions), cancellation.Token).ConfigureAwait(true);
            committed = true;
            if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
            var labels = id == "codex" ? await Task.Run(() => ReadAnalyticsLabels(events, cancellation.Token), cancellation.Token).ConfigureAwait(true) : null;
            if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
            var sessions = repository.ReadSessionDetails(id);
            var statistics = await Task.Run(() => repository.Statistics(id), lifetime.Token).ConfigureAwait(true);
            if (!CanPublishLocalAnalytics(id, epoch, maintenance: true)) return;
            var through = DateTimeOffset.Now;
            // A rebuild's strict validation must not change ordinary incremental
            // reads. Discard the old cache but restore its tolerant source policy.
            scanners[id] = new UsageScanner(id, projectKey: projectKey); SourceCounts[id] = scan.SourceCount;
            Events[id] = events; SessionDetails[id] = sessions;
            if (labels is not null) CodexAnalyticsLabels = labels;
            // A rebuild reads every source completely; only marked records can make a range partial.
            Usage[id] = UsageAggregation.Aggregate(events, through, settings.Current.WeekStart, partial: false);
            DataStatistics[id] = statistics;
            PublishLocalAnalyticsRead(id, through, epoch, maintenance: true);
            DataOperationMessages[id] = "Statistics rebuilt."; Persist();
        }
        catch (ClearPublicationException)
        { DataOperationMessages[id] = "Local history was not cleared. The companion snapshot could not be saved."; }
        catch (OperationCanceledException)
        { DataOperationMessages[id] = committed ? "Local data updated. Refresh to reload the summary." : "The operation was interrupted. Existing statistics were retained."; }
        catch (Exception error) when (IsUnreadableHistory(error) || error is IOException or UnauthorizedAccessException
            or System.Security.SecurityException or Microsoft.Data.Sqlite.SqliteException)
        {
            if (!committed && IsUnreadableHistory(error)) MarkHistoryUnreadable(id);
            DataOperationMessages[id] = committed ? "Local data updated. The summary could not be refreshed." : "Local data could not be updated. Existing statistics were retained.";
        }
        finally
        {
            if (entered) refreshLock.Release(); RebuildingProviders.Remove(id); localDataTasks.Remove(id); localDataClearOperations.Remove(id); Changed();
            if (entered && pendingRefresh && !disposed) _ = RefreshLocalAsync();
        }
    }
}
