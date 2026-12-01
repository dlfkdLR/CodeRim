#if CODERIM_RUST_ACCOUNTING
using System.Globalization;
using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

internal static class RustNotchUsagePace
{
    private static volatile bool unavailable;

    private static bool IsUnavailable(Exception error) =>
        error is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException;

    static RustNotchUsagePace() => RustAccountingLibrary.EnsureResolverInstalled();

    // The shared macOS/Windows calculation uses only scalar floating-point operations.
    [SuppressGCTransition]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_quota_notch_pace",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern double Calculate(double usedFraction, double durationSeconds, double remainingSeconds);

    // Values and layout of cr_quota_number in coderim_quota_window.h.
    private enum NumberStyle : uint { Whole, Tenths, BelowTenth }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Number(long Value, NumberStyle Style);

    [SuppressGCTransition]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_quota_pace_magnitude",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern Number Magnitude(double points);

    internal static string? Summary(double points)
    {
        if (unavailable) return null;
        Number number;
        try { number = Magnitude(points); }
        catch (Exception error) when (IsUnavailable(error))
        {
            unavailable = true;
            return null;
        }
        if (number.Style == NumberStyle.BelowTenth) return points > 0 ? "<0.1% deficit" : "<0.1% reserved";
        if (number.Style is not (NumberStyle.Whole or NumberStyle.Tenths) || number.Value is < 0 or > 1000) return null;
        var whole = number.Style == NumberStyle.Whole ? number.Value : number.Value / 10;
        Span<char> digits = stackalloc char[5];
        if (!whole.TryFormat(digits, out var length, provider: CultureInfo.InvariantCulture)) return null;
        if (number.Style == NumberStyle.Tenths)
        {
            digits[length++] = '.';
            digits[length++] = (char)('0' + number.Value % 10);
        }
        return string.Concat(digits[..length], points > 0 ? "% deficit" : "% reserved");
    }

    internal static bool TryCalculate(double usedFraction, double durationSeconds, double remainingSeconds, out double points)
    {
        if (!unavailable)
        {
            try
            {
                points = Calculate(usedFraction, durationSeconds, remainingSeconds);
                return true;
            }
            catch (Exception error) when (IsUnavailable(error))
            {
                unavailable = true;
            }
        }
        points = default;
        return false;
    }
}
#endif
