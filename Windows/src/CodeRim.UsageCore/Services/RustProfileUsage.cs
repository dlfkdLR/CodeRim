#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class RustProfileUsage
{
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Bucket(long Day, long Tokens);
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Bounds(long AsOf, long WeekStart, long WeekEnd, long MonthStart, long MonthEnd);
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Totals(long Today, long Week, long Month);

    static RustProfileUsage() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_profile_usage_v1", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe Totals Aggregate(Bucket* rows, nuint count, Bounds bounds);

    internal static unsafe Totals Sum(Span<Bucket> rows, Bounds bounds)
    {
        // The caller lends private scratch space. Rust may reorder these days.
        fixed (Bucket* start = rows)
            return Aggregate(start, (nuint)rows.Length, bounds);
    }
}
#endif
