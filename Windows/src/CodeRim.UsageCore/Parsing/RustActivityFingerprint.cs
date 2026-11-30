#if CODERIM_RUST_ACCOUNTING
using System.Buffers;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Parsing;

internal static class RustActivityFingerprint
{
    private const int BlockSize = 65536;
    private static readonly byte[] EmptyDigest = SHA256.HashData([]);

    internal static (byte[] Full, byte[] Previous) Read(FileStream stream, long length, long previousLength, CancellationToken token)
    {
        stream.Position = 0;
        if (length == 0) return (EmptyDigest, EmptyDigest);
        if (length <= 1024 && (previousLength == 0 || previousLength == length))
        {
            Span<byte> block = stackalloc byte[(int)length];
            return ReadBlock(stream, block, previousLength, token);
        }
        return ReadBuffered(stream, length, previousLength, token);
    }

    private static (byte[] Full, byte[] Previous) ReadBlock(FileStream stream, Span<byte> buffer, long previousLength, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        stream.ReadExactly(buffer);
        var digest = new byte[32];
        if (!(RustAccountingLoadState.IsLoaded && (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS()) && Native.Hash(buffer, digest)))
            SHA256.HashData(buffer, digest);
        return (digest, previousLength == buffer.Length ? digest : EmptyDigest);
    }

    private static (byte[] Full, byte[] Previous) ReadBuffered(FileStream stream, long length, long previousLength, CancellationToken token)
    {
        int size = (int)Math.Min(BlockSize, length);
        byte[] rented = ArrayPool<byte>.Shared.Rent(size);
        var buffer = rented.AsSpan(0, size);
        try
        {
            if (length <= BlockSize && (previousLength == 0 || previousLength == length))
                return ReadBlock(stream, buffer, previousLength, token);

            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            long position = 0;
            byte[] prefix = EmptyDigest;
            while (position < length)
            {
                token.ThrowIfCancellationRequested();
                long end = position < previousLength ? previousLength : length;
                var chunk = buffer[..(int)Math.Min(buffer.Length, end - position)];
                stream.ReadExactly(chunk);
                hash.AppendData(chunk);
                position += chunk.Length;
                if (position == previousLength && position < length) prefix = hash.GetCurrentHash();
            }
            var full = hash.GetHashAndReset();
            return (full, previousLength == length ? full : prefix);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(buffer);
            ArrayPool<byte>.Shared.Return(rented);
        }
    }

    private static class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_activity_sha256",
            CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        private static extern unsafe int Compute(byte* input, nuint length, byte* digest);

        internal static unsafe bool Hash(ReadOnlySpan<byte> input, Span<byte> digest)
        {
            fixed (byte* data = input, result = digest) return Compute(data, (nuint)input.Length, result) == 1;
        }
    }
}
#endif
