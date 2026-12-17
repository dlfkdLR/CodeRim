using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;
using CodeRim.Core.Services;

namespace CodeRim.Windows.Services;

internal sealed partial class ProviderConnections
{
    internal string? OwnedSetting(string id, string key) =>
        !OwnedProviderAccess.IsConnectionSetting(key) ? null
        : (id == "clinepass" && key == "CLINE_API_KEY") || (id == "openrouter" && key == "OPENROUTER_MANAGEMENT_API_KEY") || OwnedProviderAccess.AllowsEnvironmentSetting(key) ? EffectiveSetting(vault, id, key)
        : vault.Load("setting:" + id + ":" + key)?.Trim();

    private string? OwnedCredential(string id, out string? regionSetting)
    {
        // Read the region once. The account scope and the endpoint must use
        // the same setting that selected the key, even during a picker change.
        regionSetting = null;
        if (id == "clinepass") return EffectiveSetting(vault, id, "CLINE_API_KEY");
        var keys = OwnedProviderAccess.CredentialKeys(id);
        if (keys.Count == 0) return null;
        if (id == "moonshot")
        {
            regionSetting = OwnedSetting(id, "MOONSHOT_REGION");
            return MoonshotAuthentication.Region(regionSetting) is { } moonshotRegion
                ? MoonshotAuthentication.Credential(moonshotRegion, vault.Load, Environment.GetEnvironmentVariable) : null;
        }
        if (id == "deepseek")
            return DeepSeekAuthentication.Resolve("api", vault.Load, Environment.GetEnvironmentVariable)?.Token;
        if (id == "minimax")
        {
            regionSetting = OwnedSetting(id, "MINIMAX_REGION");
            var region = MiniMaxAuthentication.Region(regionSetting);
            if (region is null) return null;
            return vault.Load("provider:minimax:" + region)
                ?? (MiniMaxLegacyRegion(vault, region) == region ? vault.Load("provider:minimax") : null)
                ?? (MiniMaxAuthentication.Region(Environment.GetEnvironmentVariable("MINIMAX_REGION")) == region
                    ? Environment.GetEnvironmentVariable("MINIMAX_CODING_API_KEY") ?? Environment.GetEnvironmentVariable("MINIMAX_API_KEY") : null);
        }
        if (id is "copilot" or "gemini") return vault.Load("provider:" + id);
        if (ScriptProviders.TryGetOwnedDefinition(id, out var script) && script.PrimaryCredential(keys) is { } primary)
        {
            // The released script reads its named setting, then the explicit
            // environment key. Neither blank values nor aliases mask that account.
            var named = EffectiveSetting(vault, id, primary);
            if (named is not null) return named;
            foreach (var alias in keys)
                if (alias != primary && vault.Load("setting:" + id + ":" + alias)?.Trim() is { Length: > 0 } saved) return saved;
            if (vault.Load("provider:" + id)?.Trim() is { Length: > 0 } earlier) return earlier;
            foreach (var alias in keys)
                if (alias != primary && OwnedProviderAccess.IsExplicitApiKey(alias)
                    && Environment.GetEnvironmentVariable(alias)?.Trim() is { Length: > 0 } supplied) return supplied;
            return null;
        }
        foreach (var key in keys)
            if (vault.Load("setting:" + id + ":" + key) is { Length: > 0 } custom) return custom;
        if (vault.Load("provider:" + id) is { Length: > 0 } manual
            && (id is not ("factory" or "groq") || OwnedProviderAccess.IsPlainApiKey(manual))) return manual;
        foreach (var key in keys)
            if (OwnedProviderAccess.IsExplicitApiKey(key) && Environment.GetEnvironmentVariable(key) is { Length: > 0 } provided) return provided;
        return null;
    }

    internal SavedLogin? SelectedAccount(string id)
    {
        try { return new SavedAccounts(vault).SelectedForCodeRim(id); }
        catch (Exception error) when (error is System.IO.IOException or System.IO.InvalidDataException or JsonException
            or UnauthorizedAccessException or FormatException or InvalidOperationException or System.Security.Cryptography.CryptographicException)
        { return null; }
    }

    private string? OwnedScope(string id)
    {
        if (id is "codex" or "claude") return SelectedAccount(id)?.Identity.Id;
        if (OwnedProviderAccess.HasLocalEndpoint(id)) return null;
        var key = OwnedCredential(id, out var region);
        return key is null ? null : OwnedScope(id, key, region);
    }

    private string OwnedScope(string id, string key, string? region)
    {
        ScriptProviders.TryGetOwnedDefinition(id, out var script);
        var names = ScopeSettingNames(id, script);
        return HashOwnedScope(id, key, names.Select(name => IsOwnedRegion(id, name) ? region : ReadScopeSetting(id, name, script, key)));
    }

    private static bool IsOwnedRegion(string id, string name) =>
        (id, name) is ("moonshot", "MOONSHOT_REGION") or ("minimax", "MINIMAX_REGION");

    private string? ReadScopeSetting(string id, string name, ScriptDefinition? script, string credential)
    {
        if (id == "clinepass" && name == "CLINE_API_KEY") return credential;
        try { return OwnedSetting(id, name); }
        catch (Exception error) when (script is not null && !script.Settings.Any(field => field.Key == name)
            && error is System.IO.IOException or System.IO.InvalidDataException or UnauthorizedAccessException
                or System.Security.Cryptography.CryptographicException)
        {
            // A damaged, unused historical field has no effect on this script's
            // request. Keep its file intact. A field needed to select the key
            // has already been read by OwnedCredential and its errors propagate.
            return null;
        }
    }

