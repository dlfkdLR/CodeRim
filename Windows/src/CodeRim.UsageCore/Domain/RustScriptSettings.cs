#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustScriptSettings
{
    static RustScriptSettings() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern IntPtr cr_windows_owned_script_fields(
        [In] byte[] digest, nuint count, out nuint length);

    internal static string? ForSource(byte[] digest)
    {
        var bytes = cr_windows_owned_script_fields(digest, (nuint)digest.Length, out var length);
        return bytes == IntPtr.Zero ? null : Marshal.PtrToStringUTF8(bytes, checked((int)length));
    }
}
#endif
