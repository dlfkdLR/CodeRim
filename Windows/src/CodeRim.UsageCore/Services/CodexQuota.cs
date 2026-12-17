using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class CodexQuota
{
    // A missing number uses NaN. No group names, dates or JSON cross the ABI.
    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Slot(long Duration, double Used, double Remaining, double Reset);

    [StructLayout(LayoutKind.Sequential)]
    internal readonly record struct Pair(Slot Primary, Slot Secondary);

#if CODERIM_RUST_ACCOUNTING
    static CodexQuota() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_codex_quota_windows_v1",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe byte Project(Pair* groups, nuint count);

    internal static unsafe void Normalize(Span<Pair> groups)
    {
        // The bridge mutates only this pinned span during the synchronous call.
        fixed (Pair* data = groups)
            if (Project(data, (nuint)groups.Length) != 1)
                throw new InvalidDataException("Invalid Codex limit buffer.");
    }
#else
    // Managed comparison builds keep the Windows v2.1.41 numeric rules.
    internal static void Normalize(Span<Pair> groups)
    {
        static Slot Select(Slot slot)
        {
            var used = double.IsFinite(slot.Used) ? slot.Used : 100 - slot.Remaining;
            return slot.Duration is > 0 and <= int.MaxValue && double.IsFinite(used)
                ? slot with { Used = Math.Clamp(used, 0, 100) } : default;
        }

        for (var i = 0; i < groups.Length; i++)
        {
            var first = Select(groups[i].Primary);
            var second = Select(groups[i].Secondary);
            if (first.Duration == second.Duration && first.Reset.Equals(second.Reset)) second = default;
            groups[i] = new(first, second);
        }
    }
#endif
}
