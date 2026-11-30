#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;

namespace CodeRim.Core.Domain;

internal static class RustVeniceBalance
{
    static RustVeniceBalance() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern nuint cr_windows_venice_balance([In] byte[] data, nuint count,
        out double percent, [Out] byte[] description, nuint capacity);

    internal static string? Project(byte[] body, out double percent)
    {
        var text = new byte[128];
        var length = cr_windows_venice_balance(body, (nuint)body.Length, out percent, text, (nuint)text.Length);
        return length == 0 ? null : Encoding.UTF8.GetString(text, 0, checked((int)length));
    }
}
#endif
