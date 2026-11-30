using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.Json;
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

        internal string? JsonString(ReadOnlySpan<byte> line)
        {
            if (Length == 0) return null;
            var reader = new Utf8JsonReader(Slice(line, 8192));
            if (!reader.Read() || reader.TokenType != JsonTokenType.String)
                throw new InvalidDataException("Rust returned an invalid source string.");
            return reader.GetString();
        }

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

    private enum HeaderKind : uint { Missing = 0, Session = 2, Context = 3, TaskStart = 4 }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_parse_codex_metadata", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe HeaderKind ParseMetadata(byte* input, nuint length, out MetadataRow row);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_windows_codex_source_context", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe HeaderKind ParseSourceContext(byte* input, nuint length, out MetadataRow row);

    internal readonly record struct SourceContext(ParsedLine? Header, string? Model, string? Cwd, DateTimeOffset? ProjectDate);

    internal static unsafe SourceContext? ReadSourceContext(ReadOnlySpan<byte> line, bool sawMetadata)
    {
        if (!RustAccountingLoadState.IsLoaded || line.Length > 8192) return null;
        MetadataRow row;
        HeaderKind kind;
        fixed (byte* bytes = line) kind = ParseSourceContext(bytes, (nuint)line.Length, out row);
        if (kind is not (HeaderKind.Session or HeaderKind.Context)) return null;

        ParsedLine? header = null;
        string? model = null, cwd = null, date = null;
        DateTimeOffset? projectDate = null;
        if (kind == HeaderKind.Context || !sawMetadata)
        {
            model = JsonFields.DisplayText(row.Model.JsonString(line));
            cwd = JsonFields.DisplayText(row.Cwd.JsonString(line));
            if (cwd is not null)
            {
                date = row.Timestamp.JsonString(line);
                if (DateTimeOffset.TryParse(JsonFields.DisplayText(date), CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var value))
                    projectDate = value;
            }
        }
        if (kind == HeaderKind.Session)
            header = new ParsedLine(ParsedLineKind.SessionMetadata, SessionMetadata: new SessionMetadata(
                CodexJsonlParser.Identifier(row.Id.JsonString(line)), CodexJsonlParser.Identifier(row.Fork.JsonString(line)), CodexJsonlParser.Identifier(row.Parent.JsonString(line)),
                row.HasOrdinal == 0 ? null : row.Ordinal, CodexJsonlParser.ParseTimestamp(date ?? row.Timestamp.JsonString(line))));
        return new SourceContext(header, model, cwd, projectDate);
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_windows_usage_markers", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe CodexMarkers Markers(byte* input, nuint length);

    // The short leaf scans at most 256 borrowed bytes, without allocation,
    // callbacks or blocking. Larger records keep the normal GC transition.
    [SuppressGCTransition]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(BridgeName, EntryPoint = "cr_windows_usage_markers", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    private static extern unsafe CodexMarkers ShortMarkers(byte* input, nuint length);

    internal static unsafe CodexMarkers FindMarkers(ReadOnlySpan<byte> line)
    {
        fixed (byte* bytes = line)
            return line.Length <= 256 ? ShortMarkers(bytes, (nuint)line.Length) : Markers(bytes, (nuint)line.Length);
    }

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

    // Token timestamps are UTC on Windows. The standard .NET round-trip parser
    // reads ASCII ISO dates directly and validates their calendar/offset. Other
    // forms retain the importer's invariant-culture parsing, including rounding.
    private static DateTimeOffset? ParseUsageDate(ReadOnlySpan<byte> raw)
    {
        if (raw.Length >= 20 && (raw[^1] == (byte)'Z' || raw.Length >= 25 && raw[^6] is (byte)'+' or (byte)'-'))
        {
            int zone = raw[^1] == (byte)'Z' ? raw.Length - 1 : raw.Length - 6;
            if (zone == 27 && System.Buffers.Text.Utf8Parser.TryParse(raw, out DateTimeOffset value,
                out int consumed, 'O') && consumed == raw.Length) return value.ToUniversalTime();
            if (zone == 19 || zone is >= 21 and <= 26 && raw[19] == (byte)'.')
            {
                Span<byte> canonical = stackalloc byte[33];
                raw[..zone].CopyTo(canonical);
                if (zone == 19) canonical[19] = (byte)'.';
                canonical[Math.Max(zone, 20)..27].Fill((byte)'0');
                raw[zone..].CopyTo(canonical[27..]);
                var formatted = canonical[..(27 + raw.Length - zone)];
                if (System.Buffers.Text.Utf8Parser.TryParse(formatted, out value, out consumed, 'O')
                    && consumed == formatted.Length) return value.ToUniversalTime();
            }
        }
        Span<char> text = stackalloc char[raw.Length];
        Encoding.ASCII.GetChars(raw, text);
        return CodexJsonlParser.ParseTimestamp(text);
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

        var rawDate = line.Slice((int)row.Offset, (int)row.Length);
        if (ParseUsageDate(rawDate) is not { } date) return null;
        return new TokenObservation(date, row.HasOrdinal == 0 ? null : row.Ordinal,
            row.HasLast == 0 ? null : row.Last.ToUsage(), row.HasCumulative == 0 ? null : row.Cumulative.ToUsage());
    }
}
