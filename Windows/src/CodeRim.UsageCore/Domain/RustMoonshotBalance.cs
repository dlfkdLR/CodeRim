#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustMoonshotBalance
{
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Balance(double Available, double Cash);

    private static volatile bool unavailable;

    static RustMoonshotBalance() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern byte cr_windows_moonshot_balance(byte* body, nuint length, out Balance balance);

    internal static unsafe bool TryRead(ReadOnlySpan<byte> body, out Balance balance)
    {
        if (!unavailable && body.Length is > 0 and <= 4096)
        {
            try
            {
                fixed (byte* input = body)
                    return cr_windows_moonshot_balance(input, (nuint)body.Length, out balance) == 1;
            }
            catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
            {
                unavailable = true;
            }
        }
        balance = default;
        return false;
    }
}
#endif
