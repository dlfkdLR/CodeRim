using System.Globalization;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Providers;

public static class ProviderParsers
{
    public static IReadOnlyList<LimitWindow> Codex(JsonElement root)
    {
        var result = new List<LimitWindow>();
        var buckets = Get(root, "rateLimitsByLimitId");
        (string Id, JsonElement Bucket)[] groups = buckets.ValueKind == JsonValueKind.Object
            ? buckets.EnumerateObject().Select(p => (Id: p.Name, Bucket: p.Value))
                .OrderBy(p => p.Id, StringComparer.Ordinal).ToArray()
            : [];
        if (groups.Length == 0) groups = [("codex", Get(root, "rateLimits"))];

        // Keep the original JsonElements on this side of the boundary. The two
        // positions stay fixed even if the primary window is invalid.
        Span<CodexQuota.Pair> pairs = groups.Length <= 8
            ? stackalloc CodexQuota.Pair[groups.Length] : new CodexQuota.Pair[groups.Length];
        for (var i = 0; i < groups.Length; i++)
        {
            var bucket = groups[i].Bucket;
            pairs[i] = new(ReadCodexSlot(Get(bucket, "primary")), ReadCodexSlot(Get(bucket, "secondary")));
        }
        CodexQuota.Normalize(pairs);
        for (var i = 0; i < groups.Length; i++)
        {
            var (id, bucket) = groups[i];
            var name = AccountLimitName(Text(bucket, "limitName")) ?? AccountLimitName(Text(bucket, "modelName"));
            AddCodexSlot(result, id, name, "primary", pairs[i].Primary);
            AddCodexSlot(result, id, name, "secondary", pairs[i].Secondary);
        }
        result = result.OrderBy(window => AccountLimitPresentation.Name(window, "codex"), StringComparer.Ordinal)
            .ThenBy(window => window.DurationMinutes).ToList();
        var credits = Get(root, "rateLimitResetCredits");
        var count = CodexInteger(FirstPresent(credits, "availableCount", "count"));
        if (count < 0) count = 0;
        var unlimited = Get(credits, "unlimited").ValueKind == JsonValueKind.True;
        var expiry = CodexDate(FirstPresent(credits, "expiresAt", "expiry", "resetsAt"));
        if (count is not null || unlimited || expiry is not null)
            result.Add(new("rate-limit-reset-credits", "Reset credits", ResetsAt: expiry, RemainingCount: unlimited ? null : count,
                Unit: "resets", DisplayValue: unlimited ? "Unlimited resets" : count is null ? "Reset count unavailable" : null));
        return result;
    }
    private static CodexQuota.Slot ReadCodexSlot(JsonElement window) => new(
        CodexInteger(Get(window, "windowDurationMins")) ?? 0,
        Number(window, "usedPercent") ?? double.NaN,
        Number(window, "remainingPercent") ?? double.NaN,
        Number(window, "resetsAt") ?? double.NaN);

    private static void AddCodexSlot(List<LimitWindow> result, string id, string? name, string slot, CodexQuota.Slot window)
    {
        if (window.Duration == 0) return;
        var duration = checked((int)window.Duration);
        var prefix = id.Equals("codex", StringComparison.OrdinalIgnoreCase) ? "" : id + " · ";
        result.Add(new LimitWindow(id + "." + slot, prefix + AccountLimitPresentation.WindowLabel(duration),
            window.Used, CodexDate(window.Reset), duration, AccountLimitName: name));
    }

