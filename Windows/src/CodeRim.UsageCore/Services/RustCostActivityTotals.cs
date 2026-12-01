using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class RustCostActivityTotals
{
    internal const int BatchSize = 64;

    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Row(double Cost, double Estimated, long Input, long Output, long Reasoning, long Requests);

    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Money(double Total, long Known);

    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Count(long Total, long Known);

    [StructLayout(LayoutKind.Sequential)]
    internal struct Totals
    {
        internal Money Cost, Estimated;
        internal Count Input, Output, Reasoning, Requests;
        internal long HasEstimates;
    }

#if CODERIM_RUST_ACCOUNTING
    static RustCostActivityTotals() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_add_cost_activity",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe void AddRaw(ref Totals totals, Row* rows, nuint length);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_canonical_cost_dates",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe int CanonicalDatesRaw(char* dates, nuint count);

    internal static unsafe bool CanonicalDates(ReadOnlySpan<char> dates)
    {
        if (dates.Length > BatchSize * 10 || dates.Length % 10 != 0) throw new ArgumentOutOfRangeException(nameof(dates));
        fixed (char* batch = dates) return CanonicalDatesRaw(batch, (nuint)(dates.Length / 10)) != 0;
    }

    internal static unsafe void Add(ref Totals totals, ReadOnlySpan<Row> rows)
    {
        if (rows.Length > BatchSize) throw new ArgumentOutOfRangeException(nameof(rows));
        fixed (Row* batch = rows) AddRaw(ref totals, batch, (nuint)rows.Length);
    }
#endif
}
