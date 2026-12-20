using System.Reflection;
using System.Globalization;
using System.Text.Json;

namespace CodeRim.Core.Domain;

public enum ReadingState { Ready, Loading, Partial, Stale, NeedsAuth, Unsupported, Unavailable, Error, Disabled }
public sealed record LimitWindow(string Id, string Name, double? UsedPercent = null, DateTimeOffset? ResetsAt = null,
    int DurationMinutes = 0, long? UsedCount = null, long? RemainingCount = null, string? Unit = null, string? DisplayValue = null,
    [property: System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)] string? Group = null,
    [property: System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)] string? AccountLimitName = null)
{
    public double? RemainingPercent => UsedPercent is { } value ? Math.Clamp(100 - value, 0, 100) : null;
}
public sealed record ProviderCostEntry(string Date, string? Model, long? InputTokens, long? OutputTokens,
    long? ReasoningTokens, long? Requests, double? Cost, double? EstimatedCost);
public sealed record ProviderCostUsage(string Currency, int HistoryDays, string HistoryLabel,
    string? WindowEnd, IReadOnlyList<ProviderCostEntry> Entries, bool AllowCredits = false)
{
    public void Validate() => Validate(decoded: false);

    // The deserializer exclusively owns these freshly created entries. Public
    // validation also accepts caller-defined or mutable collections.
    internal void ValidateDecoded() => Validate(decoded: true);

    private void Validate(bool decoded)
    {
        if (string.IsNullOrWhiteSpace(Currency) || Currency.Length > 16 || string.IsNullOrWhiteSpace(HistoryLabel)
            || HistoryLabel.Length > 256 || HistoryDays is < 1 or > 366 || Entries is null || Entries.Count > 10000
            || WindowEnd is { } end && !ValidDate(end))
            throw new InvalidDataException("Invalid provider activity.");
        bool canonicalDates = false;
#if CODERIM_RUST_ACCOUNTING
        if (decoded && Entries is List<ProviderCostEntry> { Count: >= 16 } rows) canonicalDates = AllDatesCanonical(rows);
#endif
        foreach (var row in Entries)
            if (row is null || (!canonicalDates && !ValidDate(row.Date)) || row.Model?.Length > 1024
                || row.InputTokens < 0 || row.OutputTokens < 0 || row.ReasoningTokens < 0 || row.Requests < 0
                || row.Cost is { } cost && (!double.IsFinite(cost) || !AllowCredits && cost < 0)
                || row.EstimatedCost is { } estimated && (!double.IsFinite(estimated) || !AllowCredits && estimated < 0)
                || !AllowCredits && row.EstimatedCost > row.Cost)
                throw new InvalidDataException("Invalid provider activity entry.");
    }
#if CODERIM_RUST_ACCOUNTING
    private static bool AllDatesCanonical(List<ProviderCostEntry> rows)
    {
        const int width = 10;
        Span<char> batch = stackalloc char[width * Services.RustCostActivityTotals.BatchSize];
        int filled = 0;
        foreach (var entry in rows)
        {
            if (entry?.Date is not { Length: width } date) return false;
            date.AsSpan().CopyTo(batch[filled..]);
            filled += width;
            if (filled == batch.Length)
            {
                if (!Services.RustCostActivityTotals.CanonicalDates(batch)) return false;
                filled = 0;
            }
        }
        return filled == 0 || Services.RustCostActivityTotals.CanonicalDates(batch[..filled]);
    }
#endif
    private static bool ValidDate(string value) => DateOnly.TryParseExact(value, "yyyy-MM-dd",
        CultureInfo.InvariantCulture, DateTimeStyles.None, out _);
}
// An in-flight, successful account response can update (or clear) the plan even
// when a later usage request fails. Null update means no new account evidence.
public sealed record ProviderAccountPlanUpdate(string? Plan);
public sealed record ProviderReading(string Id, ReadingState State, IReadOnlyList<LimitWindow> Windows,
    DateTimeOffset? UpdatedAt = null, string? Message = null, string? Plan = null, ProviderCostUsage? CostUsage = null,
    [property: System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)] ProviderAccountMetadata? Account = null)
{
    [System.Text.Json.Serialization.JsonIgnore]
    public ProviderAccountPlanUpdate? AccountPlanUpdate { get; init; }
    public LimitWindow? Headline => Windows.Count == 0 ? null : Id is "codex" or "claude"
        ? LocalHeadline(Windows) : Windows[0];
    internal static LimitWindow? LocalHeadline(IReadOnlyList<LimitWindow> windows) =>
        windows.Where(x => x.UsedPercent is { } used && double.IsFinite(used)).MaxBy(x => x.UsedPercent)
        ?? (windows.Count == 0 ? null : windows[0]);
    internal const int MaximumWindows = 512;
    internal void Validate(string expectedId)
    {
        if (Id != expectedId || !Enum.IsDefined(State) || Windows is null || Windows.Count > MaximumWindows)
            throw new InvalidDataException("Invalid provider cache.");
        CostUsage?.Validate();
        Account?.Validate();
        var windows = new HashSet<string>(Windows.Count, StringComparer.Ordinal);
        foreach (var window in Windows)
            if (window is null || string.IsNullOrWhiteSpace(window.Id) || !windows.Add(window.Id) || string.IsNullOrWhiteSpace(window.Name)
                || window.DurationMinutes < 0 || window.UsedCount < 0 || window.RemainingCount < 0
                || window.AccountLimitName is { } name && (string.IsNullOrWhiteSpace(name) || System.Text.Encoding.UTF8.GetByteCount(name) > 256 || name.Any(char.IsControl))
                || window.UsedPercent is { } percent && (!double.IsFinite(percent) || percent < 0))
                throw new InvalidDataException("Invalid quota window.");
    }
    public bool IsStale(DateTimeOffset now)
    {
        if (UpdatedAt is not { } updated) return true;
        var age = now - updated;
        // Account stores have distinct source-clock policies on Mac. Codex
        // quota resets do not invalidate an otherwise recent server reading.
        if (Id == "codex") return age >= TimeSpan.FromMinutes(5) || age < -TimeSpan.FromMinutes(1);
        if (Id == "claude") return age > TimeSpan.FromMinutes(15) || age < -TimeSpan.FromMinutes(5)
            || Windows.Any(window => window.ResetsAt <= now);
        return age > TimeSpan.FromMinutes(5) || age < -TimeSpan.FromMinutes(1) || Windows.Any(window => window.ResetsAt <= now);
    }
    // A partial reading ages like a complete one: an old partial number must not read as a current partial read.
    public ProviderReading Evaluated(DateTimeOffset now) => State is ReadingState.Ready or ReadingState.Partial && IsStale(now) ? this with { State = ReadingState.Stale } : this;
}
public sealed record ProviderDefinition(string Id, string Name, string Summary, string[] EnvironmentKeys)
{
    public bool HasLocalHistory => Id is "codex" or "claude";
    public string GuideUrl => "https://github.com/dlfkdLR/CodeRim/blob/main/docs/providers/" + Id + ".md";
}
public static class ProviderCatalog
{
    private static readonly JsonSerializerOptions Options = new() { PropertyNameCaseInsensitive = true };
    public static IReadOnlyList<ProviderDefinition> All { get; } = ReadResource<ProviderDefinition[]>("providers.json");
    public static ProviderDefinition? Find(string id) => All.FirstOrDefault(x => x.Id == id);
    internal static T ReadResource<T>(string name)
    {
        using var stream = typeof(ProviderCatalog).Assembly.GetManifestResourceStream("CodeRim.Core.Resources." + name)
            ?? throw new InvalidOperationException("Missing bundled catalog");
        return JsonSerializer.Deserialize<T>(stream, Options)!;
    }
}
public enum NotchEdge { Right, Left, Top, Bottom }
public enum NotchVisibility { OnHover, AlwaysShow, Hidden }
public enum RingColorMode { Usage, Fixed, Gradient }
public readonly record struct ScreenArea(double X, double Y, double Width, double Height);
public static class NotchGeometry
{
    public static (double X, double Y) Place(ScreenArea area, double width, double height, NotchEdge edge, double offset)
    {
        var x = area.X + (area.Width - width) / 2 + offset;
        var y = area.Y + (area.Height - height) / 2 + offset;
        return edge switch
        {
            NotchEdge.Right => (area.X + area.Width - width, Clamp(y, area.Y, area.Y + area.Height - height)),
            NotchEdge.Left => (area.X, Clamp(y, area.Y, area.Y + area.Height - height)),
            NotchEdge.Top => (Clamp(x, area.X, area.X + area.Width - width), area.Y),
            _ => (Clamp(x, area.X, area.X + area.Width - width), area.Y + area.Height - height)
        };
    }
    private static double Clamp(double value, double min, double max) => max < min ? min : Math.Clamp(value, min, max);
    public static string BandColor(double? used, string accent = "#00FF88") => used is >= 70 ? "#FF3F00" : used is >= 50 ? "#F2FF00" : accent;
}

