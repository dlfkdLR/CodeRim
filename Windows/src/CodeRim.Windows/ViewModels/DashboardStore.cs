using System.ComponentModel;
using System.IO;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

namespace CodeRim.Windows.ViewModels;

internal sealed partial class DashboardStore : INotifyPropertyChanged, IDisposable
{
    private readonly AppSettingsStore settings;
    private readonly ProviderConnections connections;
    private readonly UsageRepository repository;
    private readonly byte[] projectKey;
    private readonly Dictionary<string, UsageScanner> scanners = new(StringComparer.Ordinal);
    private readonly SemaphoreSlim refreshLock = new(1, 1);
    private readonly SemaphoreSlim remoteSlots = new(4, 4);
    private readonly CancellationTokenSource lifetime = new();
    private readonly Dictionary<string, Task> remoteTasks = new(StringComparer.Ordinal);
    private readonly Dictionary<string, DateTimeOffset> lastRefresh = new(StringComparer.Ordinal);
    private bool pendingRefresh;
    private bool localRefreshing;
    private Task? localScanTask;
    private Task? activityTask;
    private bool disposed;
    private readonly Dictionary<string, string?> scopes = new(StringComparer.Ordinal);
    private readonly Dictionary<string, (string Version, (uint Volume, ulong Index)? File, bool HasMoreWork)> storedScans = new(StringComparer.Ordinal);
    private DateTimeOffset labelsReadAt;
    private readonly Dictionary<string, int> generations = new(StringComparer.Ordinal);
    private int Generation(string id) => generations.GetValueOrDefault(id);
    internal Dictionary<string, AnalyticsSourceFrame> AnalyticsSources { get; } = new(StringComparer.Ordinal);
    internal Dictionary<string, long> LocalAnalyticsEpochs { get; } = new(StringComparer.Ordinal);
    internal bool IsLocalReading => localRefreshing;
    public Dictionary<string, UsageSnapshot> Usage { get; } = new(StringComparer.Ordinal);
    public Dictionary<string, IReadOnlyList<UsageEvent>> Events { get; } = new(StringComparer.Ordinal);
    public Dictionary<string, IReadOnlyList<SessionDetails>> SessionDetails { get; } = new(StringComparer.Ordinal);
    internal IReadOnlyDictionary<string, CodexAnalyticsLabel> CodexAnalyticsLabels { get; set; } = new Dictionary<string, CodexAnalyticsLabel>(StringComparer.OrdinalIgnoreCase);
    public Dictionary<string, ProviderReading> Readings { get; } = new(StringComparer.Ordinal);
    public HashSet<string> RefreshingProviders { get; } = new(StringComparer.Ordinal);
    public IReadOnlyList<SessionActivity> Sessions { get; private set; } = [];
    public bool IsRefreshing => localRefreshing || RebuildingProviders.Count > 0 || RefreshingProviders.Count > 0;
    private string localStatus = "Reading local usage…";
    private bool snapshotWriteFailed;
    private readonly HashSet<string> rejectedQuotaWrites = new(StringComparer.Ordinal);
    public string Status => snapshotWriteFailed || rejectedQuotaWrites.Count > 0
        ? "The latest reading could not be saved. Retry refresh." : localStatus;
    public event PropertyChangedEventHandler? PropertyChanged;
    public event Action<ProviderReading>? ReadingUpdated;
    public event Action<SessionActivity>? SessionAttentionRequested;
    public bool Synthetic { get; }
    private readonly ClaudeIntegrationHost claudeHost;
    internal ClaudeIntegration Claude => claudeHost.Integration;
    internal bool ClaudeAvailable => OwnedProviderAccess.Enabled && !Synthetic
        ? settings.Current.EnabledProviders.Contains("claude", StringComparer.Ordinal) && connections.SelectedAccount("claude") is not null
        : Claude.Available;
    internal string[] AvailableUsageProviders => ClaudeAvailable ? ["codex", "claude"] : ["codex"];
    private string[] ReadableProviders => settings.Current.EnabledProviders.Where(id => id is not ("codex" or "claude"))
        .Concat(AvailableUsageProviders).Distinct(StringComparer.Ordinal).ToArray();
    private bool CanReadProvider(string id) => id == "codex" || (id == "claude" ? ClaudeAvailable : settings.Current.EnabledProviders.Contains(id, StringComparer.Ordinal));
    private string? claudeAvailabilityKey;
    internal void StartClaudePolling() => claudeHost.Start();
    private void ClaudeChanged()
    {
        if (disposed) return;
        var next = ClaudeAvailable ? OwnedProviderAccess.Enabled && !Synthetic ? connections.SelectedAccount("claude")?.Identity.Id : Claude.Account?.Id : null;
        if (next != claudeAvailabilityKey)
        {
            claudeAvailabilityKey = next; InvalidateAccount("claude");
            if (next is not null) { _ = RefreshLocalAsync(); _ = RefreshProviderAsync("claude"); }
        }
        Changed();
    }
    internal ProfileUsageStore ProfileHistory { get; }
    public MobileConnectionStore Mobile { get; }
    public DashboardStore(AppSettingsStore settings, CredentialVault vault, bool synthetic = false, ProviderConnections? providerConnections = null, ProfileUsageStore? profileHistory = null, UsageRepository? usageRepository = null, ClaudeIntegration? claudeIntegration = null)
    {
        this.settings = settings; Synthetic = synthetic; connections = providerConnections ?? new ProviderConnections(vault);
        ProfileHistory = profileHistory ?? new ProfileUsageStore(settings, synthetic || providerConnections is not null,
            credentialLoader: OwnedProviderAccess.Enabled && !synthetic && providerConnections is null
                ? () => connections.SelectedAccount("codex") is { } selected ? ProfileCredential.Parse(selected.Credential) : throw new ProfileCredentialException()
                : null); ProfileHistory.Changed += Changed;
        repository = usageRepository ?? new UsageRepository(Path.Combine(CompanionFile.DataDirectory, "usage.sqlite"));
        projectKey = ProjectKey(Path.Combine(CompanionFile.DataDirectory, "project-key.bin"));
        foreach (var id in new[] { "codex", "claude" })
        {
            scanners[id] = new UsageScanner(id, projectKey: projectKey);
            if (!synthetic)
            {
                try
                {
                    var history = repository.ReadForAggregation(id);
                    var sessions = repository.ReadSessionDetails(id);
                    var through = DateTimeOffset.Now;
                    Usage[id] = LocalTokenPresentation.CompletedRead(UsageAggregation.Aggregate(history, through, settings.Current.WeekStart, true));
                    Events[id] = history; SessionDetails[id] = sessions;
                    RecordLocalAnalyticsRead(id, through);
                }
                catch (Exception error) when (IsUnreadableHistory(error))
                {
                    // An unreadable provider must not prevent startup or publish a partial load.
                    MarkHistoryUnreadable(id);
                }
            }
        }
        Mobile = new MobileConnectionStore(
            vault,
            shareTitles => MobileSnapshotBuilder.Create(
                CreateCompanionSnapshot(DateTimeOffset.Now),
                Sessions,
                shareTitles,
                DateTimeOffset.Now
            ),
            !synthetic
        );
        try
        {
            if (File.Exists(CompanionFile.SnapshotPath))
                foreach (var provider in CompanionFile.Read().Providers)
                {
                    var scope = connections.Scope(provider.Id); scopes[provider.Id] = scope;
                    if (scope is not null && connections.CanCache(provider.Id) && provider.AccountScope == scope)
                        Readings[provider.Id] = provider.RestartLimits with { State = provider.RestartLimits.Windows.Count > 0 ? ReadingState.Stale : provider.RestartLimits.State };
                }
        }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or JsonException) { }
        claudeHost = new ClaudeIntegrationHost(settings, synthetic, claudeIntegration);
        Claude.Changed += ClaudeChanged;
        settings.SettingsChanged += SessionTokenSettingsChanged;
        settings.SettingsChanged += NativeAccountsSettingsChanged;
    }
    // Publish the key atomically: a crash mid-write must not leave a short file that fails every later launch.
    private static byte[] ProjectKey(string path)
    {
        if (File.Exists(path) && File.ReadAllBytes(path) is { Length: 32 } existing) return existing;
        var key = System.Security.Cryptography.RandomNumberGenerator.GetBytes(32);
        var temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try { File.WriteAllBytes(temporary, key); File.Move(temporary, path, overwrite: true); }
        finally { File.Delete(temporary); }
        return key;
    }
    public void Invalidate(IReadOnlyCollection<string>? paths)
    {
        foreach (var scanner in scanners.Values)
        {
            if (paths is null) scanner.InvalidateCachedSources();
            else foreach (var path in paths) scanner.InvalidateCachedSource(path);
        }
    }
    public async Task RefreshAsync(bool userInitiated = false)
    {
        if (disposed) return;
        if (userInitiated)
        {
            // Finish a bounded import before forcing a fresh read. An explicit rescan
            // still invalidates all sources through Invalidate(null).
            foreach (var (id, scanner) in scanners)
                if (!storedScans.TryGetValue(id, out var saved) || !saved.HasMoreWork)
                    scanner.InvalidateCachedSources();
        }
        // Local scans never wait for provider network requests.
        foreach (var id in ReadableProviders) EnsureScope(id);
        var claude = userInitiated || Synthetic ? Claude.RefreshAsync() : Task.CompletedTask;
        var profile = ProfileHistory.RefreshAsync(userInitiated);
        var activity = RefreshActivityAsync();
        var local = RefreshLocalAsync();
        var remote = ReadableProviders.Where(id => userInitiated
            || DateTimeOffset.Now - lastRefresh.GetValueOrDefault(id) >= TimeSpan.FromSeconds(60))
            .Select(RefreshProviderAsync).ToArray();
        await Task.WhenAll(remote.Append(local).Append(activity).Append(profile).Append(claude)).ConfigureAwait(true);
    }
    private void MarkHistoryUnreadable(string id)
    {
        // An external restoration may leave the transcript scan unchanged.
        storedScans.Remove(id);
        var retained = LocalTokenPresentation.AfterFailure(Usage.GetValueOrDefault(id));
        Usage[id] = retained;
        if (AnalyticsSources.TryGetValue(id, out var frame))
            AnalyticsSources[id] = frame with { Local = retained };
    }

    // A restored date can fail the platform conversion in any of the three public readers.
    private static bool IsUnreadableHistory(Exception error) =>
        error is InvalidDataException or ArgumentOutOfRangeException { ParamName: "milliseconds" };

    internal Task WaitForLocalIdleAsync() => localScanTask ?? Task.CompletedTask;
    internal Task RefreshLocalAsync()
    {
        if (disposed) return Task.CompletedTask;
        if (localScanTask is { } running) { pendingRefresh = true; return running; }
        return localScanTask = RunLocalRefreshAsync();
    }
    private async Task RunLocalRefreshAsync()
    {
        await Task.Yield();
        if (!await refreshLock.WaitAsync(0).ConfigureAwait(true)) { pendingRefresh = true; localScanTask = null; return; }
        try
        {
            localRefreshing = true; Changed();
            var passes = 0;
            do
            {
                pendingRefresh = false;
                var enabled = ReadableProviders;
                if (Synthetic) { SeedPreview(); return; }
                foreach (var id in enabled.Where(scanners.ContainsKey))
                {
                    var generation = Generation(id);
                    var analyticsEpoch = LocalAnalyticsEpochs.GetValueOrDefault(id);
                    if (RebuildingProviders.Contains(id)) continue;
                    try
                    {
                        var scan = await scanners[id].ScanAsync(settings.Current.WeekStart, lifetime.Token).ConfigureAwait(true);
                        if (generation != Generation(id) || !CanPublishLocalAnalytics(id, analyticsEpoch, maintenance: false)) continue;
                        var unchanged = storedScans.TryGetValue(id, out var saved) && saved.Version == scan.ContentVersion
                            && Events.ContainsKey(id) && SessionDetails.ContainsKey(id) && DataStatistics.ContainsKey(id);
                        // Codex thread names live outside the session files, so they are re-read now and then regardless.
                        var refreshLabels = id == "codex" && DateTimeOffset.Now - labelsReadAt >= TimeSpan.FromMinutes(1);
                        var cached = unchanged ? Events[id] : null;
                        var imported = await Task.Run(() =>
                        {
                            // A backup may have replaced the database between two successful scans.
                            var file = repository.GetDatabaseFileId();
                            var known = file is not null && file == saved.File ? cached : null;
                            if (known is not null) repository.EnsureHistoryReadable(id);
                            // Freeze a new import on the worker. Cached refreshes publish a new
                            // time and quality without copying the same history on the dispatcher.
                            var retained = known ?? AnalyticsSourceFrame.SnapshotEvents(repository.MergeForAggregation(id, scan.Events, scan.Sessions));
                            var result = (File: file, Events: retained,
                                Sessions: known is null ? repository.ReadSessionDetails(id) : null,
                                Statistics: known is null ? repository.Statistics(id) : null,
                                Labels: id == "codex" && (known is null || refreshLabels) ? ReadAnalyticsLabels(retained, lifetime.Token) : null);
                            if (file != repository.GetDatabaseFileId())
                                throw new IOException("Local history changed during refresh.");
                            return result;
                        }, lifetime.Token).ConfigureAwait(true);
                        // Recorded only once the result is published below: a scan whose result is dropped here
                        // (account switch, maintenance) must be stored and read again next time, not skipped.
                        if (generation != Generation(id) || !CanPublishLocalAnalytics(id, analyticsEpoch, maintenance: false)) continue;
                        storedScans[id] = (scan.ContentVersion, imported.File, scan.HasMoreWork);
                        if (imported.Labels is not null) labelsReadAt = DateTimeOffset.Now;
                        pendingRefresh |= scan.HasMoreWork;
                        var events = imported.Events;
                        Events[id] = events;
                        if (imported.Sessions is { } sessions) SessionDetails[id] = sessions;
                        if (imported.Labels is { } labels) CodexAnalyticsLabels = labels;
                        SourceCounts[id] = scan.SourceCount;
                        if (imported.Statistics is { } statistics) DataStatistics[id] = statistics;
                        var through = DateTimeOffset.Now;
                        var sourcesPartial = scan.Snapshot.SourcesPartial || scan.HasMoreWork;
                        // Use the same stored event times and final calendar bounds for repairs and totals.
                        Usage[id] = LocalTokenPresentation.CompletedRead(
                            UsageAggregation.Aggregate(events, through, settings.Current.WeekStart, partial: sourcesPartial));
                        PublishLocalAnalyticsRead(id, through, analyticsEpoch, maintenance: false);
                        localStatus = scan.StatusMessage;
                        if (settings.Current.DebugLogging) AppDiagnostics.Record(id, scan.Snapshot.Quality.ToString(), events.Count);
                    }
                    catch (Exception error) when (IsUnreadableHistory(error) || error is IOException or UnauthorizedAccessException
                        or System.Security.SecurityException or Microsoft.Data.Sqlite.SqliteException)
                    {
                        if (generation != Generation(id) || !CanPublishLocalAnalytics(id, analyticsEpoch, maintenance: false)) continue;
                        MarkHistoryUnreadable(id);
                        localStatus = "Local history could not be refreshed. Your existing reading is retained.";
                    }
                    Changed();
                }
                Persist();
                // A continuously appended source must not keep a refresh alive
                // forever. Watcher/timer/manual refresh will collect the next tail.
                if (++passes >= 2) break;
                if (pendingRefresh) await Task.Delay(250, lifetime.Token).ConfigureAwait(true);
            } while (pendingRefresh && !disposed);
        }
        catch (OperationCanceledException) { }
        catch (Exception e) when (e is IOException or InvalidDataException or UnauthorizedAccessException or Microsoft.Data.Sqlite.SqliteException)
        { localStatus = "Local history could not be refreshed. Your existing reading is retained."; }
        finally { localRefreshing = false; localScanTask = null; refreshLock.Release(); Changed(); }
    }
    public Task WaitForProviderIdleAsync(string id) => remoteTasks.GetValueOrDefault(id) ?? Task.CompletedTask;
    private static bool PausedForAccount(string id) => id is "codex" or "claude" && SavedAccounts.OperationInProgress;
    public Task RefreshProviderAsync(string id)
    {
        if (disposed || PausedForAccount(id) || !CanReadProvider(id)) return Task.CompletedTask;
        EnsureScope(id);
        if (remoteTasks.TryGetValue(id, out var running)) return running;
        var task = FetchProviderAsync(id);
        remoteTasks[id] = task;
        return task;
    }
    private async Task FetchProviderAsync(string id)
    {
        // Yield before registering completion so synchronous synthetic/auth paths cannot leave a stale task.
        await Task.Yield();
        RefreshingProviders.Add(id); Changed();
        var entered = false;
        var limitsChanged = false;
        var generation = Generation(id);
        string? requestScope = null;
        try
        {
            await RefreshProviderAccountAsync(id).ConfigureAwait(true);
            if (disposed || !CanReadProvider(id)) return;
            await remoteSlots.WaitAsync(lifetime.Token).ConfigureAwait(true); entered = true;
            if (disposed || PausedForAccount(id) || !CanReadProvider(id)) return;
            EnsureScope(id); generation = Generation(id); requestScope = scopes.GetValueOrDefault(id);
            // EnsureScope can invalidate an earlier summary after a credential
            // switch. Capture the selected display owner before sending HTTP.
            if (!accountSummaries.ContainsKey(id)) await RefreshProviderAccountAsync(id).ConfigureAwait(true);
            if (disposed || PausedForAccount(id) || !CanReadProvider(id) || generation != Generation(id)
                || requestScope != scopes.GetValueOrDefault(id)) return;
            var accountVersion = accountSummaries.GetValueOrDefault(id)?.Version;
            lastRefresh[id] = DateTimeOffset.Now;
            if (Synthetic) { SeedPreview(publishLocal: false); return; }
            var requested = settings.Current;
            var result = await connections.FetchForStoreAsync(id, requested, requestScope, lifetime.Token).ConfigureAwait(true);
            await RefreshProviderAccountAsync(id).ConfigureAwait(true);
            // No await between the request/generation checks, exact rotation-version
            // acceptance and the normal current-scope guard on this owning UI context.
            if (generation == Generation(id) && requestScope == scopes.GetValueOrDefault(id)
                && connections.TryAcceptScopeRotation(id, requestScope, result.Rotation, out var rotatedScope))
            { scopes[id] = rotatedScope; requestScope = rotatedScope; }
            EnsureScope(id);
            // A toggle joins the running refresh. Discard a response for the old
            // preference before it can update the cache or fire a threshold alert.
            limitsChanged = id == "codex" && requested.AccountLimitsEnabled != settings.Current.AccountLimitsEnabled;
            var reading = result.Reading;
            if (limitsChanged || result.SourceChanged || disposed || generation != Generation(id) || requestScope != scopes.GetValueOrDefault(id) || !CanReadProvider(id)
                || accountVersion != accountSummaries.GetValueOrDefault(id)?.Version) return;
            var merged = ReadingRetention.Merge(reading, requestScope is null || !connections.CanCache(id) ? null : Readings.GetValueOrDefault(id));
            // Large quotas can overflow only after adding the other providers and
            // restart copies. Keep rejected data out of alert and refresh state.
            var publishFirst = !Synthetic && CompanionFile.RequiresQuotaSizeCheck(merged);
            if (publishFirst)
            {
                if (!TryPersist(merged)) return;
            }
            else Readings[id] = merged;
            // Command Code refreshes Account after subscription succeeds, even
            // if the later usage request fails. Consume only this response's
            // transient update after all account/generation guards above.
            var planUpdate = id switch
            {
                "commandcode" => reading.AccountPlanUpdate,
                "glm" when reading.State is ReadingState.Ready or ReadingState.Partial => new ProviderAccountPlanUpdate(reading.Plan),
                _ => null
            };
            if (accountVersion is not null && planUpdate is not null)
            {
                if (planUpdate.Plan is { } plan) accountPlans[id] = plan;
                else accountPlans.Remove(id);
            }
            if (settings.Current.DebugLogging) AppDiagnostics.Record(id, Readings[id].State.ToString(), Readings[id].Windows.Count);
            ReadingUpdated?.Invoke(Readings[id]);
            // A small replacement is already in Readings. Even if writing now
            // fails, a later full snapshot will include it in the retry.
            if (!publishFirst) TryPersist();
            rejectedQuotaWrites.Remove(id);
        }
        catch (OperationCanceledException) { }
        catch (Exception e) when (e is IOException or InvalidDataException or UnauthorizedAccessException)
        { snapshotWriteFailed = true; }
        finally
        {
            if (entered) remoteSlots.Release();
            RefreshingProviders.Remove(id); remoteTasks.Remove(id); Changed();
            if (!disposed && (limitsChanged || generation != Generation(id))) _ = RefreshProviderAsync(id);
        }
    }
    // The dispatcher owns projection. The SQLite worker may publish a prepared
    // snapshot during Clear, without calling back into the dispatcher.
    private readonly object companionWriteLock = new();
    private CompanionSnapshot? pendingClearSnapshot;
    private volatile string? clearedCompanionProvider;

    private bool TryPersist(ProviderReading? stagedQuota = null)
    {
        try { Persist(stagedQuota); return true; }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or JsonException or System.Security.SecurityException)
        {
            // A normal retry writes all current readings. A rejected quota is
            // absent from that snapshot and needs its own successful refresh.
            if (stagedQuota is null) snapshotWriteFailed = true;
            else rejectedQuotaWrites.Add(stagedQuota.Id);
            return false;
        }
    }

    private void Persist(ProviderReading? stagedQuota = null)
    {
        if (disposed || Synthetic) return;
        lock (companionWriteLock)
        {
            var now = DateTimeOffset.Now;
            var snapshot = CreateCompanionSnapshot(now, stagedQuota);
            // Keep current account invalidations even if the write fails. The
            // SQLite worker must never publish an unaccepted staged reading.
            if (pendingClearSnapshot is not null)
                pendingClearSnapshot = stagedQuota is null ? snapshot : CreateCompanionSnapshot(now);
            var published = CompanionFile.WriteDashboard(snapshot);
            snapshotWriteFailed = false;
            if (stagedQuota is not null) Readings[stagedQuota.Id] = stagedQuota;
            if (!ReferenceEquals(published, snapshot))
            {
                // WriteDashboard preserves order and reuses every unaffected provider.
                for (var i = 0; i < published.Providers.Count; i++)
                {
                    var provider = published.Providers[i];
                    if (!ReferenceEquals(provider, snapshot.Providers[i])) Readings[provider.Id] = provider.Limits;
                }
            }
            if (pendingClearSnapshot is not null) pendingClearSnapshot = published;
        }
    }
    internal CompanionSnapshot CreateCompanionSnapshot(DateTimeOffset now, ProviderReading? stagedQuota = null) => new(1, now,
        settings.Current.EnabledProviders.Select(id =>
        {
            var raw = stagedQuota?.Id == id ? stagedQuota : Readings.GetValueOrDefault(id) ?? new(id, ReadingState.Loading, []);
            var display = raw;
            if (id is "codex" or "claude")
            {
                // Capture ownership and raw plan together; a newly selected login must
                // never be paired with the previous account's cached quota or plan.
                var account = AccountDisplay(id);
                var owned = account.Reading ?? new(id, ReadingState.NeedsAuth, []);
                if (id == "codex" && !settings.Current.AccountLimitsEnabled)
                    owned = owned with { State = ReadingState.Disabled, Windows = [], Message = "Account limits are turned off in Settings." };
                // Additional-window visibility is a Usage UI preference on Mac;
                // the companion retains every reported bucket before Pro filtering.
                display = CompanionLimitPresentation.ForDisplay(owned, account.RawPlan);
            }
            return new CompanionProvider(id, ProviderCatalog.Find(id)!.Name, true,
                id == clearedCompanionProvider ? CompanionFile.Local(UsageSnapshot.Empty, now) :
                    Usage.TryGetValue(id, out var usage) ? CompanionFile.Local(usage, now) : null,
                // Account display metadata stays in the owner-scoped restart cache,
                // not the public quota projection used by companion consumers.
                display with { Account = null }, scopes.GetValueOrDefault(id),
                id is "codex" or "claude" || raw.Account is not null ? raw : null);
        }).ToArray());
    private void SeedPreview(bool publishLocal = true)
    {
        if (publishLocal)
        {
        Events["codex"] = [new("preview-event", DateTimeOffset.Now.AddMinutes(-2), new(123456, 24000, 56000, 0),
            "gpt-5.6-sol", "CodeRim", "preview-session", "codex", "preview-project"),
            new("preview-child-event", DateTimeOffset.Now.AddDays(-1), new(100, 0, 20, 0),
                "gpt-5.6-sol", "CodeRim", "preview-child", "codex", "preview-project")];
        SessionDetails["codex"] = [new("preview-session", null, [new("preview-image", DateTimeOffset.Now.AddMinutes(-3), 2)]),
            new("preview-child", "preview-session", [])];
        Events["claude"] = [new("preview-claude", DateTimeOffset.Now.AddMinutes(-2), new(12000, 3000, 4000),
            "claude-sonnet-4-6", "CodeRim", "preview-claude-session", "claude", "preview-project")];
        Usage["claude"] = UsageAggregation.Aggregate(Events["claude"], DateTimeOffset.Now, settings.Current.WeekStart, false);
        Usage["codex"] = new(new(123456, 24000, 56000), new(340000, 70000, 120000), new(1100000, 250000, 700000), new(4800000, 1000000, 1200000), DataQuality.Exact, DateTimeOffset.Now);
        var through = DateTimeOffset.Now;
        RecordLocalAnalyticsRead("codex", through); RecordLocalAnalyticsRead("claude", through);
        }
        foreach (var id in ReadableProviders)
            Readings[id] = new(id, ReadingState.Ready, [new("session", "5 hours", 32, DateTimeOffset.Now.AddHours(2), 300), new("weekly", "Weekly", 66, DateTimeOffset.Now.AddDays(3), 10080)], DateTimeOffset.Now, Plan: "Preview account");
        if (Readings.TryGetValue("codex", out var codex))
            Readings["codex"] = codex with { Windows = [..codex.Windows,
                new("review", "Code review", 14, DateTimeOffset.Now.AddDays(2)),
                new("rate-limit-reset-credits", "Reset credits", null, RemainingCount: 2, Unit: "resets", DisplayValue: "2 resets remaining")] };
        localStatus = "Synthetic Windows UI verification";
    }
    public Task RefreshActivityAsync()
    {
        if (disposed || Synthetic) return Task.CompletedTask;
        return activityTask ??= ReadActivityAsync();
    }
    private async Task ReadActivityAsync()
    {
        await Task.Yield();
        var enabled = ReadableProviders;
        var versions = enabled.ToDictionary(id => id, Generation, StringComparer.Ordinal);
        try
        {
            var includeUnknown = settings.Current.ShowUnknownSessions;
            var current = await Task.Run(() => ReadSessions(enabled, includeUnknown, lifetime.Token), lifetime.Token).ConfigureAwait(true);
            if (disposed) return;
            var valid = current.Where(item => CanReadProvider(item.Provider)
                && versions.GetValueOrDefault(item.Provider, -1) == Generation(item.Provider)).ToArray();
            UpdateSessionActivity(valid);
        }
        catch (OperationCanceledException) { }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            if (settings.Current.DebugLogging) AppDiagnostics.Record("activity", "LocalReadUnavailable", 0);
        }
        finally { activityTask = null; }
    }
    internal void UpdateSessionActivity(IReadOnlyList<SessionActivity> current)
    {
        var previous = Sessions;
        // The first snapshot cannot cross a transition. Publish a copy before notifying observers.
        if (previous is SessionActivity[] { Length: 0 } && current is SessionActivity[] rows
            && (rows.Length == 1 ? rows[0] is not null : Array.IndexOf(rows, null) < 0))
        {
            Sessions = rows.Length == 0 ? Array.Empty<SessionActivity>() : (SessionActivity[])rows.Clone();
            if (rows.Length > 0) Changed();
            return;
        }
        if (previous is SessionActivity[] { Length: 1 } before && current is SessionActivity[] { Length: 1 }
            && SessionPresentation.TryPlanActivityRefresh(previous, current) is { } single)
        {
            PublishSingleActivity(before, single);
            return;
        }
        if (SessionPresentation.TryPlanActivityRefresh(previous, current) is { } refresh)
            PublishPlannedActivity(previous, refresh);
        else
            ReconcileSessionActivity(previous, current);
    }

    private void PublishSingleActivity(SessionActivity[] previous, SessionActivityRefresh refresh)
    {
        var prior = previous[0];
        var item = refresh.Sessions[0];
        Sessions = refresh.Sessions;
        if (refresh.Attention is null)
        {
            if (!prior.Equals(item)) Changed();
            return;
        }
        bool includeSubagents = settings.Current.SubagentSound;
        bool finished = refresh.ShouldChimeFinished(includeSubagents);
        bool played = settings.Current.CompletionSound && (finished || refresh.ShouldChimeBlocked(includeSubagents));
        if (played) SessionChime.Play(finished ? settings.Current.FinishedSound : settings.Current.BlockedSound);
        // The sound can change the captured array. Only that case needs to repeat the released query.
        SessionAttentionRequested?.Invoke(!played || (ReferenceEquals(previous[0], prior) && ReferenceEquals(refresh.Sessions[0], item))
            ? item : LatestActivityTransition(previous, refresh.Sessions));
        if (!previous.SequenceEqual(Sessions)) Changed();
    }

    private void PublishPlannedActivity(IReadOnlyList<SessionActivity> previous, SessionActivityRefresh refresh)
    {
        var current = refresh.Sessions;
        Sessions = current;
        bool includeSubagents = settings.Current.SubagentSound;
        bool finished = refresh.ShouldChimeFinished(includeSubagents);
        bool played = settings.Current.CompletionSound && (finished || refresh.ShouldChimeBlocked(includeSubagents));
        if (played) SessionChime.Play(finished ? settings.Current.FinishedSound : settings.Current.BlockedSound);
        // A sound callback can mutate the published or prior array before the attention lookup.
        if (refresh.Attention is { } attention)
            SessionAttentionRequested?.Invoke(played ? LatestActivityTransition(previous, current) : attention);
        if (!previous.SequenceEqual(Sessions)) Changed();
    }

    private void ReconcileSessionActivity(IReadOnlyList<SessionActivity> previous, IReadOnlyList<SessionActivity> current)
    {
        current = current.Select(item => previous.FirstOrDefault(old => item.Provider == "claude" && old.Id == item.Id && old.Provider == item.Provider
            && old.State == item.State && old.ProcessStartedAt == item.ProcessStartedAt) is { } old
                ? item with { Since = old.Since } : item).ToArray();
        Sessions = current;
        bool Crossed(SessionActivity x, string state, bool includeSubagents) => x.State == state
            && (includeSubagents || x.ParentThreadId is null)
            && previous.Any(old => old.Id == x.Id && old.Provider == x.Provider && old.State == "busy");
        var finished = current.Any(x => Crossed(x, "idle", true));
        var blocked = current.Any(x => Crossed(x, "waiting", true));
        // A sub-agent's own chime is opt-in; the chat that started it still sounds.
        var includeSubagentSound = settings.Current.SubagentSound;
        var finishedSound = current.Any(x => Crossed(x, "idle", includeSubagentSound));
        var blockedSound = current.Any(x => Crossed(x, "waiting", includeSubagentSound));
        if (settings.Current.CompletionSound)
        {
            if (finishedSound) SessionChime.Play(settings.Current.FinishedSound);
            else if (blockedSound) SessionChime.Play(settings.Current.BlockedSound);
        }
        if (finished || blocked)
            SessionAttentionRequested?.Invoke(LatestActivityTransition(previous, current));
        // Publish at the mutation boundary. Every caller, including updates that
        // only change a task title/state and reuse the token cache, needs this.
        if (!previous.SequenceEqual(Sessions)) Changed();
    }

    private static SessionActivity LatestActivityTransition(IReadOnlyList<SessionActivity> previous, IReadOnlyList<SessionActivity> current)
    {
        if (previous is SessionActivity[] before && current is SessionActivity[] after)
        {
            SessionActivity? latest = null;
            foreach (var item in after)
            {
                if (item.State is not ("idle" or "waiting")) continue;
                foreach (var old in before)
                {
                    if (old.Id != item.Id || old.Provider != item.Provider || old.State != "busy") continue;
                    if (latest is null || item.Since > latest.Since) latest = item;
                    break;
                }
            }
            // A chime callback may remove every matching transition. Keep LINQ's original error.
            return latest ?? Enumerable.Empty<SessionActivity>().First();
        }
        return current.Where(x => x.State is "idle" or "waiting"
            && previous.Any(old => old.Id == x.Id && old.Provider == x.Provider && old.State == "busy"))
            .OrderByDescending(x => x.Since).First();
    }

    private static List<SessionActivity> ReadSessions(string[] enabled, bool includeUnknown, CancellationToken cancellationToken)
    {
        var sessions = new List<SessionActivity>();
        if (enabled.Contains("claude", StringComparer.Ordinal)) sessions.AddRange(ClaudeSessions.Read(cancellationToken));
        if (!enabled.Contains("codex", StringComparer.Ordinal)) return sessions;
        var root = UsageScanner.DefaultRoots()[0];
        if (includeUnknown) sessions.AddRange(CodexRemoteActivity.Read(Path.Combine(Path.GetDirectoryName(root)!, "sqlite", "codex-dev.db"), DateTimeOffset.Now, cancellationToken));
        if (!Directory.Exists(root)) return sessions;
        var files = Directory.EnumerateFiles(root, "*.jsonl", new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true, AttributesToSkip = FileAttributes.ReparsePoint, MaxRecursionDepth = 32 })
            .Take(50000).OrderByDescending(File.GetLastWriteTimeUtc).Take(64);
        foreach (var path in files)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (DateTimeOffset.Now - File.GetLastWriteTimeUtc(path) <= TimeSpan.FromHours(6)
                && ActivityReader.ReadCodex(path, DateTimeOffset.Now, cancellationToken) is { } activity) sessions.Add(activity);
        }
        return CodexActivityCatalogue.Enrich(sessions, Path.Combine(Path.GetDirectoryName(root)!, "state_5.sqlite"),
            Path.Combine(Path.GetDirectoryName(root)!, "sqlite", "codex-dev.db"), cancellationToken).ToList();
    }
    private static IReadOnlyDictionary<string, CodexAnalyticsLabel> ReadAnalyticsLabels(IReadOnlyList<UsageEvent> events, CancellationToken token)
    {
        var root = Path.GetDirectoryName(UsageScanner.DefaultRoots()[0])!;
        return CodexActivityCatalogue.ReadAnalyticsLabels(events.Select(x => x.SessionId).Distinct(StringComparer.Ordinal).ToArray(),
            Path.Combine(root, "state_5.sqlite"), Path.Combine(root, "sqlite", "codex-dev.db"), token);
    }
    /// The account a provider's readings belong to now; keeps per-account state such as alerts apart.
    internal string? AccountScope(string id) => scopes.GetValueOrDefault(id);
    private void EnsureScope(string id)
    {
        if (Synthetic) return;
        var scope = connections.Scope(id);
        if (scopes.TryGetValue(id, out var previous) && previous != scope) InvalidateAccount(id);
        scopes[id] = scope;
        if (scope is null) Readings.Remove(id);
    }
    public void InvalidateAccount(string id)
    {
        generations[id] = Generation(id) + 1; Readings.Remove(id); lastRefresh.Remove(id);
        accountSummaries.Remove(id); accountPlans.Remove(id);
        rejectedQuotaWrites.Remove(id);
        TryPersist();
        // In-memory ownership invalidation must complete even on a read-only disk.
        Changed();
    }
    private void Changed() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(null));
    public void Dispose() { disposed = true; Claude.Changed -= ClaudeChanged; claudeHost.Dispose(); ProfileHistory.Changed -= Changed; ProfileHistory.Dispose(); settings.SettingsChanged -= SessionTokenSettingsChanged; settings.SettingsChanged -= NativeAccountsSettingsChanged; lifetime.Cancel(); CancelSessionTokenReads(); sessionTokens.Clear(); accountSummaries.Clear(); accountPlans.Clear(); Mobile.Dispose(); connections.Dispose(); }
}
