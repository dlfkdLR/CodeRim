using System.Globalization;
using System.Runtime.InteropServices;

namespace CodeRim.Windows.Services;

internal enum AnalyticsDateStyle { Day, Time, DayAndTime, AxisSecond, AxisHour, AxisDay }

/// <summary>ICU date styles and axis templates exported from the Mac analytics reference.</summary>
internal static class AnalyticsDateText
{
    private static readonly Dictionary<string, string[]> ReferencePatterns = LoadReferencePatterns();

    private static Dictionary<string, string[]> LoadReferencePatterns()
    {
        using var stream = typeof(AnalyticsDateText).Assembly.GetManifestResourceStream("CodeRim.Windows.Assets.Reference.AnalyticsDatePatterns.json")
            ?? throw new InvalidOperationException("Analytics date reference is missing.");
        using var document = System.Text.Json.JsonDocument.Parse(stream);
        return document.RootElement.GetProperty("patterns").EnumerateObject().ToDictionary(item => item.Name,
            item => item.Value.EnumerateArray().Select(value => value.GetString()!).ToArray(), StringComparer.OrdinalIgnoreCase);
    }

    internal static string? ReferencePattern(string locale, AnalyticsDateStyle style) =>
        ReferencePatterns.TryGetValue(locale, out var patterns) ? patterns[(int)style] : null;

    internal static string Format(DateTimeOffset date, AnalyticsDateStyle style, CultureInfo? culture = null, TimeZoneInfo? timeZone = null)
    {
        culture ??= CultureInfo.CurrentCulture; timeZone ??= TimeZoneInfo.Local;
        return TryFormat(date, style, culture, timeZone) ?? Fallback(date, style, culture, timeZone);
    }

    internal static string? TryFormat(DateTimeOffset date, AnalyticsDateStyle style, CultureInfo culture, TimeZoneInfo timeZone)
    {
        if (HasFormattingOverrides(culture, style)) return null;
        try
        {
            var formatter = new Formatter(style, culture, timeZone);
            try { return formatter.TryFormat(date); }
            finally { formatter.Dispose(); }
        }
        catch (DllNotFoundException) { return null; }
        catch (EntryPointNotFoundException) { return null; }
    }

