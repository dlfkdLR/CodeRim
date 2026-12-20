#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustCopilotQuota
{
    internal const int Capacity = 32;

    // Offsets borrow the original HTTP body. No native string ownership crosses the boundary.
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Stamp(double Number, nuint Offset, nuint Length, uint Kind);
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct RootDates(Stamp Utc, Stamp Day);
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Row(nuint IdOffset, nuint IdLength, long Used, long Remaining, double Percent, Stamp Reset);

    private static volatile bool unavailable;
    static RustCopilotQuota() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern nint cr_windows_copilot_quotas_v1(
        byte* body, nuint size, Row* rows, nuint capacity, ref RootDates dates);

    internal static unsafe int Read(ReadOnlySpan<byte> body, Span<Row> rows, out RootDates dates)
    {
        dates = default;
        if (unavailable || body.IsEmpty) return -1;
        try
        {
            rows.Clear();
            fixed (byte* input = body)
            fixed (Row* output = rows)
            {
                var count = cr_windows_copilot_quotas_v1(input, (nuint)body.Length, output, (nuint)rows.Length, ref dates);
                return count >= 0 && count <= rows.Length ? (int)count : -1;
            }
        }
        catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
        {
            unavailable = true;
            return -1;
        }
    }
}
#endif
