#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Parsing;

internal static class RustEventKey
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Usage(long Input, long Cached, long Output)
    {
        internal static Usage From(TokenUsage? value) => value is { } u
            ? new Usage(u.InputTokens, u.CachedInputTokens, u.OutputTokens)
            : default;
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Event(ulong UtcTicks, long Ordinal, Usage Last, Usage Cumulative,
        byte HasOrdinal, byte HasLast, byte HasCumulative);

    static RustEventKey() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_codex_event_key",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.I1)]
    private static extern unsafe bool Hash(char* id, nuint count, Event row, byte* digest);

    internal static unsafe string? TryHash(string id, TokenObservation observation)
    {
        if (id.Length != 64) return null;
        var row = new Event((ulong)observation.OccurredAt.UtcTicks, observation.Ordinal.GetValueOrDefault(),
            Usage.From(observation.LastUsage), Usage.From(observation.CumulativeUsage),
            (byte)(observation.Ordinal.HasValue ? 1 : 0), (byte)(observation.LastUsage is null ? 0 : 1),
            (byte)(observation.CumulativeUsage is null ? 0 : 1));
        Span<byte> digest = stackalloc byte[32];
        fixed (char* text = id)
        fixed (byte* destination = digest)
            return Hash(text, (nuint)id.Length, row, destination) ? Convert.ToHexString(digest) : null;
    }
}
#endif
