using System.Runtime.InteropServices;
using System.Text;
using CodeRim.Core.Domain;
using static CodeRim.Core.Domain.RustAccountingLibrary;

namespace CodeRim.Core.Parsing;

internal static class RustCodexTokenParser
{
    // This is the shared cr_token_json layout. A zero timestamp length means that
    // the original Windows parser must handle this record and its diagnostics.
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct TokenRow(RawUsage Last, RawUsage Cumulative,
        long HasLast, long HasCumulative, long Ordinal, long HasOrdinal, nuint Offset, nuint Length);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct TextRange(nuint Offset, nuint Length)
    {
        internal ReadOnlySpan<byte> Slice(ReadOnlySpan<byte> line, int maximum)
        {
            if (Length > (nuint)maximum || Offset > (nuint)line.Length || Length > (nuint)line.Length - Offset)
                throw new InvalidDataException("Rust returned an invalid metadata range.");
            return line.Slice((int)Offset, (int)Length);
        }

        internal string? Identifier(ReadOnlySpan<byte> line) =>
            Length == 0 ? null : Encoding.ASCII.GetString(Slice(line, 256));

        internal DateTimeOffset? Timestamp(ReadOnlySpan<byte> line)
        {
            if (Length == 0) return null;
            ReadOnlySpan<byte> text = Slice(line, 64);
            Span<char> chars = stackalloc char[text.Length];
            Encoding.ASCII.GetChars(text, chars);
            return CodexJsonlParser.ParseTimestamp(chars);
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct MetadataRow(TextRange Timestamp, TextRange Id, TextRange Model,
        TextRange Cwd, TextRange Fork, TextRange Parent, long Ordinal, long HasOrdinal,
        long StartedAt, long HasStartedAt);

    static RustCodexTokenParser() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_parse_token_json", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe TokenRow Parse(byte* input, nuint length);

    private enum HeaderKind : uint { Missing = 0, Session = 2, TaskStart = 4 }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_parse_codex_metadata", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe HeaderKind ParseMetadata(byte* input, nuint length, out MetadataRow row);

    internal static unsafe ParsedLine? TryMetadata(ReadOnlySpan<byte> line)
    {
        if (!RustAccountingLoadState.IsLoaded || line.Length > 8192) return null;
        if (line.StartsWith("{\"type\":\"response_item\""u8)) return null;
        var prefix = line[..Math.Min(line.Length, 192)];
        if (prefix.IndexOf("\"session_meta\""u8) < 0 && prefix.IndexOf("\"task_started\""u8) < 0) return null;

        // These forms are outside the shared decoder's unescaped ASCII integer grammar.
        if (!Ascii.IsValid(line) || line.Contains((byte)'\\') || line.Contains((byte)'[')
            || line.IndexOf("\"ordinal\":\""u8) >= 0) return null;
        MetadataRow row;
        HeaderKind kind;
        fixed (byte* bytes = line)
            kind = ParseMetadata(bytes, (nuint)line.Length, out row);
        if (kind == HeaderKind.Missing) return null;
        var timestamp = row.Timestamp.Timestamp(line);
        long? ordinal = row.HasOrdinal == 0 ? null : row.Ordinal;
        if (kind == HeaderKind.Session)
            return new ParsedLine(ParsedLineKind.SessionMetadata, SessionMetadata: new SessionMetadata(
                row.Id.Identifier(line), row.Fork.Identifier(line), row.Parent.Identifier(line), ordinal, timestamp));
        if (kind == HeaderKind.TaskStart && timestamp is { } occurredAt)
            return new ParsedLine(ParsedLineKind.TaskStarted, TaskStarted: new TaskStartedMetadata(
                occurredAt, row.HasStartedAt == 0 ? null : CodexJsonlParser.UnixTimestamp(row.StartedAt), ordinal));
        return null;
    }

    internal static unsafe TokenObservation? TryParse(ReadOnlySpan<byte> line)
    {
        if (line.IndexOf("\"token_count\""u8) < 0) return null;

        TokenRow row;
        // Pin the exact span (including its offset) for one synchronous call.
        // Rust returns numeric counters and indices and retains no pointer.
        fixed (byte* bytes = line)
            row = Parse(bytes, (nuint)line.Length);
        if (row.Length == 0) return null;
        if (row.Length > 64 || row.Offset > (nuint)line.Length || row.Length > (nuint)line.Length - row.Offset)
            throw new InvalidDataException("Rust returned an invalid timestamp range.");

        Span<char> timestamp = stackalloc char[(int)row.Length];
        Encoding.ASCII.GetChars(line.Slice((int)row.Offset, (int)row.Length), timestamp);
        if (CodexJsonlParser.ParseTimestamp(timestamp) is not { } date) return null;
        return new TokenObservation(date, row.HasOrdinal == 0 ? null : row.Ordinal,
            row.HasLast == 0 ? null : row.Last.ToUsage(), row.HasCumulative == 0 ? null : row.Cumulative.ToUsage());
    }
}
