using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using Microsoft.Data.Sqlite;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;
using CodeRim.Windows.ViewModels;

namespace CodeRim.Windows.Views;

internal static partial class NativeSmoke
{
    private static async Task ActivityGroupsRegression(NotchWindow notch, DashboardStore store, AppSettingsStore settings, string directory)
    {
        var before = settings.Current; var previous = store.Sessions; var events = store.Events["codex"]; var details = store.SessionDetails["codex"];
        var previousCursor = store.Readings.GetValueOrDefault("cursor");
        Window? fixture = null; Exception? failure = null; var cleanup = new List<Exception>();
        try
        {
            store.Readings["cursor"] = new("cursor", ReadingState.Ready, [new("quota", "Quota", 25)], DateTimeOffset.Now);
            settings.Save(before with { Visibility = NotchVisibility.AlwaysShow, CompletionSound = false, PeekOnCompletion = false,
                ShowSessionTokens = true, ShowSessionDuration = true, EnabledProviders = before.EnabledProviders.Concat(["codex", "cursor"]).Distinct(StringComparer.Ordinal).ToArray() });
            const string parent = "11111111-1111-4111-8111-111111111111";
            const string child = "22222222-2222-4222-8222-222222222222";
            static string Hash(string value) => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(value)));
            var now = DateTimeOffset.Now;
            store.SessionDetails["codex"] = [new(Hash(child), Hash(parent), [])];
            store.Events["codex"] = [new("parent", now, new(100, 0, 20), SessionId: Hash(parent)),
                new("child", now, new(30, 0, 4), SessionId: Hash(child))];
            var catalogue = Directory.CreateTempSubdirectory("coderim-task-group-");
            try
            {
                var path = Path.Combine(catalogue.FullName, "state.sqlite");
                using (var database = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = path, Pooling = false }.ToString()))
                {
                    database.Open();
                    using var command = database.CreateCommand();
                    command.CommandText = "CREATE TABLE threads(id TEXT PRIMARY KEY,title,cwd,source); "
                        + "INSERT INTO threads VALUES($parent,'Main task','Project',NULL),($child,'Review changes','Project',$spawn)";
                    command.Parameters.AddWithValue("$child", child);
                    command.Parameters.AddWithValue("$parent", parent);
                    command.Parameters.AddWithValue("$spawn", JsonSerializer.Serialize(new { subagent = new { thread_spawn = new { parent_thread_id = parent } } }));
                    command.ExecuteNonQuery();
                }
                var sessions = CodexActivityCatalogue.Enrich([new("agent", "codex", "Unenriched", "waiting", now.AddMinutes(-2))
                    { CodexThreadId = child, UsageSessionId = Hash(child) }, new("other", "codex", "Other project", "busy", now)], path);
                Require(sessions[0] is { Name: "Project", Detail: "Review changes", ParentThreadTitle: "Main task", ParentThreadId: parent },
                    "Stored activity titles and ancestry did not reach the live task group");
                store.UpdateSessionActivity(sessions);
            }
            finally { catalogue.Delete(recursive: true); }
            await store.WaitForSessionTokensAsync("codex");
            var expansion = new SessionExpansionState(); var navigations = 0;
            FrameworkElement Card() => NotchPopover.Create("codex", store, settings.Current, _ => navigations++, availableHeight: 260, expansion);
            fixture = new Window { Width = 320, Height = 400, ShowInTaskbar = false, Content = Card() }; fixture.Show(); await Idle();
            Button Disclosure(string id) => Descendants<Button>(fixture).Single(x => AutomationProperties.GetAutomationId(x) == id);
            Disclosure("notch.sessions.showAll").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(expansion.Expanded && navigations == 0 && fixture.IsVisible, "Task disclosure navigated away instead of expanding inline.");
            var rows = Descendants<Button>(fixture).Where(x => AutomationProperties.GetAutomationId(x).StartsWith("notch.session.", StringComparison.Ordinal)).ToArray();
            Require(rows.Length == 3, "Expanded task groups lost a parent, child or independent task.");
            var context = rows.Single(x => AutomationProperties.GetItemStatus(x) == "Parent chat");
            Require(!Descendants<SessionStatusRing>(context).Any(), "Context-only parent invented a live-state ring.");
            Require(Descendants<TextBlock>(context).Any(x => x.Text == "Main task")
                && Descendants<TextBlock>(context).Any(x => x.Text == "154 tokens"), "Parent chat is missing its title or combined tokens.");
            var childRow = rows.Single(x => AutomationProperties.GetAutomationId(x) == "notch.session.agent");
            Require(Descendants<TextBlock>(childRow).Any(x => x.Text == "↳ Review changes")
                && !Descendants<TextBlock>(childRow).Any(x => x.Text.Contains("tokens", StringComparison.Ordinal)), "Child title or token deduplication differs from the reference.");
            Require(AutomationProperties.GetName(childRow).Contains("of Main task", StringComparison.Ordinal), "Sub-agent accessibility lost parent context.");
            Capture(fixture, Path.Combine(directory, "windows-task-groups-expanded.png"));
            fixture.Content = Card(); await Idle();
            Require(Descendants<Button>(fixture).Any(x => AutomationProperties.GetAutomationId(x) == "notch.sessions.showLess"), "A popup refresh discarded expansion state.");
            Disclosure("notch.sessions.showLess").RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(!expansion.Expanded && navigations == 0, "Collapse navigated away or failed to reset state.");
            Capture(fixture, Path.Combine(directory, "windows-task-groups-collapsed.png"));
            fixture.Close(); fixture = null;
            var crowded = store.Sessions.Concat(Enumerable.Range(0, 40).Select(index => new SessionActivity("extra-" + index,
                "codex", "Additional task " + index, "idle", now))).ToArray();
            store.UpdateSessionActivity(crowded); notch.OpenProvider("codex"); await Idle();
            var showAll = Descendants<Button>(notch.PopupContent!).Single(x => AutomationProperties.GetAutomationId(x) == "notch.sessions.showAll");
            showAll.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); await Idle();
            Require(notch.PopupContent!.IsKeyboardFocusWithin, "Native task disclosure did not retain keyboard focus.");
            var changed = crowded.Select(x => x.Id == "agent" ? x with { Detail = "Changed after expansion", State = "busy" } : x).ToArray();
            var notifications = 0;
            System.ComponentModel.PropertyChangedEventHandler countChanges = (_, _) => notifications++;
            store.PropertyChanged += countChanges;
            try
            {
                store.UpdateSessionActivity(changed);
                Require(notifications == 1, "Task mutation did not publish exactly one state change.");
                store.UpdateSessionActivity(changed);
                Require(notifications == 1, "An unchanged task snapshot published a duplicate change.");
                await MotionUntil(() => notch.PopupContent is { } content && content.IsKeyboardFocusWithin
                    && Descendants<TextBlock>(content).Any(x => x.Text == "↳ Changed after expansion"),
                    "Focused expanded popup stopped applying live task updates.");
            }
            finally
            {
                store.PropertyChanged -= countChanges;
                try
                {
                    File.WriteAllText(Path.Combine(directory, "windows-task-groups-live-state.json"), JsonSerializer.Serialize(new {
                        notifications, popupOpen = notch.PopupIsOpen, focused = notch.PopupContent?.IsKeyboardFocusWithin,
                        focusId = Keyboard.FocusedElement is DependencyObject currentFocus ? AutomationProperties.GetAutomationId(currentFocus) : null,
                        updatedTitle = notch.PopupContent is { } content && Descendants<TextBlock>(content).Any(x => x.Text == "↳ Changed after expansion") }));
                }
                catch (Exception error) when (error is not OutOfMemoryException) { cleanup.Add(error); }
            }
            Require(Keyboard.FocusedElement is DependencyObject focus && AutomationProperties.GetAutomationId(focus) == "notch.sessions.showLess",
                "Live task refresh stole disclosure keyboard focus.");
            var taskScroll = Descendants<ScrollViewer>(notch.PopupContent!).Single();
            Require(taskScroll.ScrollableHeight > 80, "Expanded task fixture is not scrollable.");
            taskScroll.ScrollToVerticalOffset(60); await Idle();
            // The production ten-second tick may replace the popup across any
            // await. Exercise that path explicitly and reacquire live controls;
            // a detached old ScrollViewer is not evidence of preserved state.
            var beforeClock = notch.PopupContent!;
            string? PopupProvider() => notch.PopupContent is { } current ? Descendants<ProviderMark>(current).FirstOrDefault()?.ProviderId : null;
            Require(PopupProvider() == "codex" && Math.Abs(Descendants<ScrollViewer>(beforeClock).Single().VerticalOffset - 60) < .1,
                "Expanded task fixture did not reach a nonzero scroll position in the current popup.");
            notch.RefreshPopupClock(); await Idle();
            var clockReplaced = !ReferenceEquals(beforeClock, notch.PopupContent);
            var preservedPopup = notch.PopupContent!; var preservedFocus = Keyboard.FocusedElement;
            taskScroll = Descendants<ScrollViewer>(preservedPopup).Single();
            string? FocusId() => Keyboard.FocusedElement is DependencyObject focused ? AutomationProperties.GetAutomationId(focused) : null;
            var clockState = new { replaced = clockReplaced, open = notch.PopupIsOpen, provider = PopupProvider(), focusId = FocusId(), offset = taskScroll.VerticalOffset };
            File.WriteAllText(Path.Combine(directory, "windows-task-groups-membership-state.json"), JsonSerializer.Serialize(new { clockState }));
            Require(clockReplaced && notch.PopupIsOpen && clockState.provider == "codex" && FocusId() == "notch.sessions.showLess" && Math.Abs(taskScroll.VerticalOffset - 60) < .1,
                "Production clock refresh lost disclosure focus or the current popup scroll position.");
            Require(Descendants<ProviderRing>(notch).Any(x => x.ProviderId == "cursor"), "Unrelated provider was absent before the membership change.");
            store.Readings["cursor"] = new("cursor", ReadingState.Error, []); notch.RefreshReadings();
            // No dispatcher yield here: membership itself must retain the
            // mounted popup and focused control, independently of the clock.
            var membershipState = new { removed = !Descendants<ProviderRing>(notch).Any(x => x.ProviderId == "cursor"), open = notch.PopupIsOpen,
                samePopup = ReferenceEquals(preservedPopup, notch.PopupContent), sameFocus = ReferenceEquals(preservedFocus, Keyboard.FocusedElement),
                provider = PopupProvider(), focusId = FocusId(), offset = taskScroll.VerticalOffset };
            File.WriteAllText(Path.Combine(directory, "windows-task-groups-membership-state.json"), JsonSerializer.Serialize(new { clockState, membershipState }));
            Require(membershipState.removed && membershipState.open && membershipState.provider == "codex" && membershipState.samePopup && membershipState.sameFocus
                && Math.Abs(membershipState.offset - 60) < .1,
                "Membership reconciliation synchronously replaced the popup, focus or scroll state.");
            await Idle();
            var settledPopup = notch.PopupContent;
            var settledState = new { open = notch.PopupIsOpen, provider = PopupProvider(), focusId = FocusId(),
                expanded = settledPopup is not null && Descendants<Button>(settledPopup).Any(x => AutomationProperties.GetAutomationId(x) == "notch.sessions.showLess"),
                offset = settledPopup is null ? -1 : Descendants<ScrollViewer>(settledPopup).Single().VerticalOffset };
            File.WriteAllText(Path.Combine(directory, "windows-task-groups-membership-state.json"), JsonSerializer.Serialize(new { clockState, membershipState, settledState }));
            Require(settledState.open && settledState.expanded && settledState.provider == "codex" && settledState.focusId == "notch.sessions.showLess" && Math.Abs(settledState.offset - 60) < .1,
                "Unrelated provider failure reset the expanded task popup, disclosure focus or nonzero scroll position.");
            Capture(notch.PopupContent!, Path.Combine(directory, "windows-task-groups-live.png"));
            File.WriteAllText(Path.Combine(directory, "windows-task-groups.json"), JsonSerializer.Serialize(new { completed = true,
                checks = new List<string> { "Parent and children stay together", "Context parent has no live ring or duration", "Only parent displays combined tokens",
                    "Inline expansion and collapse preserve the popup", "Expansion survives content refresh", "Sub-agent accessibility includes parent title",
                    "Production popup applies live task changes while preserving disclosure keyboard focus",
                    "Unrelated provider failure preserves the expanded task popup, disclosure focus and nonzero scroll position",
                    "Production clock replacement preserves disclosure focus and the current popup nonzero scroll position" } }));
        }
        catch (Exception error) when (error is not OutOfMemoryException) { failure = error; }
        finally
        {
            void Restore(Action action) { try { action(); } catch (Exception error) when (error is not OutOfMemoryException) { cleanup.Add(error); } }
            Restore(() => fixture?.Close());
            Restore(() => notch.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(notch), Environment.TickCount, Key.Escape)
                { RoutedEvent = Keyboard.PreviewKeyDownEvent }));
            Restore(() => { store.Events["codex"] = events; store.SessionDetails["codex"] = details; store.UpdateSessionActivity(previous); });
            Restore(() => { if (previousCursor is null) store.Readings.Remove("cursor"); else store.Readings["cursor"] = previousCursor; });
            Restore(() => settings.Save(before));
        }
        if (cleanup.Count > 0) throw new AggregateException("Task grouping fixture cleanup failed.", failure is null ? cleanup : cleanup.Prepend(failure));
        if (failure is not null) System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
    }
}
