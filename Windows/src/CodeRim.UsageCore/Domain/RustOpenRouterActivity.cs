#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;

namespace CodeRim.Core.Domain;

internal static class RustOpenRouterActivity
{
    private const int MaxBytes = 384 * 1024;

    private const int MaxRows = 1280;
    private static readonly Lazy<bool> SupportsOwnedResult = new(CheckExports);

    static RustOpenRouterActivity() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern nuint cr_windows_openrouter_activity_utf16(
        char* history, nuint historyLength, char* latest, nuint latestLength, char* endDay, out nint result);

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern void cr_windows_free_openrouter_activity(nint result, nuint length);

    private static unsafe bool CheckExports()
    {
        try
        {
            // Probe both halves before taking ownership. A preceding bridge
            // can still serve the original client during an in-place update.
            cr_windows_free_openrouter_activity(0, 0);
            cr_windows_openrouter_activity_utf16(null, 0, null, 0, null, out _);
            return true;
        }
        catch (EntryPointNotFoundException) { return false; }
    }

    internal static unsafe string? Project(string history, string latest, string endDay)
    {
        long chars = (long)history.Length + latest.Length;
        if (chars is < 2048 or > MaxBytes || endDay.Length != 10 ||
            !Ascii.IsValid(history) || !Ascii.IsValid(latest) || !Ascii.IsValid(endDay))
            return null;
        // A regular row contains one literal date key. Escaped and unusual
        // inputs can always use the bundled calculation on the original body.
        if (chars >= 32 * 1024 &&
            history.AsSpan().Count("\"date\":".AsSpan()) + latest.AsSpan().Count("\"date\":".AsSpan()) > MaxRows)
            return null;
        if (!SupportsOwnedResult.Value) return null;
        nuint length;
        nint result;
        fixed (char* first = history, second = latest, end = endDay)
            length = cr_windows_openrouter_activity_utf16(first, (nuint)history.Length,
                second, (nuint)latest.Length, end, out result);
        if (length == 0) return null;
        try { return Marshal.PtrToStringUTF8(result, checked((int)length)); }
        finally { cr_windows_free_openrouter_activity(result, length); }
    }
}
#endif
