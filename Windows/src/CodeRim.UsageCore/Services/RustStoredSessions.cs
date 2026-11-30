#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class RustStoredSessions
{
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Key(ulong A, ulong B, ulong C, ulong D)
    {
        // Include all 32 bytes in the process-seeded hash when reading a restored database.
        public override int GetHashCode() => HashCode.Combine(
            (uint)A, (uint)(A >> 32), (uint)B, (uint)(B >> 32),
            (uint)C, (uint)(C >> 32), (uint)D, (uint)(D >> 32));
    }

    static RustStoredSessions() => RustAccountingLibrary.EnsureResolverInstalled();

    internal static unsafe bool TryKey(ReadOnlySpan<byte> text, out Key key)
    {
        key = default;
        if (text.Length != 64) return false;
        fixed (byte* p = text) return ReadKey(p, 64, out key) != 0;
    }

    internal static unsafe bool TryKey(string text, out Key key)
    {
        key = default;
        if (text.Length != 64) return false;
        fixed (char* p = text) return ReadKey(p, 128, out key) != 0;
    }

    // Bounded leaf call. Rust copies the exact 256 bits and retains neither pointer.
    [SuppressGCTransition]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_stored_session_key",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe int ReadKey(void* text, nuint length, out Key key);
}
#endif
