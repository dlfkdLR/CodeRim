#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;

namespace CodeRim.Core.Domain;

internal static class RustOpenRouterActivity
{
    private const int MaxBytes = 384 * 1024;

    private const int MaxRows = 1280;

    static RustOpenRouterActivity() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern nuint cr_windows_openrouter_activity(
        [In] byte[] history, nuint historySize, [In] byte[] latest, nuint latestSize,
        [In] byte[] endDay, [Out] byte[] output, nuint capacity);

    internal static string? Project(string history, string latest, string endDay)
    {
        long chars = (long)history.Length + latest.Length;
        if (chars is < 2048 or > MaxBytes || endDay.Length != 10 ||
            !Ascii.IsValid(history) || !Ascii.IsValid(latest) || !Ascii.IsValid(endDay))
            return null;
        // A regular row contains one literal date key. Escaped and unusual
        // inputs can always use the bundled calculation on the original body.
        if (chars >= 32 * 1024 &&
            history.AsSpan().Count("\"date\"".AsSpan()) + latest.AsSpan().Count("\"date\"".AsSpan()) > MaxRows)
            return null;
        byte[] result = new byte[checked((int)chars * 2 + 1024)];
        nuint written = cr_windows_openrouter_activity(
            Encoding.ASCII.GetBytes(history), (nuint)history.Length, Encoding.ASCII.GetBytes(latest), (nuint)latest.Length,
            Encoding.ASCII.GetBytes(endDay), result, (nuint)result.Length);
        return written == 0 ? null : Encoding.UTF8.GetString(result, 0, checked((int)written));
    }
}
#endif
