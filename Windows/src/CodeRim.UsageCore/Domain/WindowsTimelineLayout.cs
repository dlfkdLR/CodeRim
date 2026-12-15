using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

[StructLayout(LayoutKind.Sequential)]
public readonly record struct TimelinePosition(double X, double Left, double Width);

public sealed class WindowsTimelineLayout
{
    private readonly long[] dates;
    private readonly TimelinePosition[] positions;
    private readonly long start;
    private readonly long through;
    private readonly bool axis;
    private double lastWidth = double.NaN;

    // Snapshot ticks once. Resize callbacks keep only numeric buffers and their own WPF controls.
    public static WindowsTimelineLayout FromDates<T>(IReadOnlyList<T> rows, Func<T, DateTimeOffset> date,
        DateTimeOffset start, DateTimeOffset through, bool axis)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(date);
        var ticks = new long[rows.Count];
        for (var i = 0; i < ticks.Length; i++) ticks[i] = date(rows[i]).UtcTicks;
        return new WindowsTimelineLayout(ticks, start, through, axis);
    }

    private WindowsTimelineLayout(long[] dates, DateTimeOffset start, DateTimeOffset through, bool axis)
    {
        this.dates = dates;
        positions = new TimelinePosition[dates.Length];
        this.start = start.UtcTicks;
        this.through = through.UtcTicks;
        this.axis = axis;
    }

    public ReadOnlySpan<TimelinePosition> Resize(double width)
    {
        if (width == lastWidth) return positions;
        if (!double.IsFinite(width) || width < 0) throw new ArgumentOutOfRangeException(nameof(width));
#if CODERIM_RUST_ACCOUNTING
        unsafe
        {
            fixed (long* input = dates)
            fixed (TimelinePosition* output = positions)
            {
                if (Native.Project(input, (nuint)dates.Length, start, through, width, axis ? (byte)1 : (byte)0, output, (nuint)positions.Length) == 0)
                    throw new InvalidOperationException("Invalid timeline geometry buffers.");
            }
        }
#else
        double X(long date) => through <= start ? width / 2 : width * Math.Clamp((double)(date - start) / (through - start), 0, 1);
        for (var i = 0; i < dates.Length; i++)
        {
            var x = X(dates[i]);
            var last = i == dates.Length - 1;
            var next = last ? width : X(dates[i + 1]);
            var left = axis ? x + 4 : i == 0 ? 0 : (X(dates[i - 1]) + x) / 2;
            var span = (last ? width : (x + next) / 2) - left;
            if (axis) span = last ? width - x - 4 : next - x - 8;
            positions[i] = new(x, left, Math.Max(0, span));
        }
#endif
        lastWidth = width;
        return positions;
    }

#if CODERIM_RUST_ACCOUNTING
    private static unsafe class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_timeline_positions", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        internal static extern byte Project(long* dates, nuint count, long start, long through, double width, byte axis, TimelinePosition* positions, nuint capacity);
    }
#endif
}
