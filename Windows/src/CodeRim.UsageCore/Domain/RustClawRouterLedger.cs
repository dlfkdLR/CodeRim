#if CODERIM_RUST_ACCOUNTING
using System.Buffers;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace CodeRim.Core.Domain;

internal static class RustClawRouterLedger
{
    private const int ProjectionLimit = 64 * 1024;
    private static volatile bool projectionUnavailable;

    static RustClawRouterLedger() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static unsafe extern nuint cr_windows_clawrouter_ledger(byte* body, nuint length, [Out] byte[] json, nuint capacity);

    internal static ReadOnlySpan<byte> JsonBody(byte[] body) =>
        body.Length > ProjectionLimit ? body.AsSpan().Trim(" \t\r\n"u8) : body;

    internal static unsafe JsonDocument? Project(byte[] body)
    {
        // ReadScriptBody enforces the 2 MiB wire limit first. For a small
        // ledger padded for transport, lend only the JSON to the native reader.
        if (projectionUnavailable || body.Length > 2 * 1024 * 1024) return null;
        var input = JsonBody(body);
        if (input.IsEmpty || input.Length > ProjectionLimit) return null;
        const int capacity = 8192;
        var output = ArrayPool<byte>.Shared.Rent(capacity);
        try
        {
            nuint length;
            fixed (byte* bytes = input)
                length = cr_windows_clawrouter_ledger(bytes, (nuint)input.Length, output, capacity);
            if (length == 0) return null;
            // The document owns only the bytes returned. Validate the entire
            // JSON value before the transfer buffer is cleared for reuse.
            var writableRange = output.AsSpan(0, capacity);
            return JsonDocument.Parse(writableRange[..checked((int)length)].ToArray());
        }
        catch (EntryPointNotFoundException)
        {
            // Keep the pinned transport in mixed installations. Only the
            // optional projection is unavailable in the previous library.
            projectionUnavailable = true;
            return null;
        }
        finally { ArrayPool<byte>.Shared.Return(output, clearArray: true); }
    }
}
#endif
