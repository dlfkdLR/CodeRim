#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text.Json;

namespace CodeRim.Core.Domain;

internal static class RustClawRouterLedger
{
    static RustClawRouterLedger() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern nuint cr_windows_clawrouter_ledger([In] byte[] body, nuint length, [Out] byte[] json, nuint capacity);

    internal static JsonDocument? Project(byte[] body)
    {
        var output = new byte[8192];
        var length = cr_windows_clawrouter_ledger(body, (nuint)body.Length, output, (nuint)output.Length);
        return length == 0 ? null : JsonDocument.Parse(output.AsMemory(0, checked((int)length)));
    }
}
#endif