/// Announces 80% and 100% once per climb. Remembered per provider and account: reaching 100% on one
/// account says nothing about the account switched to next. When the same headline window's reset moves
/// to a later period, the climb starts over even if its low readings were never seen.
public sealed class ThresholdTracker
{
    private readonly Dictionary<string, (byte Level, string? Window, DateTimeOffset? ResetsAt)> levels = new(StringComparer.Ordinal);
    public IReadOnlyList<int> Observe(ProviderReading reading, DateTimeOffset now, string? account = null)
    {
        ArgumentNullException.ThrowIfNull(reading);
        if (reading.State != ReadingState.Ready || reading.IsStale(now)) return [];
        // The official Codex reader captures the raw plan with this account's quota.
        // Do not re-read the vault or use a hidden window to advance alert memory.
        var headline = reading.Id == "codex"
            ? ProviderReading.LocalHeadline(CodexPlanLimits.MeteredWindows(reading.Windows, reading.Plan))
            : reading.Headline;
        if (headline?.UsedPercent is not { } percent || !double.IsFinite(percent)) return [];
        var key = reading.Id + "|" + account;
        levels.TryGetValue(key, out var memory);
        var same = memory.Window == headline.Id;
        var shift = same && headline.ResetsAt is { } next && memory.ResetsAt is { } last ? next - last : TimeSpan.Zero;
#if CODERIM_RUST_ACCOUNTING
        var (level, alerts) = Services.RustThreshold.Observe(memory.Level, percent, shift.Ticks);
#else
        byte level = percent >= 100 ? (byte)100 : percent >= 80 ? (byte)80 : (byte)0;
        var old = shift > TimeSpan.FromMinutes(30) ? 0 : memory.Level;
        var alerts = (old < 80 && level >= 80 ? 1 : 0) | (old < 100 && level >= 100 ? 2 : 0);
#endif
        levels[key] = (level, headline.Id, headline.ResetsAt ?? (same ? memory.ResetsAt : null));
        return alerts switch { 1 => [80], 2 => [100], 3 => [80, 100], _ => [] };
    }
}
