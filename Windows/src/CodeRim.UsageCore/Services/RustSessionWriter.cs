#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;
using Microsoft.Win32.SafeHandles;

namespace CodeRim.Core.Services;

internal enum SessionWriteKind { Link, Metadata, Attachment, Repair }

internal sealed unsafe class RustSessionWriter : SafeHandleZeroOrMinusOneIsInvalid
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Text(nint Units, nuint Length);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Row(SessionWriteKind Kind, Text Id, Text Value, long TimeTicks, long ProjectTicksOrCount);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct EventRow(Text Id, Text Model, Text Project, Text Session, Text ProjectId, Text Parent,
        long Milliseconds, long Exclusive, long Cached, long Output, long Written, int Context);

    private RustSessionWriter(nint address) : base(true) => SetHandle(address);

    internal static RustSessionWriter? Open(in byte version, in byte source, string provider)
    {
        RustAccountingLibrary.EnsureResolverInstalled();
        fixed (byte* v = &version, s = &source)
        fixed (char* p = provider)
        {
            nint address = OpenNative(v, s, new((nint)p, (nuint)provider.Length));
            return address == 0 ? null : new(address);
        }
    }

    internal int Execute(nint statement, SessionWriteKind kind, string id, string? value, long timeTicks, long projectTicksOrCount, long timeoutMs)
    {
        fixed (char* i = id, v = value)
        {
            var row = new Row(kind, new((nint)i, (nuint)id.Length),
                new((nint)v, (nuint)(value?.Length ?? 0)), timeTicks, projectTicksOrCount);
            return ExecuteNative(this, statement, in row, timeoutMs);
        }
    }

    protected override bool ReleaseHandle() { CloseNative(handle); return true; }

    internal int Upsert(nint statement, UsageEvent item, RustStoredUsage.Prepared usage, int context, long timeoutMs, out int status)
    {
        fixed (char* id = item.EventKey, model = item.Model, project = item.Project, session = item.SessionId,
            projectId = item.ProjectId, parent = item.ImportParentSessionId)
        {
            var row = new EventRow(new((nint)id, (nuint)item.EventKey.Length), new((nint)model, (nuint)item.Model.Length),
                new((nint)project, (nuint)item.Project.Length), new((nint)session, (nuint)item.SessionId.Length),
                new((nint)projectId, (nuint)item.ProjectId.Length), new((nint)parent, (nuint)(item.ImportParentSessionId?.Length ?? 0)),
                item.OccurredAt.ToUnixTimeMilliseconds(), usage.Exclusive, usage.Cached, usage.Output,
                usage.HasWritten == 0 ? -1 : usage.Written, context);
            return UpsertNative(this, statement, in row, timeoutMs, out status);
        }
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_write_windows_event_row", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern int UpsertNative(RustSessionWriter writer, nint statement, in EventRow row, long timeoutMs, out int status);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_open_windows_session_writer", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern nint OpenNative(byte* version, byte* source, Text provider);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_write_windows_session_row", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern int ExecuteNative(RustSessionWriter writer, nint statement, in Row row, long timeoutMs);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_close_windows_session_writer", ExactSpelling = true, CallingConvention = CallingConvention.Cdecl)]
    private static extern void CloseNative(nint writer);
}
#endif