    private static JsonElement FirstPresent(JsonElement root, params string[] names)
    {
        foreach (var name in names) if (Get(root, name) is var value && value.ValueKind != JsonValueKind.Undefined) return value;
        return default;
    }
    private static long? CodexInteger(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Number) return null;
        if (value.TryGetInt64(out var integer)) return integer;
        return value.TryGetDouble(out var number) && double.IsFinite(number) && number >= long.MinValue && number < 9223372036854775808d
            && Math.Truncate(number) == number ? (long)number : null;
    }
    private static DateTimeOffset? CodexDate(JsonElement value) =>
        value.ValueKind == JsonValueKind.Number && value.TryGetDouble(out var seconds) ? CodexDate(seconds) : null;

    private static DateTimeOffset? CodexDate(double seconds)
    {
        if (!double.IsFinite(seconds)) return null;
        try { return DateTimeOffset.UnixEpoch.AddSeconds(seconds); }
        catch (ArgumentOutOfRangeException) { return null; }
    }
    private static string? AccountLimitName(string? value)
    {
        var text = value?.Trim();
        return string.IsNullOrEmpty(text) || System.Text.Encoding.UTF8.GetByteCount(text) > 256 || text.Any(char.IsControl) ? null : text;
    }
    public static IReadOnlyList<LimitWindow> Claude(JsonElement root) => Claude(root, null);

    public static IReadOnlyList<LimitWindow> CapturedClaude(JsonElement root)
    {
        var marker = Get(root, "captureResetText");
        var captured = marker.ValueKind switch
        {
            JsonValueKind.True => Date(Get(root, "updatedAt")),
            JsonValueKind.String => Date(marker),
            _ => null
        };
        return Claude(root, captured);
    }

    private static List<LimitWindow> Claude(JsonElement root, DateTimeOffset? captured)
    {
        var limits = Get(root, "rate_limits");
        var result = new List<LimitWindow>();
        foreach (var (id, name, duration) in new[] { ("five_hour", "5 hours", 300), ("seven_day", "Weekly", 10080) })
        {
            var window = Get(limits, id);
            if (Number(window, "used_percentage") is { } percent && percent is >= 0 and <= 100)
            {
                var raw = Get(window, "resets_at");
                var reset = captured is { } at && raw.ValueKind == JsonValueKind.String
                    ? CapturedClaudeDate(raw.GetString()!, at) : Date(raw);
                result.Add(new LimitWindow(id, name, percent, reset, duration));
            }
        }
        return result;
    }
    // Invariant parsing asks its calendar for today's year/month/day only where
    // the incoming text omitted them. Supply the original callback's date instead.
    private sealed class CaptureCalendar(DateTime date) : GregorianCalendar
    {
        internal DateTime DefaultDate { get; set; } = date;
        public override int GetYear(DateTime time) => DefaultDate.Year;
        public override int GetMonth(DateTime time) => DefaultDate.Month;
        public override int GetDayOfMonth(DateTime time) => DefaultDate.Day;
    }

    private static DateTimeOffset? CapturedClaudeDate(string text, DateTimeOffset captured)
    {
        var now = DateTimeOffset.UtcNow;
        if (captured.UtcDateTime.Date == now.UtcDateTime.Date
            && DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var current)
            && DayAtOffset(captured, current.Offset) == DayAtOffset(now, current.Offset))
            return UnixDate(current.ToUnixTimeSeconds(), milliseconds: false);

        var calendar = new CaptureCalendar(captured.UtcDateTime.Date);
        var format = (DateTimeFormatInfo)DateTimeFormatInfo.InvariantInfo.Clone();
        format.Calendar = calendar;
        if (!DateTimeOffset.TryParse(text, format, DateTimeStyles.AssumeUniversal, out var date)) return null;

        // A time-only value with an explicit offset defaults to the day at that offset.
        var localDate = DayAtOffset(captured, date.Offset);
        if (localDate != calendar.DefaultDate)
        {
            calendar.DefaultDate = localDate;
            if (!DateTimeOffset.TryParse(text, format, DateTimeStyles.AssumeUniversal, out date)) return null;
        }
        return UnixDate(date.ToUnixTimeSeconds(), milliseconds: false);
    }

    private static DateTime DayAtOffset(DateTimeOffset instant, TimeSpan offset) =>
        new DateTime(Math.Clamp(instant.UtcTicks + offset.Ticks, DateTime.MinValue.Ticks, DateTime.MaxValue.Ticks), DateTimeKind.Unspecified).Date;

#if CODERIM_RUST_ACCOUNTING
    internal static LimitWindow[]? ReadCopilotResponse(ReadOnlySpan<byte> body)
    {
        // Reserve one object for the root and one for the quota dictionary. An extra
        // brace in a string or nested metadata only selects the full managed reader.
        if (body.Count((byte)'{') > RustCopilotQuota.Capacity + 2) return null;
        Span<RustCopilotQuota.Row> rows = stackalloc RustCopilotQuota.Row[RustCopilotQuota.Capacity];
        var count = RustCopilotQuota.Read(body, rows, out var dates);
        if (count < 0) return null;

        static string TextAt(ReadOnlySpan<byte> bytes, nuint offset, nuint length) =>
            System.Text.Encoding.UTF8.GetString(bytes.Slice(checked((int)offset), checked((int)length)));

        static DateTimeOffset? Reset(ReadOnlySpan<byte> bytes, RustCopilotQuota.Stamp stamp) => stamp.Kind switch
        {
            1 => ParseDateText(TextAt(bytes, stamp.Offset, stamp.Length)),
            2 => UnixDate(stamp.Number, milliseconds: false),
            _ => null
        };

        var result = new LimitWindow[count];
        for (var i = 0; i < count; i++)
        {
            ref readonly var row = ref rows[i];
            var id = TextAt(body, row.IdOffset, row.IdLength);
            var reset = Reset(body, row.Reset) ?? Reset(body, dates.Utc) ?? Reset(body, dates.Day);
            result[i] = new(id, id.Replace('_', ' '), row.Percent >= 0 ? row.Percent : null, reset,
                UsedCount: row.Used >= 0 ? row.Used : null, RemainingCount: row.Remaining >= 0 ? row.Remaining : null,
                Unit: "requests");
        }
        return result;
    }
