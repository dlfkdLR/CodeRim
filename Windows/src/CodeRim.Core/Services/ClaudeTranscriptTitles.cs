using System.IO;
using System.Text;
using System.Text.Json;

namespace CodeRim.Core.Services;

/// <summary>
/// Scan appended Claude title records; late custom titles outrank generated titles.
/// </summary>
public sealed class ClaudeTranscriptTitles
{
    private const int ChunkBytes = 64 * 1024;
    private const int CachedFiles = 64;
    // shortcut: records over 1 MiB are skipped, raise only for a supported title needing more.
    private const int LineBytes = 1024 * 1024;
    private sealed class Scan
    {
        public long Offset;
        public long ReadOffset;
        public ulong Access;
        public byte[] Carry = [];
        public int CarryCount;
        public bool Discarding;
        public string? Custom;
        public string? Generated;
    }
    private static readonly byte[] Marker = Encoding.UTF8.GetBytes("-title\"");
    private readonly Dictionary<string, Scan> scans = new(StringComparer.OrdinalIgnoreCase);
    private readonly object gate = new();
    private ulong access;

    public static ClaudeTranscriptTitles Shared { get; } = new();

    public string? Title(string transcript)
    {
        lock (gate)
        {
            if (!scans.TryGetValue(transcript, out var scan))
            {
                if (scans.Count >= CachedFiles) scans.Remove(scans.MinBy(pair => pair.Value.Access).Key);
                scans[transcript] = scan = new Scan();
            }
            scan.Access = ++access;
            try
            {
                using var stream = new FileStream(transcript, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                if (stream.Length < scan.ReadOffset) scans[transcript] = scan = new Scan { Access = access };
                var end = stream.Length;
                if (end > scan.ReadOffset)
                {
                    stream.Seek(scan.ReadOffset, SeekOrigin.Begin);
                    var chunk = new byte[(int)Math.Min(ChunkBytes, end - scan.ReadOffset)];
#if CODERIM_RUST_ACCOUNTING
                    // Avoid loading the bridge for short first reads. The hosted application
                    // normally has it loaded after the first usage refresh.
                    bool useNative = end - scan.ReadOffset >= LineBytes ||
                        AppContext.GetData(CodeRim.Core.Domain.RustAccountingLoadState.AppContextKey) is true;
#endif
                    while (scan.ReadOffset < end)
                    {
                        var read = stream.Read(chunk, 0, (int)Math.Min(chunk.Length, end - scan.ReadOffset));
                        if (read == 0) break;
                        var data = chunk.AsSpan(0, read);
#if CODERIM_RUST_ACCOUNTING
                        if (useNative && data.Length >= 512)
                        {
                            // A carried line must finish before a native batch can start.
                            // Leave a short suffix after it in the incremental reader.
                            var searchable = scan.CarryCount == 0 && !scan.Discarding ? data : data[..^512];
                            if (searchable.Contains((byte)'\n'))
                            {
                                ConsumeNative(data, scan);
                                continue;
                            }
                        }
#endif
                        ConsumeManaged(data, scan);
                    }
                }
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
            finally { if (scan.CarryCount == 0) scan.Carry = []; }
            return scan.Custom ?? scan.Generated;
        }
    }

#if CODERIM_RUST_ACCOUNTING
    private static void ConsumeNative(ReadOnlySpan<byte> data, Scan scan)
    {
        while (!data.IsEmpty)
        {
            if (scan.CarryCount == 0 && !scan.Discarding && data.Length >= 512)
            {
                var consumed = RustClaudeTitleBlock.Consume(data, ref scan.Custom, ref scan.Generated);
                if (consumed > 0)
                {
                    scan.ReadOffset += consumed;
                    scan.Offset = scan.ReadOffset;
                    data = data[consumed..];
                    continue;
                }
            }
            // Finish a partial record or pass an ambiguous complete row to the original
            // decoder. The public cursor advances before that decoder can throw.
            var newline = data.IndexOf((byte)'\n');
            var count = newline < 0 ? data.Length : newline + 1;
            ConsumeManaged(data[..count], scan);
            data = data[count..];
        }
    }
#endif

    private static void ConsumeManaged(ReadOnlySpan<byte> data, Scan scan)
    {
        while (!data.IsEmpty)
        {
            var newline = data.IndexOf((byte)'\n');
            var part = newline < 0 ? data : data[..newline];
            if (!scan.Discarding)
            {
                var required = scan.CarryCount + part.Length;
                if (required <= LineBytes)
                {
                    if (required > scan.Carry.Length)
                        Array.Resize(ref scan.Carry, Math.Min(LineBytes, Math.Max(required, scan.Carry.Length * 2)));
                    part.CopyTo(scan.Carry.AsSpan(scan.CarryCount));
                    scan.CarryCount = required;
                }
                else { scan.Carry = []; scan.CarryCount = 0; scan.Discarding = true; }
            }
            scan.ReadOffset += part.Length;
            if (newline < 0) break;
            scan.ReadOffset++;
            scan.Offset = scan.ReadOffset;
            if (!scan.Discarding) Fold(scan.Carry.AsSpan(0, scan.CarryCount), scan);
            scan.CarryCount = 0;
            scan.Discarding = false;
            data = data[(newline + 1)..];
        }
    }

    private static void Fold(ReadOnlySpan<byte> data, Scan scan)
    {
        while (data.Length > 0)
        {
            var end = data.IndexOf((byte)'\n');
            var line = end < 0 ? data : data[..end];
            data = end < 0 ? [] : data[(end + 1)..];
            if (line.IndexOf(Marker) < 0) continue;
            try
            {
                using var document = JsonDocument.Parse(line.ToArray());
                var root = document.RootElement;
                if (root.ValueKind != JsonValueKind.Object || !root.TryGetProperty("type", out var type) || type.ValueKind != JsonValueKind.String) continue;
                string? Text(string key) => root.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.String
                    && value.GetString()?.Trim() is { Length: > 0 } text ? text : null;
                switch (type.GetString())
                {
                    case "custom-title": if (Text("customTitle") is { } custom) scan.Custom = custom; break;
                    case "ai-title": if (Text("aiTitle") is { } generated) scan.Generated = generated; break;
                }
            }
            // GetString reports ill-formed UTF-8 and unpaired surrogate escapes as
            // InvalidOperationException. Treat those like other malformed title records.
            catch (Exception error) when (error is JsonException or InvalidOperationException) { }
        }
    }
}
