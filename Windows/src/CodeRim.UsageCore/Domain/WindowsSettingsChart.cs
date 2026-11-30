using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

[StructLayout(LayoutKind.Sequential)]
public readonly record struct ChartDayPosition(double Left, double Center);
[StructLayout(LayoutKind.Sequential)]
public readonly record struct ChartTickPosition(double Value, double Y, double LabelTop);
[StructLayout(LayoutKind.Sequential)]
public readonly record struct ChartMeasurement(double Slot, double BarWidth, uint TickCount);

public sealed class WindowsSettingsChart
{
    private readonly long[] values;
    private readonly int series;
    private readonly bool line;
    private readonly ChartDayPosition[] days;
    private readonly ChartTickPosition[] ticks = new ChartTickPosition[5];
    private readonly double[] cells;

    public WindowsSettingsChart(ReadOnlySpan<long> tokens, int dayCount, int seriesCount, bool line)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(dayCount);
        ArgumentOutOfRangeException.ThrowIfNegative(seriesCount);
        if ((long)dayCount * seriesCount != tokens.Length) throw new ArgumentException("Expected one cell per day and series.", nameof(tokens));
        this.line = line;
        series = seriesCount;
        values = tokens.ToArray();
        days = new ChartDayPosition[dayCount];
        cells = new double[tokens.Length];
    }

    public ReadOnlySpan<ChartDayPosition> Days => days;
    public ReadOnlySpan<ChartTickPosition> Ticks => ticks.AsSpan(0, (int)Measurement.TickCount);
    public double Cell(int day, int column)
    {
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual((uint)day, (uint)days.Length);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual((uint)column, (uint)series);
        return cells[day * series + column];
    }
    public ChartMeasurement Measurement { get; private set; }

    public void Resize(double width, double height)
    {
#if CODERIM_RUST_ACCOUNTING
        unsafe
        {
            fixed (long* input = values)
            fixed (ChartDayPosition* day = days)
            fixed (ChartTickPosition* tick = ticks)
            fixed (double* cell = cells)
            {
                if (Native.Calculate(input, (uint)values.Length, (uint)days.Length, (uint)series, line ? (byte)1 : (byte)0,
                    width, height, day, cell, tick, (uint)ticks.Length, out var result) == 0)
                    throw new InvalidOperationException("Invalid Settings chart dimensions.");
                Measurement = result;
            }
        }
#else
        var maximum = 0d;
        for (var i = 0; i < days.Length; i++)
        {
            var sum = 0d;
            for (var j = 0; j < series; j++)
            {
                var value = (double)values[i * series + j];
                if (line) maximum = Math.Max(maximum, value);
                else sum += value;
            }
            if (!line) maximum = Math.Max(maximum, sum);
        }
        var rough = Math.Max(1, maximum) / 3;
        var power = Math.Pow(10, Math.Floor(Math.Log10(rough)));
        var factor = rough / power;
        var step = (factor <= 1 ? 1 : factor <= 2 ? 2 : factor <= 5 ? 5 : 10) * power;
        var top = Math.Max(step, Math.Ceiling(maximum / step) * step);
        var slot = width / Math.Max(1, days.Length);
        var n = 0;
        for (var tick = 0d; tick <= top + step * .001; tick += step)
        {
            var y = height * (1 - tick / top);
            ticks[n++] = new(tick, y, Math.Clamp(y - 7, 0, Math.Max(0, height - 14)));
        }
        for (var i = 0; i < days.Length; i++) days[i] = new(i * slot, (i + .5) * slot);
        for (var i = 0; i < cells.Length; i++)
            cells[i] = line ? height * (1 - values[i] / top) : height * (double)values[i] / top;
        Measurement = new(slot, Math.Max(0, slot * .55), (uint)n);
#endif
    }

#if CODERIM_RUST_ACCOUNTING
    private static unsafe class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_settings_chart",
            CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        internal static extern byte Calculate(long* tokens, uint count, uint days, uint series, byte line,
            double width, double height, ChartDayPosition* day, double* cells, ChartTickPosition* ticks, uint capacity,
            out ChartMeasurement measurement);
    }
#endif
}
