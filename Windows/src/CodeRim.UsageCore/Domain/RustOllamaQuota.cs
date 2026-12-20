#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustOllamaQuota
{
    internal const int Capacity = 32;

    // The Windows ABI reserves -1 for a fraction. Model names borrow the HTTP body.
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Row(nuint Offset, nuint Length, long Requests, double Fraction, uint Period);

    private static volatile bool unavailable;
    static RustOllamaQuota() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern nint cr_windows_ollama_quotas_v1(byte* body, nuint size, Row* rows, nuint capacity);

    internal static unsafe int Read(ReadOnlySpan<byte> body, Span<Row> rows)
    {
        if (unavailable || body.IsEmpty) return -1;
        try
        {
            rows.Clear();
            fixed (byte* input = body)
            fixed (Row* output = rows)
            {
                var count = cr_windows_ollama_quotas_v1(input, (nuint)body.Length, output, (nuint)rows.Length);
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
