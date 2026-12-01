#if CODERIM_RUST_ACCOUNTING
using System.Buffers;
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
        if (body.Length is 0 or > 64 * 1024) return null;
        const int capacity = 8192;
        var output = ArrayPool<byte>.Shared.Rent(capacity);
        try
        {
            var length = cr_windows_clawrouter_ledger(body, (nuint)body.Length, output, capacity);
            if (length == 0) return null;
            // ParseValue owns its copy. The document remains valid when a
            // simultaneous provider read rents this buffer after our return.
            var reader = new Utf8JsonReader(output.AsSpan(0, checked((int)length)));
            return JsonDocument.ParseValue(ref reader);
        }
        finally { ArrayPool<byte>.Shared.Return(output, clearArray: true); }
    }
}
#endif
