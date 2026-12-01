#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text.Json;

namespace CodeRim.Core.Domain;

internal static class RustCrofQuota
{
    static RustCrofQuota() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern nuint cr_windows_crof_quota([In] byte[] body, nuint length, [Out] byte[] json, nuint capacity);

    internal static JsonDocument? Project(byte[] body)
    {
        var output = new byte[512];
        var length = cr_windows_crof_quota(body, (nuint)body.Length, output, (nuint)output.Length);
        return length == 0 ? null : JsonDocument.Parse(output.AsMemory(0, checked((int)length)));
    }
}
#endif
