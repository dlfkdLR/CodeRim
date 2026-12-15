using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;
using CodeRim.Windows.ViewModels;

namespace CodeRim.Windows.Views;

internal static partial class NativeSmoke
{
    // Keep owner-rendered MSI and MSIX frames intact. Compare the input state at
    // capture time without moving the pointer or retaining external window details.
    private sealed record MonthInput(bool PointerInside, bool FixtureAtPointer, bool FixtureForeground,
        bool IsMouseOver, bool IsPressed, bool IsKeyboardFocusWithin);

    private static MonthInput ObserveMonth(Window window, Button month)
    {
        var handle = new System.Windows.Interop.WindowInteropHelper(window).Handle;
        var cursor = System.Windows.Forms.Cursor.Position;
        var local = month.PointFromScreen(new Point(cursor.X, cursor.Y));
        return new(local.X >= 0 && local.Y >= 0 && local.X < month.ActualWidth && local.Y < month.ActualHeight,
            handle != IntPtr.Zero && IsFixtureAt(handle, cursor.X, cursor.Y),
            handle != IntPtr.Zero && ForegroundWindow() == handle,
            month.IsMouseOver, month.IsPressed, month.IsKeyboardFocusWithin);
    }

    private static async Task ProfileHistoryRegression(AppSettingsStore settings, CredentialVault vault, string directory)
    {
        var before = settings.Current; DashboardWindow? window = null; DashboardStore? localStore = null;
        var unfinished = new List<TaskCompletionSource<ProfileUsageSnapshot>>();
        var tasks = new List<Task>(); var cleanup = new List<Exception>(); Exception? failure = null;
        var now = new DateTimeOffset(2026, 9, 23, 9, 0, 0, TimeSpan.FromHours(9));
        ProfileCredential Credential(string subject) => new("header." + Convert.ToBase64String(JsonSerializer.SerializeToUtf8Bytes(new { sub = subject })).TrimEnd('=').Replace('+', '-').Replace('/', '_') + ".signature", "fixture-workspace");
        var current = Credential("a"); var busy = false; var unavailable = false; var calls = 0;
        ProfileUsageSnapshot Reading(ProfileCredential owner, long total) => new(99999999, total / 10, total / 2, total, new DateOnly(2026, 9, 22), now, owner.AccountKey);
        Func<CancellationToken, Task<ProfileUsageSnapshot>> response = _ => Task.FromResult(Reading(current, 1000000));
        settings.Save(before with { ProfileSyncEnabled = false, EnabledProviders = ["codex", "claude"], NumberStyle = TokenNumberStyle.Detailed, ReduceMotion = true });
        using var profile = new ProfileUsageStore(settings, true, () => unavailable ? throw new ProfileCredentialException() : current,
            (_, _, token) => { calls++; return response(token); }, () => busy, () => now);
        TaskCompletionSource<ProfileUsageSnapshot> Pause()
        {
            var completion = new TaskCompletionSource<ProfileUsageSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously); unfinished.Add(completion);
            response = _ => completion.Task; return completion;
        }
        try
        {
            Require(!AppSettings.Default.ProfileSyncEnabled, "Fresh installs enable ChatGPT profile history without opt-in.");
            localStore = new DashboardStore(settings, vault, true, profileHistory: profile); await localStore.RefreshAsync();
            window = new DashboardWindow(localStore, settings, vault); window.Show(); await Idle();
            var pane = Descendants<UsagePane>(window).Single();
            pane.HandleShortcut(System.Windows.Input.Key.D1, System.Windows.Input.ModifierKeys.Control); await Idle();
            Require(calls == 0 && profile.Snapshot is null, "Disabled profile history fetched or retained account totals.");
            Button Button(string id) => Descendants<Button>(window).Single(x => AutomationProperties.GetAutomationId(x) == id);
            Button("history.account.enable").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await profile.RefreshAsync(); await Idle();
            Require(profile.Status == ProfileUsageStatus.Ready && calls == 1 && new AppSettingsStore().Current.ProfileSyncEnabled, "Account history enable did not persist or fetch exactly once.");
            pane.HandleShortcut(System.Windows.Input.Key.D2, System.Windows.Input.ModifierKeys.Control); await Idle();
            var analyticsHistory = Descendants<FrameworkElement>(pane).Single(x => AutomationProperties.GetAutomationId(x) == "settings.usage.history");
            var localLifetime = Descendants<Expander>(analyticsHistory).Single(x => AutomationProperties.GetAutomationId(x) == "settings.usage.period.all-time");
            Require(Descendants<TextBlock>(localLifetime).Any(x => x.Text == localStore.Usage["codex"].AllTime.TotalTokens.ToString("N0", System.Globalization.CultureInfo.CurrentCulture))
                && !Descendants<TextBlock>(analyticsHistory).Any(x => x.Text == 1000000L.ToString("N0", System.Globalization.CultureInfo.CurrentCulture)),
                "Analytics local calendar history adopted enabled server-account totals");
            localLifetime.IsExpanded = true; await Idle();
            Button("settings.usage.periodDetails.all-time").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(Descendants<AnimatedMetric>(pane).Single(x => AutomationProperties.GetAutomationId(x) == "usage.period.total").DisplayedValue == localStore.Usage["codex"].AllTime.TotalTokens,
                "Analytics local history detail navigated to account scope");
            pane.Back(); await Idle();
            Require(Descendants<Expander>(pane).Single(x => AutomationProperties.GetAutomationId(x) == "settings.usage.period.all-time").IsExpanded,
                "Analytics local calendar detail Back lost its disclosure");
            pane.HandleShortcut(System.Windows.Input.Key.D1, System.Windows.Input.ModifierKeys.Control); await Idle();
            Require(Descendants<TextBlock>(pane).Any(x => x.Text == "ChatGPT account") && Descendants<TextBlock>(pane).Any(x => x.Text == "Lifetime"), "History lacks account scope or Lifetime label.");
            Require(Descendants<AnimatedMetric>(pane).Single(x => x.FontSize == 42).DisplayedValue != 99999999, "Server's last reported day replaced local Today.");
            Button("usage.history.all-time").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(Descendants<AnimatedMetric>(pane).Single(x => AutomationProperties.GetAutomationId(x) == "usage.period.total").DisplayedValue == 1000000,
                "Account detail added local tokens to server lifetime.");
            Require(Descendants<TextBlock>(pane).Any(x => x.Text == "This PC local history"), "Account detail lost its separate local breakdown.");
            Capture(window, Path.Combine(directory, "windows-account-history-detail.png"));
            Button("usage.navigation.back").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Button("history.local.details").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(Descendants<AnimatedMetric>(pane).Single(x => AutomationProperties.GetAutomationId(x) == "usage.period.total").DisplayedValue == localStore.Usage["codex"].AllTime.TotalTokens,
                "Local history link displayed account totals.");
            Button("usage.navigation.back").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            var todayMetric = Descendants<AnimatedMetric>(pane).Single(x => x.FontSize == 42);
            var expectedToday = localStore.Usage["codex"].Today.TotalTokens;
            Require(todayMetric.DisplayedValue == expectedToday
                && todayMetric.Text == TokenFormatter.Format(expectedToday, settings.Current.NumberStyle),
                "Account history navigation changed the Today total or its formatted text.");
            Capture(window, Path.Combine(directory, "windows-account-history-overview.png"));
            var screen = CaptureScreen(window, Path.Combine(directory, "windows-account-history-overview.screen.png"),
                Button("usage.history.month"));
            var metricOrigin = todayMetric.PointToScreen(new Point());
            var metricDpi = System.Windows.Media.VisualTreeHelper.GetDpi(todayMetric);
            var metricScreenBounds = new Rect(metricOrigin, new Size(todayMetric.ActualWidth * metricDpi.DpiScaleX,
                todayMetric.ActualHeight * metricDpi.DpiScaleY));
            File.WriteAllText(Path.Combine(directory, "windows-account-history-overview-render.json"), JsonSerializer.Serialize(new
            {
                expectedToday, todayMetric.DisplayedValue, todayMetric.Text, window.IsActive, screenPixelsVerified = screen.VerifiedClientBounds.HasValue,
                screenBounds = screen.VerifiedClientBounds, visibleBounds = screen.VisibleWindowBounds, metricScreenBounds,
                dpi = System.Windows.Media.VisualTreeHelper.GetDpi(window).PixelsPerInchX,
                metricBounds = todayMetric.TransformToAncestor(window).TransformBounds(new Rect(todayMetric.RenderSize)),
                todayMetric.DesiredSize, todayMetric.RenderSize, todayMetric.ActualWidth, todayMetric.ActualHeight
            }, JsonOptions));

            Require(screen.VisibleWindowBounds.Contains(metricScreenBounds)
                && System.Windows.Forms.Screen.AllScreens.Any(screen => new Rect(screen.Bounds.X, screen.Bounds.Y,
                    screen.Bounds.Width, screen.Bounds.Height).Contains(metricScreenBounds)),
                "The account-history Today metric is clipped or outside the visible monitor geometry.");

            await OfferCompositorWindow(window, directory);

            var ownerA = current; var oldCompletion = Pause(); var old = profile.RefreshAsync(true); tasks.Add(old); await Idle();
            current = Credential("b"); response = _ => Task.FromResult(Reading(current, 2000000));
            await profile.RefreshAsync(); oldCompletion.SetResult(Reading(ownerA, 1000000)); await old;
            Require(profile.Snapshot?.Lifetime == 2000000 && profile.Snapshot.AccountKey == current.AccountKey, "Late account A response overwrote account B.");
            response = _ => Task.FromException<ProfileUsageSnapshot>(new IOException("Synthetic transport failure"));
            await profile.RefreshAsync(true);
            Require(profile.Status == ProfileUsageStatus.Unavailable && profile.Snapshot?.Lifetime == 2000000, "Transient failure discarded same-account history.");
            var lateFailure = Pause(); var lateFailureTask = profile.RefreshAsync(true); tasks.Add(lateFailureTask); await Idle();
            current = Credential("c"); lateFailure.SetException(new IOException("Synthetic late transport failure")); await lateFailureTask;
            Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.CredentialsUnavailable, "Failed old-account request retained history until the next poll.");
            response = _ => Task.FromResult(Reading(current, 2000000)); await profile.RefreshAsync();
            Button("usage.history.week").Focus();
            Require(pane.IsKeyboardFocusWithin, "Account privacy fixture did not acquire keyboard focus.");
            unavailable = true; await profile.RefreshAsync(); await Idle();
            Require(profile.Status == ProfileUsageStatus.CredentialsUnavailable && profile.Snapshot is null, "Missing credentials retained another account's history.");
            Require(!Descendants<AnimatedMetric>(pane).Any(x => x.FontSize == 20), "Keyboard focus kept account totals visible after identity was lost.");
            var reconnect = OwnedProviderAccess.Enabled
                ? "To view account-wide history, add or select a Codex account in CodeRim Settings."
                : "Codex sign-in is unavailable";
            Require(Descendants<TextBlock>(pane).Any(x => x.Text == reconnect), "Account error status is missing from Usage.");
            unavailable = false; response = _ => Task.FromResult(Reading(current, 2000000)); await profile.RefreshAsync();
            busy = true; await profile.RefreshAsync(); Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.Idle, "Account operation retained history.");
            busy = false; await profile.RefreshAsync();
            var beforeWeek = calls;
            settings.Save(settings.Current with { WeekStart = settings.Current.WeekStart == WeekStart.Monday ? WeekStart.Sunday : WeekStart.Monday });
            await profile.RefreshAsync(); Require(calls == beforeWeek + 1 && profile.Snapshot is not null, "Week-start change did not refetch account totals.");
            var staleDay = Pause(); var dayTask = profile.RefreshAsync(true); tasks.Add(dayTask); await Idle(); now = now.AddDays(1);
            staleDay.SetResult(Reading(current, 7777777)); await dayTask;
            Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.Idle, "Response from the previous calendar day was accepted.");
            response = _ => Task.FromResult(Reading(current, 2000000)); await profile.RefreshAsync();
            var dayFailure = Pause(); var dayFailureTask = profile.RefreshAsync(true); tasks.Add(dayFailureTask); await Idle(); now = now.AddDays(1);
            dayFailure.SetException(new IOException("Synthetic previous-day failure")); await dayFailureTask;
            Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.Idle, "Failed previous-day request retained old totals.");
            response = _ => Task.FromResult(Reading(current, 2000000)); await profile.RefreshAsync();
            var busyFailure = Pause(); var busyFailureTask = profile.RefreshAsync(true); tasks.Add(busyFailureTask); await Idle(); busy = true;
            busyFailure.SetException(new IOException("Synthetic switching failure")); await busyFailureTask;
            Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.Idle, "Failed request during account switch retained old totals.");
            busy = false; response = _ => Task.FromResult(Reading(current, 2000000)); await profile.RefreshAsync();
            var beforeClock = Pause(); var clockTask = profile.RefreshAsync(true); tasks.Add(clockTask); await Idle();
            now = now.AddHours(-1); var beforeClockCalls = calls;
            var changedOffDispatcher = false;
            void OnProfileChanged() => changedOffDispatcher |= !window.Dispatcher.CheckAccess();
            profile.Changed += OnProfileChanged;
            try
            {
                response = _ => Task.FromResult(Reading(current, 3000000));
                await Task.Run(profile.CalendarContextChangedAsync);
                beforeClock.SetResult(Reading(current, 7777777)); await clockTask;
                Require(calls == beforeClockCalls + 1 && profile.Snapshot?.Lifetime == 3000000 && !changedOffDispatcher,
                    "Backward clock change retained an old request or refreshed off the UI dispatcher.");
                var beforeResume = calls; response = _ => Task.FromResult(Reading(current, 4000000));
                await Task.Run(profile.CalendarContextChangedAsync);
                Require(calls == beforeResume + 1 && profile.Snapshot?.Lifetime == 4000000,
                    "Resume invalidation skipped fresh totals inside the normal polling interval.");
            }
            finally { profile.Changed -= OnProfileChanged; }
            var disabledCompletion = Pause(); var disabledTask = profile.RefreshAsync(true); tasks.Add(disabledTask); await Idle();
            Button("history.account.disable").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(!new AppSettingsStore().Current.ProfileSyncEnabled, "Account history disable did not persist.");
            disabledCompletion.SetResult(Reading(current, 8888888)); await disabledTask;
            Require(profile.Snapshot is null && profile.Status == ProfileUsageStatus.Disabled, "Disabling history accepted an in-flight response.");
            var beforeDisabledTimeChange = calls; await Task.Run(profile.CalendarContextChangedAsync);
            Require(calls == beforeDisabledTimeChange && profile.Snapshot is null, "Disabled history fetched after a time-context signal.");
            profile.Dispose(); await Task.Run(profile.CalendarContextChangedAsync);
            Require(calls == beforeDisabledTimeChange, "Disposed history reacted to a queued time-context signal.");
            File.WriteAllText(Path.Combine(directory, "windows-profile-history.json"), JsonSerializer.Serialize(new { completed = true, calls,
                checks = new List<string> { "Fresh installs require opt-in; explicit enable and disable persist; previews remain offline", "Today stays local; server history is never double-counted", "Account and local period details are distinct", "Settings analytics calendar history and details remain local while account history is enabled",
                    "Same-workspace account switch rejects late response", "Transient error retains only same-account snapshot", "Missing credentials and account operations clear history", "Week/day changes invalidate old totals", "Background clock/resume signals marshal to UI and reject late totals", "Disabled/disposed history ignores time signals", "Disable rejects in-flight response" } }));
        }
        catch (Exception error) when (error is not OutOfMemoryException) { failure = error; }
        finally
        {
            void Restore(Action action) { try { action(); } catch (Exception error) when (error is not OutOfMemoryException) { cleanup.Add(error); } }
            foreach (var completion in unfinished) completion.TrySetCanceled();
            Restore(profile.Dispose); Restore(() => window?.Close()); Restore(() => localStore?.Dispose());
            try { await Task.WhenAll(tasks); } catch (OperationCanceledException) { }
            catch (Exception error) when (error is not OutOfMemoryException) { cleanup.Add(error); }
            Restore(() => settings.Save(before));
        }
        if (cleanup.Count > 0) throw new AggregateException("Profile history fixture cleanup failed", failure is null ? cleanup : cleanup.Prepend(failure));
        if (failure is not null) System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
    }
}
