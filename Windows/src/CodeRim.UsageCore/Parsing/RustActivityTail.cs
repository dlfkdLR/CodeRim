#if CODERIM_RUST_ACCOUNTING
using System.Buffers;
using System.Text;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Parsing;

internal static unsafe class RustActivityTail
{
    static RustActivityTail() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_activity_tail",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern long Find(long lower, long length, byte claude, nint context,
        delegate* unmanaged[Cdecl]<nint, long, byte*, uint, byte> read,
        delegate* unmanaged[Cdecl]<nint, byte*, uint, byte> inspect);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_activity_session_id",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern int FindMetadata(long length, nint context,
        delegate* unmanaged[Cdecl]<nint, long, byte*, uint, int> read,
        delegate* unmanaged[Cdecl]<nint, byte*, uint, byte, byte> inspect);

    // JsonDocument borrows this memory only inside the synchronous Inspect callback.
    // The parser disposes its document before the Rust scan advances or reuses the buffer.
    private sealed class ScanContext(FileStream stream, Func<ReadOnlyMemory<byte>, bool> decode, CancellationToken token)
        : MemoryManager<byte>
    {
        private byte* data;
        private int size;
        internal ExceptionDispatchInfo? Error;
        internal string? HeaderId;

        internal void Read(long position, Span<byte> output)
        {
            token.ThrowIfCancellationRequested();
            stream.Position = position;
            stream.ReadExactly(output);
        }

        internal int ReadSome(long position, Span<byte> output)
        {
            token.ThrowIfCancellationRequested();
            stream.Position = position;
            return stream.Read(output);
        }

        internal bool Inspect(byte* input, int length)
        {
            data = input;
            size = length;
            try { return decode(CreateMemory(length)); }
            finally
            {
                data = null;
                size = 0;
            }
        }

        public override Span<byte> GetSpan() => new(data, size);
        public override MemoryHandle Pin(int elementIndex = 0)
        {
            if ((uint)elementIndex > (uint)size) throw new ArgumentOutOfRangeException(nameof(elementIndex));
            return new MemoryHandle(data + elementIndex);
        }
        public override void Unpin() { }
        protected override void Dispose(bool disposing) { }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static byte Read(nint state, long position, byte* buffer, uint size)
    {
        var context = (ScanContext)GCHandle.FromIntPtr(state).Target!;
        try
        {
            context.Read(position, new Span<byte>(buffer, checked((int)size)));
            return 1;
        }
        catch (Exception ex)
        {
            context.Error = ExceptionDispatchInfo.Capture(ex);
            return 0;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int ReadSome(nint state, long position, byte* buffer, uint size)
    {
        var context = (ScanContext)GCHandle.FromIntPtr(state).Target!;
        try { return context.ReadSome(position, new Span<byte>(buffer, checked((int)size))); }
        catch (Exception ex)
        {
            context.Error = ExceptionDispatchInfo.Capture(ex);
            return -1;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static byte Inspect(nint state, byte* buffer, uint length)
    {
        var context = (ScanContext)GCHandle.FromIntPtr(state).Target!;
        try { return context.Inspect(buffer, checked((int)length)) ? (byte)1 : (byte)0; }
        catch (Exception ex)
        {
            context.Error = ExceptionDispatchInfo.Capture(ex);
            return 2;
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static byte InspectHeader(nint state, byte* data, uint length, byte isId)
    {
        var context = (ScanContext)GCHandle.FromIntPtr(state).Target!;
        try
        {
            if (isId == 0) return context.Inspect(data, checked((int)length)) ? (byte)1 : (byte)0;
            if (length != 0) context.HeaderId = Encoding.ASCII.GetString(new ReadOnlySpan<byte>(data, checked((int)length)));
            return 1;
        }
        catch (Exception ex)
        {
            context.Error = ExceptionDispatchInfo.Capture(ex);
            return 2;
        }
    }

    internal static string SessionId(FileStream stream, long length, string fallback, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        string result = fallback;
        using var context = new ScanContext(stream, line =>
        {
            // Rust already declined this record. Retain the typed decoder and its errors.
            var parsed = CodexJsonlParser.ParseManaged(line);
            if (parsed.Kind != ParsedLineKind.SessionMetadata) return false;
            result = parsed.SessionMetadata!.Id ?? fallback;
            return true;
        }, token);
        var handle = GCHandle.Alloc(context);
        try
        {
            var status = FindMetadata(length, GCHandle.ToIntPtr(handle), &ReadSome, &InspectHeader);
            context.Error?.Throw();
            if (status < 0) throw new InvalidOperationException("Invalid activity metadata bounds.");
            return context.HeaderId ?? result;
        }
        finally { handle.Free(); }
    }

    internal static long? Scan(FileStream stream, long lower, long length, bool claude,
        Func<ReadOnlyMemory<byte>, bool> decode, CancellationToken token)
    {
        if (length == lower) return null;
        using var context = new ScanContext(stream, decode, token);
        var handle = GCHandle.Alloc(context);
        try
        {
            var complete = Find(lower, length, claude ? (byte)1 : (byte)0, GCHandle.ToIntPtr(handle), &Read, &Inspect);
            context.Error?.Throw();
            if (complete == long.MinValue) throw new InvalidOperationException("Invalid activity scan bounds.");
            return complete < 0 ? null : complete;
        }
        finally { handle.Free(); }
    }
}
#endif
