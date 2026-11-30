using System.Diagnostics;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Services;

internal static class FingerprintProbe
{
    private delegate (byte[] Full, byte[] Previous) Read(FileStream stream, long length, long prefix, CancellationToken token);

    internal static void Run(string directory)
    {
        var read = typeof(ActivityReader).GetMethod("Hashes", BindingFlags.Static | BindingFlags.NonPublic)!
            .CreateDelegate<Read>();
        var data = new byte[1024 * 1024 + 311];
        new Random(41978).NextBytes(data);
        var path = Path.Combine(directory, "peer-fingerprint-" + Guid.NewGuid().ToString("N"));
        File.WriteAllBytes(path, data);
        var receipts = new List<string>();
        var costs = new List<object>();
        var outcomes = new List<string>();
        try
        {
            foreach (var length in new[] { 0, 1, 31, 32, 55, 56, 63, 64, 65, 511, 1023, 1024, 1025, 4095, 4096, 4097,
                65535, 65536, 65537, 131071, 131072, 131073, data.Length })
            foreach (var prefix in new[] { 0, Math.Min(1, length), length / 2, Math.Max(0, length - 1), length }.Distinct())
            {
                using var stream = File.OpenRead(path);
                stream.Position = data.Length - 2;
                var actual = read(stream, length, prefix, default);
                if (!actual.Full.AsSpan().SequenceEqual(SHA256.HashData(data.AsSpan(0, length)))
                    || !actual.Previous.AsSpan().SequenceEqual(SHA256.HashData(data.AsSpan(0, prefix)))
                    || stream.Position != length) throw new InvalidDataException("Digest or final position changed.");
                receipts.Add(Convert.ToHexString(actual.Full) + Convert.ToHexString(actual.Previous));
            }

            var shortPath = path + ".short";
            try
            {
                File.WriteAllBytes(shortPath, data[..981]);
                using var stream = File.OpenRead(shortPath);
                try { read(stream, 982, 980, default); throw new InvalidDataException("Truncated read succeeded."); }
                catch (EndOfStreamException) { outcomes.Add("truncated"); }
                stream.Dispose();
                try { read(stream, 0, 0, default); throw new InvalidDataException("Disposed read succeeded."); }
                catch (ObjectDisposedException) { outcomes.Add("closed"); }
            }
            finally { File.Delete(shortPath); }

            foreach (var prefix in new[] { 0, 103, 65000, 65536, 78000 })
            {
                using var cancel = new CancellationTokenSource();
                using var stream = new InterruptedRead(path, cancel);
                try { read(stream, data.Length, prefix, cancel.Token); throw new InvalidDataException("Cancelled read succeeded."); }
                catch (OperationCanceledException error) when (error.CancellationToken == cancel.Token) { outcomes.Add("cancelled-" + stream.Position); }
            }

            foreach (var length in new[] { 119, 2048, 32768, 65536, 65537, 262144, data.Length })
            foreach (var prefix in new[] { 0, length - 19, length })
            {
                using var stream = File.OpenRead(path);
                var before = GC.GetAllocatedBytesForCurrentThread();
                var start = Stopwatch.GetTimestamp();
                for (int i=0; i<16; i++) _ = read(stream, length, prefix, default);
                costs.Add(new { length, prefix, elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds / 16,
                    allocated = (GC.GetAllocatedBytesForCurrentThread() - before) / 16 });
            }
        }
        finally { File.Delete(path); }
        Console.WriteLine(JsonSerializer.Serialize(new { entries=receipts.Count, outcomes,
            loaded = AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true,
            digest = Convert.ToHexString(SHA256.HashData(System.Text.Encoding.ASCII.GetBytes(string.Join("", receipts)))), costs }));
    }

    private sealed class InterruptedRead(string path, CancellationTokenSource stop)
        : FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read)
    {
        public override int Read(Span<byte> buffer)
        {
            var count = base.Read(buffer);
            stop.Cancel();
            return count;
        }
    }
}