    internal static string[] FormatDates<T>(IReadOnlyList<T> rows, AnalyticsDateStyle style, Func<T, DateTimeOffset> dateAt)
    {
        var culture = CultureInfo.CurrentCulture;
        var useIcu = !HasFormattingOverrides(culture, style);
        var zone = TimeZoneInfo.Local;
        var result = new string[rows.Count];
        try
        {
            var formatter = new Formatter(style, culture, zone);
            try
            {
                for (var i = 0; i < result.Length; i++)
                {
                    var date = dateAt(rows[i]);
                    var text = useIcu ? formatter.TryFormat(date) : null;
                    result[i] = text ?? Fallback(date, style, culture, zone);
                }
                return result;
            }
            finally { formatter.Dispose(); }
        }
        catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException)
        {
            // A missing ICU entry point affects the whole batch, including a failed close.
            // Discard partial output and avoid reopening the same library for every label.
            for (var i = 0; i < result.Length; i++)
                result[i] = Fallback(dateAt(rows[i]), style, culture, zone);
            return result;
        }
    }

    // One synchronous render owns the formatter. ICU receives a fixed GMT zone,
    // so dates across an offset transition need a new handle even in one list.
    private ref struct Formatter(AnalyticsDateStyle style, CultureInfo culture, TimeZoneInfo zone)
    {
        private IntPtr handle;
        private TimeSpan previousOffset;
        private char[]? buffer;

        internal string? TryFormat(DateTimeOffset date)
        {
            var offset = zone.GetUtcOffset(date);
            var status = 0;
            if (handle == IntPtr.Zero || offset != previousOffset)
            {
                Dispose();
                handle = Create(style, culture, offset, ref status);
                if (handle == IntPtr.Zero) return null;
                previousOffset = offset;
                if (status > 0) { Dispose(); return null; }
            }
            status = 0; // ICU warnings are negative.
            buffer ??= new char[256];
            var length = Render(handle, date.ToUnixTimeMilliseconds(), buffer, buffer.Length, IntPtr.Zero, ref status);
            if (status <= 0 && length > 0 && length < buffer.Length) return new string(buffer, 0, length);
            Dispose();
            return null;
        }

        public void Dispose()
        {
            var previous = handle;
            handle = IntPtr.Zero;
            if (previous != IntPtr.Zero) Close(previous);
        }
    }

    private static IntPtr Create(AnalyticsDateStyle style, CultureInfo culture, TimeSpan offset, ref int status)
    {
        var (timeStyle, dateStyle) = style switch
        {
            AnalyticsDateStyle.Day => (-1, 2),
            AnalyticsDateStyle.Time => (3, -1),
            AnalyticsDateStyle.DayAndTime => (3, 2),
            AnalyticsDateStyle.AxisSecond => (2, -1),
            AnalyticsDateStyle.AxisHour => (3, -1),
            AnalyticsDateStyle.AxisDay => (-1, 2),
            _ => throw new ArgumentOutOfRangeException(nameof(style))
        };
        // Supply the offset at this instant, rather than ICU's cached default
        // time zone. This also preserves the two sides of a daylight-saving fold.
        var zone = "GMT" + (offset < TimeSpan.Zero ? "-" : "+") + offset.Duration().ToString(@"hh\:mm", CultureInfo.InvariantCulture);
        var locale = culture.Name.Length == 0 ? "en-US-POSIX" : culture.Name;
        // OS ICU/CLDR releases differ in date/time joining words and whitespace.
        // Keep the read-only Mac reference patterns explicit, using ICU for fields,
        // calendar and localized symbols rather than assembling translated text.
        var pattern = ReferencePattern(locale, style);
        if (pattern is not null) (timeStyle, dateStyle) = (-2, -2); // UDAT_PATTERN
        return Open(timeStyle, dateStyle, System.Text.Encoding.UTF8.GetBytes(locale + "\0"), zone, zone.Length, pattern, pattern?.Length ?? 0, ref status);
    }

    private static bool HasFormattingOverrides(CultureInfo culture, AnalyticsDateStyle style)
    {
        DateTimeFormatInfo standard;
        try { standard = CultureInfo.GetCultureInfo(culture.Name).DateTimeFormat; }
        catch (CultureNotFoundException) { return true; }
        var current = culture.DateTimeFormat;
        var includesDate = style is AnalyticsDateStyle.Day or AnalyticsDateStyle.DayAndTime or AnalyticsDateStyle.AxisDay;
        var includesTime = style is not (AnalyticsDateStyle.Day or AnalyticsDateStyle.AxisDay);
        if (style == AnalyticsDateStyle.AxisSecond && current.LongTimePattern != standard.LongTimePattern
            || style == AnalyticsDateStyle.AxisDay && current.MonthDayPattern != standard.MonthDayPattern) return true;
        if (includesDate && (current.ShortDatePattern != standard.ShortDatePattern
            || current.DateSeparator != standard.DateSeparator || current.Calendar.GetType() != standard.Calendar.GetType()
            || current.Calendar is HijriCalendar hijri && standard.Calendar is HijriCalendar baseHijri && hijri.HijriAdjustment != baseHijri.HijriAdjustment)) return true;
        return includesTime && (current.ShortTimePattern != standard.ShortTimePattern
            || current.TimeSeparator != standard.TimeSeparator || current.AMDesignator != standard.AMDesignator || current.PMDesignator != standard.PMDesignator);
    }

    internal static string Fallback(DateTimeOffset date, AnalyticsDateStyle style, CultureInfo culture, TimeZoneInfo timeZone)
    {
        try
        {
            var local = TimeZoneInfo.ConvertTime(date, timeZone);
            if (style == AnalyticsDateStyle.AxisDay) return CodeRim.Core.Domain.CalendarDateText.MonthDay(local.DateTime, culture) ?? "Date unavailable";
            return local.ToString(style switch { AnalyticsDateStyle.Day => "d", AnalyticsDateStyle.Time or AnalyticsDateStyle.AxisHour => "t",
                AnalyticsDateStyle.AxisSecond => "T", _ => "g" }, culture);
        }
        catch (ArgumentOutOfRangeException) { return "Date unavailable"; }
        catch (FormatException) { return "Date unavailable"; }
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("icu.dll", EntryPoint = "udat_open", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl, CharSet = CharSet.Unicode)]
    private static extern IntPtr Open(int timeStyle, int dateStyle, [In] byte[] locale,
        string timeZone, int timeZoneLength, string? pattern, int patternLength, ref int status);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("icu.dll", EntryPoint = "udat_format", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern int Render(IntPtr formatter, double date,
        [Out, MarshalAs(UnmanagedType.LPArray, ArraySubType = UnmanagedType.U2, SizeParamIndex = 3)] char[] buffer,
        int capacity, IntPtr position, ref int status);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("icu.dll", EntryPoint = "udat_close", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern void Close(IntPtr formatter);
}