    private static IEnumerable<string> ScopeSettingNames(string id, ScriptDefinition? script) =>
        NativeProviders.Settings(id).Select(x => x.Key).Concat(script?.Settings.Select(x => x.Key) ?? [])
            .Concat(NativeProviders.ScopeAliases(id)).Concat(ProviderCatalog.Find(id)?.EnvironmentKeys ?? [])
            .Where(OwnedProviderAccess.IsConnectionSetting).Distinct(StringComparer.Ordinal).Order(StringComparer.Ordinal);

    private static string HashOwnedScope(string id, string key, IEnumerable<string?> values) =>
        ScopeHash(JsonSerializer.Serialize(new { source = "coderim-owned-v1", id, key, settings = values.ToArray() }));

    private static ProviderReading ChangedConnection(string id, RotationCapture? capture)
    {
        if (capture is not null) capture.SourceChanged = true;
        return new(id, ReadingState.Unavailable, [], Message: "The connection changed. Refresh the selected account.");
    }

    private async Task<ProviderReading> FetchOwnedAsync(string id, AppSettings settings, RotationCapture? capture, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (id == "claude") return await ReadClaudeSnapshotAsync(() => SelectedAccount(id)?.Identity.Id, token).ConfigureAwait(false);
        if (id == "codex")
        {
            if (!settings.AccountLimitsEnabled) return new(id, ReadingState.Disabled, [], Message: "Account limits are turned off in Settings.");
            if (SelectedAccount(id) is not { } selected)
                return new(id, ReadingState.NeedsAuth, [], Message: "Choose or add a Codex account in CodeRim Settings.");
            var executable = settings.CodexExecutable ?? ResolveCodex();
            if (executable is null) return new(id, ReadingState.NeedsAuth, [], Message: "Install the official Codex CLI to refresh this account.");
            var accounts = new SavedAccounts(vault);
            try
            {
                var read = await SavedAccountLimitReader.ReadAsync(selected, executable, token: token).ConfigureAwait(false);
                var identity = read.RotatedCredential is { } rotated
                    ? accounts.StoreRotatedIdentity(selected, rotated)
                    : selected.Identity;
                if (identity is null) return ChangedConnection(id, capture);
                return new(id, read.Windows.Count > 0 ? ReadingState.Ready : ReadingState.Unavailable, read.Windows, DateTimeOffset.Now,
                    Plan: identity.Plan, Account: new(identity.Email, "Codex"));
            }
            catch (SavedAccountReadException error)
            {
                accounts.StoreRotated(selected, error.RotatedCredential);
                throw;
            }
        }
        if (!OwnedProviderAccess.HasKey(id) && !OwnedProviderAccess.HasLocalEndpoint(id))
            return new(id, ReadingState.Unsupported, [], Message: OwnedProviderAccess.Unavailable);
        var credential = OwnedCredential(id, out var region);
        if (capture is not null && id is "moonshot" or "minimax"
            && capture.SourceScope != (credential is null ? null : OwnedScope(id, credential, region)))
            return ChangedConnection(id, capture);
        if (id is "factory" or "groq" && credential is not null && !OwnedProviderAccess.IsPlainApiKey(credential)) credential = null;
        if (credential is null && !OwnedProviderAccess.HasLocalEndpoint(id))
        {
            if (capture?.SourceScope is not null && ScriptProviders.TryGetOwnedDefinition(id, out _)) return ChangedConnection(id, capture);
            return new(id, ReadingState.NeedsAuth, [], Message: id is "copilot" or "gemini"
                ? "Sign in or supply your credential in CodeRim Settings." : "Enter an API key in CodeRim Settings.");
        }
        string? Setting(string name) => name switch
        {
            "DEEPSEEK_USAGE_SOURCE" or "KIMI_USAGE_SOURCE" or "AMP_USAGE_SOURCE" or "ALIBABA_CODING_PLAN_SOURCE" or "MINIMAX_USAGE_SOURCE" => "api",
            "ANTIGRAVITY_USAGE_SOURCE" => "oauth",
            _ when IsOwnedRegion(id, name) => region,
            _ => OwnedSetting(id, name)
        };
        if (ScriptProviders.TryGetOwnedDefinition(id, out var script))
        {
            var keys = OwnedProviderAccess.CredentialKeys(id);
            var primary = script.PrimaryCredential(keys);
            var scopeNames = capture is not null && credential is not null ? ScopeSettingNames(id, script).ToArray() : null;
            var names = scopeNames ?? script.Settings.Select(field => field.Key)
                .Where(name => name != primary && OwnedProviderAccess.IsConnectionSetting(name)).Distinct(StringComparer.Ordinal);
            var values = names.ToDictionary(name => name,
                name => scopeNames is null ? OwnedSetting(id, name) : ReadScopeSetting(id, name, script, credential!), StringComparer.Ordinal);
            // Bind the two activity pages, credits, key lookup and store owner
            // to the same values even if the user switches accounts mid-read.
            if (capture is not null && capture.SourceScope != (scopeNames is null ? null
                : HashOwnedScope(id, credential!, scopeNames.Select(name => values[name]))))
                return ChangedConnection(id, capture);
            return await scripts.FetchOwnedAsync(id, name => name == primary ? credential
                : primary is null && keys.Contains(name, StringComparer.Ordinal) ? values.GetValueOrDefault(name) ?? credential
                : values.GetValueOrDefault(name), token).ConfigureAwait(false);
        }
        if (NativeProviders.Supported.Contains(id))
            return await native.FetchAsync(id, credential, Setting, token).ConfigureAwait(false);
        return await http.FetchAsync(id, credential, Setting, token).ConfigureAwait(false);
    }
}
