#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal sealed class RustAnalyticsLabelLookup
{
    static RustAnalyticsLabelLookup() => RustAccountingLibrary.EnsureResolverInstalled();

    private readonly HashSet<string> requested;
    private readonly ulong[] prefixes = new ulong[64];

    internal RustAnalyticsLabelLookup(HashSet<string> requested)
    {
        this.requested = requested;
        // Every request is already validated as a 64-character ASCII hex digest.
        // A fixed-size prefix set lets nonmatching rows avoid allocating hex strings.
        foreach (var key in requested)
        {
            int prefix = (Nibble(key[0]) << 8) | (Nibble(key[1]) << 4) | Nibble(key[2]);
            prefixes[prefix >> 6] |= 1UL << (prefix & 63);
        }
    }

    private static int Nibble(char value) => value <= '9' ? value - '0' : (value | 32) - 'a' + 10;

    internal unsafe IReadOnlyList<string>? Match(string id)
    {
        Span<byte> digests = stackalloc byte[3 * 32];
        int count;
        fixed (char* text = id)
        fixed (ulong* filter = prefixes)
        fixed (byte* output = digests)
            count = KeyDigests(text, (nuint)id.Length, filter, output);
        if (count < 0) return null;
        if (count == 0) return [];

        // Persisted digest keys use uppercase hexadecimal. Request lookup preserves
        // its original ordinal-ignore-case comparer, including lowercase requests.
        List<string>? found = null;
        for (int i = 0; i < count; i++)
        {
            var key = Convert.ToHexString(digests.Slice(i * 32, 32));
            if (requested.Contains(key)) (found ??= new List<string>(count)).Add(key);
        }
        return found is null ? [] : found;
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_analytics_label_keys",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe int KeyDigests(char* text, nuint length, ulong* filter, byte* output);
}
#endif
