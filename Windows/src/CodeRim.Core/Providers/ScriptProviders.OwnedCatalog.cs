using System.Diagnostics.CodeAnalysis;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Providers;

public sealed partial class ScriptProviders
{
#if CODERIM_RUST_ACCOUNTING
    private static readonly Lazy<Dictionary<string, Lazy<ScriptDefinition>>> OwnedDefinitions = new(() =>
    {
        var definitions = new Dictionary<string, Lazy<ScriptDefinition>>(StringComparer.Ordinal);
        foreach (var script in Scripts)
        {
            var id = script == "zai" ? "glm" : script;
            if (OwnedProviderAccess.HasKey(id) || OwnedProviderAccess.HasLocalEndpoint(id))
                definitions.Add(id, new(() => ReadOwnedDefinition(id)));
        }
        return definitions;
    });

    private static ScriptDefinition ReadOwnedDefinition(string id)
    {
        var script = id == "glm" ? "zai" : id;
        var source = Resource(script).Replace("\r\n", "\n", StringComparison.Ordinal);
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(source));
        var json = RustScriptSettings.ForSource(hash);
        if (json is null) return Catalog[id];
        return new(script, JsonSerializer.Deserialize<ProviderSetting[]>(json, Options)!, []);
    }
#endif

    public static bool TryGetOwnedDefinition(string id, [NotNullWhen(true)] out ScriptDefinition? definition)
    {
#if CODERIM_RUST_ACCOUNTING
        ArgumentNullException.ThrowIfNull(id, "key");
        definition = (id == "glm" || Array.IndexOf(Scripts, id) >= 0)
            && OwnedDefinitions.Value.TryGetValue(id, out var source) ? source.Value : null;
        return definition is not null;
#else
        return Catalog.TryGetValue(id, out definition);
#endif
    }

    public Task<ProviderReading> FetchOwnedAsync(string id, Func<string, string?> setting, CancellationToken token)
        => FetchAsync(id, setting, null, null, owned: true, token);
}
