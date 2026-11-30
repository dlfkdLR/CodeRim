using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;
using CodeRim.Windows.ViewModels;

namespace CodeRim.Windows.Views;

internal static partial class NativeSmoke
{
    private static async Task DenseTimelineRegression(DashboardStore store, AppSettingsStore settings,
        string directory, Func<Window, Task>? observe = null)
    {
        using var publication = new AnalyticsPublicationFixture(store, "codex");
        var previousSettings = settings.Current;
        var previousEvents = store.Events.GetValueOrDefault("codex");
        var previousUsage = store.Usage.GetValueOrDefault("codex");
        Window? window = null;
        try
        {
            settings.Save(previousSettings with { CostEstimatesEnabled = true, UsageProvider = "codex" });
            var date = new DateTime(2026, 9, 28, 0, 0, 0, DateTimeKind.Local);
            var through = new DateTimeOffset(date.AddHours(15));
            var events = new List<UsageEvent>();
            foreach (var (days, count) in new[] { (-10, 256), (-1, 768), (0, 512) })
            {
                var noon = new DateTimeOffset(date.AddDays(days).AddHours(12));
                for (var i = 0; i < count; i++)
                    events.Add(new($"dense-{days}-{i}", noon.AddSeconds(i), new(1000, 0, 0, 0),
                        i % 4 == 0 ? "unpriced-fixture" : "gpt-5.6-sol") { PricingContext = PricingContext.Standard });
            }
            store.Events["codex"] = events;
            store.Usage["codex"] = UsageAggregation.Aggregate(events, through, settings.Current.WeekStart, false);
            store.RecordLocalAnalyticsRead("codex", through);
            var pane = new UsagePane(store, settings, "codex", _ => { }, initialSection: SettingsUsageSection.Overview);
            window = new Window { Content = pane, Width = 550, Height = 650, Title = "Activity chart",
                WindowStartupLocation = WindowStartupLocation.CenterScreen };
            window.Show();
            await Idle();
            Descendants<Button>(pane).Single(b => AutomationProperties.GetAutomationId(b) == "usage.destination.activity")
                .RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            await Idle();
            foreach (var (range, total, day, count) in new[] { ("today", 512, 0, 512), ("7d", 1280, -1, 768), ("30d", 1536, -10, 256) })
            {
                Descendants<RadioButton>(pane).Single(b => AutomationProperties.GetAutomationId(b) == "usage.range." + range).IsChecked = true;
                await Idle();
                Require(Descendants<TextBlock>(pane).Any(b => b.FontSize == 28 && b.Text == (total * 1000).ToString("N0", CultureInfo.CurrentCulture)),
                    "Incorrect total for " + range);
                var start = new DateTimeOffset(date.AddDays(day).AddHours(range == "today" ? 12 : 0)).ToUnixTimeSeconds();
                Button Bar(string kind) => Descendants<Button>(pane).Single(b =>
                    AutomationProperties.GetAutomationId(b) == $"usage.bucket.{kind}.{start}");
                var expected = (count * 1000).ToString("N0", CultureInfo.CurrentCulture);
                var amount = (count * 0.003m).ToString("N4", CultureInfo.CurrentCulture);
                Require(AutomationProperties.GetName(Bar("tokens")).EndsWith(": " + expected + " tokens", StringComparison.Ordinal)
                    && AutomationProperties.GetName(Bar("cost")).EndsWith(": $" + amount + " · partial", StringComparison.Ordinal),
                    "Incorrect chart labels for " + range);
                Bar("cost").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                await Idle();
                var details = Descendants<StackPanel>(pane).Single(p => AutomationProperties.GetAutomationId(p) == "usage.bucket-details");
                var text = Descendants<TextBlock>(details).Select(b => b.Text).ToHashSet(StringComparer.Ordinal);
                Require(text.Contains(expected) && text.Contains("Estimated API cost subtotal") && text.Contains("Pricing unavailable: unpriced-fixture"),
                    "Incorrect selected interval for " + range);
                if (range == "30d") details.BringIntoView();
            }
            await Idle();
            if (observe is null) Capture(pane, Path.Combine(directory, "windows-analytics-dense-timeline.png"));
            else await observe(window);
        }
        finally
        {
            window?.Close();
            if (previousEvents is null) store.Events.Remove("codex"); else store.Events["codex"] = previousEvents;
            if (previousUsage is null) store.Usage.Remove("codex"); else store.Usage["codex"] = previousUsage;
            settings.Save(previousSettings);
        }
    }
}
