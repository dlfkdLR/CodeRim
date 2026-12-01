#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustDeepgramUsage
{
    private static volatile bool unavailable;

    static RustDeepgramUsage() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern nuint cr_windows_deepgram_usage(byte* body, nuint length, byte* output, nuint capacity);

    internal static unsafe int Project(ReadOnlySpan<byte> body, Span<byte> output)
    {
        if (unavailable) return 0;
        try
        {
            fixed (byte* input = body, result = output)
                return checked((int)cr_windows_deepgram_usage(input, (nuint)body.Length, result, (nuint)output.Length));
        }
        catch (EntryPointNotFoundException)
        {
            // During an in-place upgrade the preceding bridge can serve the original response.
            unavailable = true;
            return 0;
        }
    }
}
#endif