#endif
    public static IReadOnlyList<LimitWindow> Copilot(JsonElement root)
    {
        var quotas = Get(root, "quota_snapshots");
        if (quotas.ValueKind != JsonValueKind.Object) return [];
        var result = new List<LimitWindow>();
        var premiumCount = 0;
        foreach (var quota in quotas.EnumerateObject())
        {
            var id = quota.Name;
            var q = quota.Value;
            if (Get(q, "unlimited").ValueKind == JsonValueKind.True) continue;
            var total = Number(q, "entitlement"); var used = Number(q, "used"); var remaining = Number(q, "remaining");
            if (total == 0 || used is null && remaining is null) continue;
            if (result.Count >= ProviderReading.MaximumWindows) throw new InvalidDataException("Too many Copilot quotas.");
            var reset = Date(Get(q, "reset_date")) ?? Date(Get(root, "quota_reset_date_utc")) ?? Date(Get(root, "quota_reset_date"));
            var window = new LimitWindow(id, id.Replace('_', ' '),
                total > 0 ? Math.Max(0, used ?? total.Value - remaining!.Value) / total * 100 : null,
                reset, UsedCount: Count(q, "used"), RemainingCount: Count(q, "remaining"), Unit: "requests");
            if (id == "premium_interactions") result.Insert(premiumCount++, window);
            else result.Add(window);
        }
        return result;
    }
    public static IReadOnlyList<LimitWindow> Glm(JsonElement root)
    {
        if (Number(root, "code") is { } code && code != 200 || Get(root, "success").ValueKind == JsonValueKind.False) throw new InvalidDataException("GLM did not return a successful reading.");
        var limits = Get(Get(root, "data"), "limits");
        if (limits.ValueKind != JsonValueKind.Array) return [];
        var result = new List<LimitWindow>();
        foreach (var limit in limits.EnumerateArray())
        {
            var unit = Number(limit, "unit"); var number = Number(limit, "number");
            var type = Text(limit, "type");
            var label = type == "TIME_LIMIT" ? "MCP (1 month)" : unit == 3 ? $"{number} hours" : unit == 6 ? $"{number} weeks" : "Usage";
            var percent = Number(limit, "percentage");
            var tokens = type == "TOKENS_LIMIT" ? Count(limit, "currentValue") : null;
            if (percent is null && tokens is null) continue;
            result.Add(new LimitWindow(label, label, percent >= 0 ? percent : null,
                Date(Get(limit, "nextResetTime"), milliseconds: true),
                (int)Math.Clamp((unit == 3 ? 60 : unit == 6 ? 10080 : 0) * (number ?? 0), 0, int.MaxValue),
                UsedCount: tokens, Unit: tokens.HasValue ? "tokens" : null));
        }
        return result;
    }
    internal static bool IsUniqueObject(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Object) return false;
        var names = new HashSet<string>(StringComparer.Ordinal);
        return value.EnumerateObject().All(property => names.Add(property.Name));
    }
    public static JsonElement Get(JsonElement root, string name) => root.ValueKind == JsonValueKind.Object && root.TryGetProperty(name, out var result) ? result : default;
    public static string? Text(JsonElement root, string name) => Get(root, name).ValueKind == JsonValueKind.String ? Get(root, name).GetString() : null;
    public static double? Number(JsonElement root, string name)
    {
        var item = Get(root, name);
        return item.ValueKind == JsonValueKind.Number && item.TryGetDouble(out var value) && double.IsFinite(value) ? value : null;
    }
    public static long? Count(JsonElement root, string name) => Number(root, name) is { } number && number >= 0 && number <= 1e15 && Math.Truncate(number) == number ? (long)number : null;
    public static DateTimeOffset? Date(JsonElement value, bool milliseconds = false)
    {
        if (value.ValueKind == JsonValueKind.String) return ParseDateText(value.GetString());
        return value.ValueKind == JsonValueKind.Number && value.TryGetDouble(out var number) ? UnixDate(number, milliseconds) : null;
    }

    private static DateTimeOffset? ParseDateText(string? text) =>
        DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var date) ? date : null;

    private static DateTimeOffset? UnixDate(double number, bool milliseconds)
    {
        if (!double.IsFinite(number) || number <= 0) return null;
        try { return DateTimeOffset.UnixEpoch.AddSeconds(milliseconds || number > 10_000_000_000 ? number / 1000 : number); }
        catch (ArgumentOutOfRangeException) { return null; }
    }
}
