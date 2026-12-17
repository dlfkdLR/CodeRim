#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class RustThreshold
{
    static RustThreshold() => RustAccountingLibrary.EnsureResolverInstalled();

    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Crossings(byte Level, byte Alerts);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_threshold_windows",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    internal static extern Crossings Observe(byte previous, double percent, long resetShiftTicks);
}
#endif
