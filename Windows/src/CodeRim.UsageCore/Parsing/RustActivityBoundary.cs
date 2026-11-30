#if CODERIM_RUST_ACCOUNTING
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Parsing;

internal static class RustActivityBoundary
{
    static RustActivityBoundary() => RustAccountingLibrary.EnsureResolverInstalled();

    [StructLayout(LayoutKind.Sequential)]
    private struct Boundary { public int Kind; public uint Start; public uint Length; }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_activity_boundary",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe Boundary Classify(byte* data, nuint size, byte claude);

    internal static unsafe bool? TryRead(ReadOnlySpan<byte> line, bool claude, out bool running, out DateTimeOffset time)
    {
        running = false;
        time = default;
        Boundary value;
        fixed (byte* data = line) value = Classify(data, (nuint)line.Length, claude ? (byte)1 : (byte)0);
        if (value.Kind < 0) return null;
        running = value.Kind == 2;
        if (value.Kind == 0 || value.Length == 0) return false;
        Span<char> timestamp = stackalloc char[512];
        var count = Encoding.UTF8.GetChars(line.Slice((int)value.Start, (int)value.Length), timestamp);
        return DateTimeOffset.TryParse(timestamp[..count], CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out time);
    }
}
#endif
