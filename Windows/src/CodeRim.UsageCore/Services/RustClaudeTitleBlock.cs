#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

internal static unsafe class RustClaudeTitleBlock
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Block(uint Consumed, uint CustomStart, uint CustomLength, uint GeneratedStart, uint GeneratedLength);

    static RustClaudeTitleBlock() => RustAccountingLibrary.EnsureResolverInstalled();

    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_claude_title_block", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern Block Scan(byte* data, nuint length);

    internal static int Consume(ReadOnlySpan<byte> data, ref string? custom, ref string? generated)
    {
        Block block;
        fixed (byte* input = data) block = Scan(input, (nuint)data.Length);
        if (block.CustomLength != 0)
            custom = Encoding.UTF8.GetString(data.Slice((int)block.CustomStart, (int)block.CustomLength));
        if (block.GeneratedLength != 0)
            generated = Encoding.UTF8.GetString(data.Slice((int)block.GeneratedStart, (int)block.GeneratedLength));
        return (int)block.Consumed;
    }
}
#endif
