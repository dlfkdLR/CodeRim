#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;
#endif

namespace CodeRim.Core.Services;

internal readonly record struct UsageScanBudget(long SourceBytes, long ScanBytes, int TotalEvents, int SourceEvents)
{
    internal const int Oversized = -1;
    internal const int Deferred = -2;

    // A positive value is the parser's capacity. Zero exhausts the total event budget.
    internal int Capacity(long length, long bytesRead, int retainedEvents, bool deadlineReached)
    {
        int remaining = TotalEvents - retainedEvents;
#if CODERIM_RUST_ACCOUNTING
        if (RustAccountingLoadState.IsLoaded)
            return Native.Capacity(length, SourceBytes, bytesRead, ScanBytes, remaining, SourceEvents, deadlineReached ? 1 : 0);
#endif
        if (length > SourceBytes) return Oversized;
        if (bytesRead > 0 && (bytesRead + length > ScanBytes || deadlineReached)) return Deferred;
        return Math.Clamp(remaining, 0, SourceEvents);
    }

    internal bool CanVerify(long prefix, long after, long bytesRead, bool sameCreation)
    {
#if CODERIM_RUST_ACCOUNTING
        if (RustAccountingLoadState.IsLoaded)
            return Native.CanVerify(prefix, after, bytesRead, ScanBytes, sameCreation ? 1 : 0) != 0;
#endif
        return after >= prefix && sameCreation && bytesRead + prefix <= ScanBytes;
    }

#if CODERIM_RUST_ACCOUNTING
    private static class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();

        [SuppressGCTransition]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_scan_capacity",
            CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        internal static extern int Capacity(long length, long fileLimit, long bytesRead, long scanLimit,
            int remaining, int fileEvents, int deadlineReached);

        [SuppressGCTransition]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_scan_can_verify",
            CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        internal static extern int CanVerify(long prefix, long after, long bytesRead, long scanLimit, int sameCreation);
    }
#endif
}
