#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustElevenLabsSubscription
{
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Subscription(long Used, long Remaining, double Percent, long ResetSeconds);

    private static volatile bool unavailable;

    static RustElevenLabsSubscription() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern byte cr_windows_elevenlabs_subscription(byte* body, nuint length, out Subscription result);

    internal static unsafe bool TryRead(ReadOnlySpan<byte> body, out Subscription result)
    {
        if (!unavailable && body.Length is > 0 and <= 32 * 1024)
        {
            try
            {
                fixed (byte* input = body)
                    return cr_windows_elevenlabs_subscription(input, (nuint)body.Length, out result) == 1;
            }
            catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
            {
                unavailable = true;
            }
        }
        result = default;
        return false;
    }
}
#endif
