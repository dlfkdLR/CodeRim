using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Parsing;

/// Projects only accounting metadata. Prompts and response bodies never leave the parser.
public static class ClaudeJsonlParser
{
    public static UsageEvent? Parse(ReadOnlyMemory<byte> line, byte[]? projectKey = null, string? sourceName = null)
    {
        if (line.Length > CodexJsonlParser.MaximumLineBytes) return null;
#if CODERIM_RUST_ACCOUNTING
        if (RustClaudeEventParser.ShouldProject(line.Span)
            && RustClaudeEventParser.TryParse(line.Span, projectKey, sourceName, out var projected)) return projected;
#endif
        try
        {
            using var document = JsonDocument.Parse(line);
            var root = document.RootElement;
            if (JsonFields.Text(root, "type") != "assistant" || JsonFields.Flag(root, "isApiErrorMessage")) return null;
            var message = JsonFields.Object(root, "message");
            if (JsonFields.Text(message, "role") != "assistant") return null;
            var id = JsonFields.Text(message, "id");
            var session = JsonFields.Text(root, "sessionId");
            var model = JsonFields.Text(message, "model");
            if (id is null || session is null || !ValidIdentifier(session) || model is null || !model.StartsWith("claude-", StringComparison.Ordinal)) return null;
            if (!TryParseDate(JsonFields.Text(root, "timestamp"), out var date)) return null;
            var usage = JsonFields.Object(message, "usage");
            var input = JsonFields.Count(usage, "input_tokens");
            var output = JsonFields.Count(usage, "output_tokens");
            var read = JsonFields.OptionalCount(usage, "cache_read_input_tokens");
            var write = JsonFields.OptionalCount(usage, "cache_creation_input_tokens");
            if (input is null || output is null || read is null || write is null) return null;
            return CreateEvent(id, session, model, date,
                new TokenUsage(input.Value + read.Value + write.Value, read.Value, output.Value, write.Value),
                JsonFields.Text(root, "agentId"), JsonFields.Text(root, "cwd"), projectKey, sourceName);
        }
        catch (JsonException) { return null; }
    }

    internal static bool TryParseDate(string? timestamp, out DateTimeOffset date) =>
        DateTimeOffset.TryParse(timestamp, System.Globalization.CultureInfo.InvariantCulture,
            System.Globalization.DateTimeStyles.AssumeUniversal, out date);

    internal static UsageEvent CreateEvent(string id, string session, string model, DateTimeOffset date,
        TokenUsage usage, string? agentId, string? cwd, byte[]? projectKey, string? sourceName)
    {
        var agent = AgentIdentifier(agentId);
        if (agent is null && sourceName?.StartsWith("agent-", StringComparison.Ordinal) == true) agent = AgentIdentifier(sourceName);
        var parent = Hash(session);
        var owner = agent is null ? parent : Hash("claude-agent|" + session + "|" + agent);
        return new UsageEvent(Hash(id), date, usage, model.ToLowerInvariant(), JsonFields.Folder(cwd), owner, "claude", ProjectIdentity(cwd, projectKey))
            { ImportParentSessionId = agent is null ? null : parent };
    }

    // Stream revisions take maxima of disjoint components, never max(total input).
    public static UsageEvent Merge(UsageEvent first, UsageEvent next)
    {
#if CODERIM_RUST_ACCOUNTING
        return Services.WindowsUsageMerge.Claude(first, next);
#else
        var read = Math.Max(first.Usage.CachedInputTokens, next.Usage.CachedInputTokens);
        var write = Math.Max(first.Usage.CacheWriteInputTokens ?? 0, next.Usage.CacheWriteInputTokens ?? 0);
        var input = Math.Max(first.Usage.UncachedInputTokens, next.Usage.UncachedInputTokens);
        // An agent transcript can also occur in a copied parent history. Explicit
        // agent ownership wins only over that exact parent, never an unrelated task.
        var owner = first.ImportParentSessionId is null && next.ImportParentSessionId == first.SessionId ? next : first;
        return owner with
        {
            OccurredAt = first.OccurredAt < next.OccurredAt ? first.OccurredAt : next.OccurredAt,
            Usage = new TokenUsage(input + read + write, read, Math.Max(first.Usage.OutputTokens, next.Usage.OutputTokens), write),
            Repaired = first.Repaired || next.Repaired
        };
#endif
    }

    private static string? AgentIdentifier(string? value)
    {
        if (value is null || !ValidIdentifier(value)) return null;
        return value.StartsWith("agent-", StringComparison.Ordinal) ? value : "agent-" + value;
    }

    private static bool ValidIdentifier(string value) => value is { Length: > 0 and <= 128 }
        && value.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '.' or '_');

    private static readonly byte[] ProcessProjectKey = RandomNumberGenerator.GetBytes(32);
    internal static string ProjectIdentity(string? path, byte[]? key) => path is null ? "unknown" :
        Convert.ToHexString(HMACSHA256.HashData(key ?? ProcessProjectKey, Encoding.UTF8.GetBytes(path.Replace('\\', '/').TrimEnd('/'))));
    internal static string Hash(string value) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(value)));
}

internal static class JsonFields
{
    internal static JsonElement Object(JsonElement parent, string name) =>
        parent.ValueKind == JsonValueKind.Object && parent.TryGetProperty(name, out var value) ? value : default;
    internal static string? Text(JsonElement parent, string name)
    {
        var value = Object(parent, name);
        return value.ValueKind == JsonValueKind.String ? DisplayText(value.GetString()) : null;
    }

    internal static string? DisplayText(string? text)
    {
        if (text is not { Length: > 0 and <= 512 }) return null;
        foreach (char character in text)
            if (char.IsControl(character)) return null;
        return text;
    }
    internal static bool Flag(JsonElement parent, string name) => Object(parent, name).ValueKind == JsonValueKind.True;
    internal static long? Count(JsonElement parent, string name)
    {
        var value = Object(parent, name);
        return value.ValueKind == JsonValueKind.Number && value.TryGetInt64(out var number)
            && number is >= 0 and <= CodexJsonlParser.MaximumTokenComponent ? number : null;
    }
    internal static long? OptionalCount(JsonElement parent, string name) =>
        Object(parent, name).ValueKind == JsonValueKind.Undefined ? 0 : Count(parent, name);
    internal static string Folder(string? path) => path is null ? "Unknown project" : path.Replace('\\', '/').TrimEnd('/').Split('/').Last();
}
