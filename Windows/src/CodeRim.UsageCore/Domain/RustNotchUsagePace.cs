#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustNotchUsagePace
{
    private static volatile bool unavailable;

    static RustNotchUsagePace() => RustAccountingLibrary.EnsureResolverInstalled();

    // The shared macOS/Windows calculation uses only scalar floating-point operations.
    [SuppressGCTransition]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_quota_notch_pace",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern double Calculate(double usedFraction, double durationSeconds, double remainingSeconds);

    internal static bool TryCalculate(double usedFraction, double durationSeconds, double remainingSeconds, out double points)
    {
        if (!unavailable)
        {
            try
            {
                points = Calculate(usedFraction, durationSeconds, remainingSeconds);
                return true;
            }
            catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
            {
                unavailable = true;
            }
        }
        points = default;
        return false;
    }
}
#endif
