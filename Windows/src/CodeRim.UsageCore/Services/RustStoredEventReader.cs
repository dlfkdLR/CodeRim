#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using System.Text;
using CodeRim.Core.Domain;
using Microsoft.Win32.SafeHandles;

namespace CodeRim.Core.Services;

internal sealed unsafe class RustStoredEventReader : SafeHandleZeroOrMinusOneIsInvalid
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Text(nint Address, int Length, int CacheSlot)
    {
        internal string Decode() => Encoding.UTF8.GetString(new ReadOnlySpan<byte>((void*)Address, Length));
        internal string Decode(string?[] labels)
        {
            if (CacheSlot < 0) return Decode();
            return Length < 0 ? labels[CacheSlot]! : labels[CacheSlot] = Decode();
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Row(Text Key, Text Model, Text Project, Text Session, Text ProjectId,
        long Ticks, long Input, long Cached, long Output, long Written, int Context, int HasWritten, int Repaired);

    private readonly string?[] labels = new string?[32];
    private RustStoredEventReader(nint address) : base(true) => SetHandle(address);

    internal static RustStoredEventReader? Open(in byte version, in byte source)
    {
        RustAccountingLibrary.EnsureResolverInstalled();
        fixed (byte* v = &version, s = &source)
        {
            var address = OpenNative(v, s);
            return address == 0 ? null : new(address);
        }
    }

    internal UsageEvent? Read(SafeHandle statement, string provider)
    {
        if (!ReadNative(this, statement, out var row)) return null;
        // Copy the borrowed columns while the provider is on the same row. A
        // negative length reuses the identical UTF-8 field held in its label slot.
        return new UsageEvent(row.Key.Decode(), new DateTimeOffset(row.Ticks, TimeSpan.Zero),
            new(row.Input, row.Cached, row.Output, row.HasWritten == 0 ? null : row.Written),
            row.Model.Decode(labels), row.Project.Decode(labels), row.Session.Decode(labels),
            provider, row.ProjectId.Decode(labels))
        {
            PricingContext = row.Context switch { 0 => PricingContext.Standard, 1 => PricingContext.HighContext, _ => null },
            Repaired = row.Repaired != 0
        };
    }

    protected override bool ReleaseHandle()
    {
        CloseNative(handle);
        return true;
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_event_reader_open", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern nint OpenNative(byte* version, byte* source);
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_event_reader_close", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern void CloseNative(nint reader);
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_event_reader_row", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.I1)]
    private static extern bool ReadNative(RustStoredEventReader reader, SafeHandle statement, out Row row);
}
#endif
