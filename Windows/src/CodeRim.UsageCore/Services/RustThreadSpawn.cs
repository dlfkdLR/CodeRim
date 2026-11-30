#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static class RustThreadSpawn
{
    static RustThreadSpawn() => RustAccountingLibrary.EnsureResolverInstalled();

    [StructLayout(LayoutKind.Sequential)]
    private readonly unsafe struct SpawnFields
    {
        internal readonly byte* Parent;
        internal readonly nuint ParentLength;
        internal readonly byte* Nickname;
        internal readonly nuint NicknameLength;
    }

    internal static unsafe bool TryRead(string source, out string? parent, out string? nickname)
    {
        parent = null;
        nickname = null;
        // The shared projection accepts flat JSON scalars. .NET requires an object
        // at each level, so positional arrays go through its existing typed parser.
        if (source.Length > 512 || source.AsSpan().IndexOfAny('[', '\\') >= 0) return false;
        Span<byte> bytes = stackalloc byte[Encoding.UTF8.GetMaxByteCount(source.Length)];
        int count = Encoding.UTF8.GetBytes(source, bytes);
        fixed (byte* data = bytes)
        {
            var fields = Read(data, (nuint)count);
            if (fields.Parent == null) return false;
            parent = Encoding.UTF8.GetString(fields.Parent, (int)fields.ParentLength);
            if (fields.Nickname != null)
                nickname = Encoding.UTF8.GetString(fields.Nickname, (int)fields.NicknameLength);
            return true;
        }
    }

    internal static unsafe int[]? RootEdges(int[] edges)
    {
        var roots = new int[edges.Length];
        fixed (int* input = edges)
        fixed (int* output = roots)
            return Resolve(input, (nuint)edges.Length, output) != 0 ? roots : null;
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_thread_root_edges",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe int Resolve(int* edges, nuint count, int* output);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_local_thread_spawn",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe SpawnFields Read(byte* data, nuint length);
}
#endif
