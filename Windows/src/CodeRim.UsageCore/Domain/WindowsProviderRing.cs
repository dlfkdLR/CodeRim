using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

public enum RingStrokeShape : uint { None, Arc, LargeArc, Ellipse }

[StructLayout(LayoutKind.Sequential)]
public readonly record struct RingStroke(double X1, double Y1, double X2, double Y2, RingStrokeShape Shape, uint Rgb);

[StructLayout(LayoutKind.Sequential)]
public readonly record struct RingFrame(RingStroke Progress, RingStroke Activity, double ActivityOpacity, uint GradientCount);

public static class WindowsProviderRing
{
    public const int GradientSteps = 120;

#if CODERIM_RUST_ACCOUNTING
    private static unsafe class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_provider_ring",
            CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        internal static extern byte Project(double radius, double activityRadius, double rotation, double fraction,
            double gradientPhase, double activityPhase, uint palette, uint activity, out RingFrame frame,
            RingStroke* segments, uint capacity);
    }
#endif

    public static bool TryProject(double radius, double activityRadius, double rotation, double fraction,
        double gradientPhase, double activityPhase, string? gradient, bool active, bool waiting, bool animates,
        Span<RingStroke> segments, out RingFrame frame)
    {
#if CODERIM_RUST_ACCOUNTING
        var palette = gradient switch { null => 0u, "Ocean" => 2u, "Sunset" => 3u, "Spectrum" => 4u, _ => 1u };
        var activity = waiting ? animates ? 3u : 2u : active ? 1u : 0u;
        unsafe
        {
            fixed (RingStroke* data = segments)
                return Native.Project(radius, activityRadius, rotation, fraction, gradientPhase, activityPhase,
                    palette, activity, out frame, data, (uint)segments.Length) != 0;
        }
#else
        frame = default;
        return false;
#endif
    }
}
