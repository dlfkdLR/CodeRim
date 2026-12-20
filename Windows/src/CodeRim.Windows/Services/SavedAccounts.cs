using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Text.Json.Nodes;
using CodeRim.Core.Services;
using static CodeRim.Core.Providers.ProviderParsers;

namespace CodeRim.Windows.Services;

internal sealed record SavedLogin(string Provider, LoginIdentity Identity, string Credential, string? Profile,
    [property: System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    string? OfficialExecutable = null);
internal sealed class AccountSwitchCommittedException() : InvalidOperationException(
    "The Codex login was changed, but verification did not finish. Check the current account in the official CLI before retrying.");
internal sealed class SavedAccountConflictException() : IOException(
    "Saved accounts changed. Check the account list and try again.");
internal sealed class AccountRemovalCommittedException(Exception cause) : IOException(
    "Account removed. CodeRim could not clear its selection. Check access to the Windows credential store.", cause);
internal sealed class SavedAccounts(CredentialVault vault, Func<AccountOperationLease>? operationLease = null)
{
    internal delegate Task<JsonElement> CodexRpc(string executable, string method, CancellationToken token);
    private readonly Func<AccountOperationLease> acquireOperation = operationLease ?? AccountOperationLease.Acquire;
    private static int switching;
    internal static bool OperationInProgress => Volatile.Read(ref switching) != 0;

    internal IReadOnlyList<string> PreviousAccountLabels(string provider)
    {
        if (!OwnedProviderAccess.Enabled || vault.Load("accounts:" + provider) is not { } json) return [];
        using var document = JsonDocument.Parse(json);
        if (document.RootElement.ValueKind != JsonValueKind.Array) return [];
        var verified = Read(provider).Select(account => account.Identity.Id).ToHashSet(StringComparer.Ordinal);
        return document.RootElement.EnumerateArray().Take(12)
            .Select(account => Get(account, "Identity"))
            .Where(identity => Text(identity, "Id") is { } id && !verified.Contains(id))
            .Select(identity => Text(identity, "Email"))
            .OfType<string>().Where(email => email.Length is > 0 and <= 320 && !email.Any(char.IsControl)).ToArray();
    }

    // The old collection combined user imports and isolated sign-ins without origin metadata.
    // Only the isolated official flow populates the new collection.
    private static string AccountsKey(string provider) =>
        (OwnedProviderAccess.Enabled ? "official-accounts:" : "accounts:") + provider;

    internal IReadOnlyList<SavedLogin> Read(string provider) => ReadList(provider).Accounts;

    private (SavedLogin[] Accounts, string? Version) ReadList(string provider)
    {
        var snapshot = vault.LoadVersioned(AccountsKey(provider));
        return snapshot is null ? ([], null) : (ParseSaved(provider, snapshot.Value), snapshot.Version);
    }

    // Quota renewals commit outside the account operation lease. Never overwrite
    // a newer list, even when the user is editing a different row.
    private void WriteList(string provider, string? version, string json)
    {
        var key = AccountsKey(provider);
        if (!OwnedProviderAccess.Enabled) vault.Save(key, json);
        else if (!vault.SaveIfUnchanged(key, version, json))
            throw new SavedAccountConflictException();
    }

    private bool ClearSelection(string provider, string id)
    {
        var key = "selected-account:" + provider;
        return vault.LoadVersioned(key) is not { } marker || marker.Value != id ||
            vault.DeleteIfUnchanged(key, marker.Version);
    }

    internal SavedLogin? SelectedForCodeRim(string provider)
    {
        var selectionKey = "selected-account:" + provider;
        var selection = vault.LoadVersioned(selectionKey);
        if (selection is null || vault.LoadVersioned(AccountsKey(provider)) is not { } snapshot) return null;
        var accounts = ParseSaved(provider, snapshot.Value);
        var selected = accounts.SingleOrDefault(account => account.Identity.Id == selection.Value);
        // A re-add can retire an orphaned selection between the two reads.
        if (OwnedProviderAccess.Enabled && selected is not null && vault.Version(selectionKey) != selection.Version)
            return null;
        if (OwnedProviderAccess.Enabled && provider == "claude" && selected is not null &&
            accounts.Count(x => x.Identity.Email == selected.Identity.Email && x.Identity.Organization == selected.Identity.Organization) == 1 &&
            (selected.OfficialExecutable ?? ProviderConnections.ResolveExecutable("claude.exe")) is { } executable)
        {
            try { vault.PublishClaudeHookIdentity(selection.Version, snapshot.Version, selected.Identity, executable); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        }
        return selected;
    }
    internal void SelectForCodeRim(SavedLogin account)
    {
        using var lease = acquireOperation();
        if (!Read(account.Provider).Any(saved => saved.Identity.Id == account.Identity.Id))
            throw new InvalidDataException("This saved account is unavailable.");
        vault.Save("selected-account:" + account.Provider, account.Identity.Id);
        if (OwnedProviderAccess.Enabled && account.Provider == "claude") _ = SelectedForCodeRim("claude");
    }
    private static SavedLogin[] ParseSaved(string provider, string json)
    {
        var saved = JsonSerializer.Deserialize<SavedLogin[]>(json) ?? [];
        if (saved.Length > 12 || saved.Select(x => x.Identity.Id).Distinct(StringComparer.Ordinal).Count() != saved.Length) throw new InvalidDataException("Saved account list is invalid.");
        foreach (var account in saved)
            if (account.Provider != provider || Identity(provider, account.Credential, account.Profile) != account.Identity) throw new InvalidDataException("Saved account identity is invalid.");
        return saved;
    }
    internal static SavedLogin Current(string provider) => OwnedProviderAccess.Enabled
        ? throw new InvalidOperationException("Select a saved account in CodeRim.")
        : ReadLogin(provider, Paths(provider));
    internal static SavedLogin ReadLogin(string provider, (string Credential, string? Profile) paths)
    {
        var credential = GuardedFile.Read(paths.Credential);
        var profile = paths.Profile is { } path ? GuardedFile.Read(path) : null;
        return ParseLogin(provider, credential, profile);
    }
    private static SavedLogin ParseLogin(string provider, string credential, string? profile)
    {
        var identity = Identity(provider, credential, profile);
        // Persist only Claude OAuth and account fields, never unrelated configuration.
        if (provider == "claude")
        {
            credential = new JsonObject { ["claudeAiOauth"] = JsonNode.Parse(credential)!["claudeAiOauth"]!.DeepClone() }.ToJsonString();
            profile = new JsonObject { ["oauthAccount"] = JsonNode.Parse(profile!)!["oauthAccount"]!.DeepClone() }.ToJsonString();
        }
        return new(provider, identity, credential, profile);
    }
    internal static SavedLogin ParseCredential(string provider, string credential) => ParseLogin(provider, credential, null);
    /// <summary>
    /// Renew only an unchanged saved credential; removal/replacement wins and failed persistence returns false.
    /// </summary>
    internal bool StoreRotated(SavedLogin original, string renewedCredential) =>
        StoreRotatedIdentity(original, renewedCredential) is not null;

    // Return only the identity accepted by the compare-and-swap. Reading the
    // store again could pair this response with a later sign-in.
    internal LoginIdentity? StoreRotatedIdentity(SavedLogin original, string renewedCredential)
    {
        var provider = original.Provider; var id = original.Identity.Id;
        var key = AccountsKey(provider);
        var snapshot = vault.LoadVersioned(key);
        if (snapshot is null) return null;
        var renewed = ParseLogin(provider, renewedCredential, null);
        if (renewed.Identity.Id != id) return null;
        for (var attempt = 0; ; attempt++)
        {
            var accounts = ParseSaved(provider, snapshot.Value);
            var current = accounts.SingleOrDefault(x => x.Identity.Id == id);
            if (current?.Credential != original.Credential || (OwnedProviderAccess.Enabled && current != original)) return null;
            var updated = accounts.Select(x => x.Identity.Id == id ? renewed : x).ToArray();
            if (vault.SaveIfUnchanged(key, snapshot.Version, JsonSerializer.Serialize(updated))) return renewed.Identity;

            // An unrelated edit can commit while the probe saves the only
            // renewed login. Rebase once, only if the full target row still matches.
            if (!OwnedProviderAccess.Enabled || attempt != 0) return null;
            snapshot = vault.LoadVersioned(key);
            if (snapshot is null) return null;
        }
    }
    internal static string? CurrentAccountLabel(string provider, bool synthetic)
    {
        if (provider is not ("codex" or "claude")) return null;
        if (synthetic) return "preview@example.invalid";
        try { return Current(provider).Identity.Email; }
        catch (Exception error) when (error is IOException or InvalidDataException or JsonException or UnauthorizedAccessException or FormatException or InvalidOperationException) { return null; }
    }
    internal void SaveCurrent(string provider)
    {
        if (Interlocked.CompareExchange(ref switching, 1, 0) != 0) throw new AccountOperationBusyException();
        try { using var lease = acquireOperation(); Save(Current(provider)); }
        finally { Interlocked.Exchange(ref switching, 0); }
    }
    internal async Task SaveCurrentAsync(string provider, string executable, Func<Task>? waitForRefresh = null, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested();
        if (Interlocked.CompareExchange(ref switching, 1, 0) != 0) throw new AccountOperationBusyException();
        try
        {
            using var lease = acquireOperation();
            token.ThrowIfCancellationRequested();
            if (waitForRefresh is not null) await waitForRefresh().ConfigureAwait(true);
            token.ThrowIfCancellationRequested();
            var before = Current(provider);
            CheckPolicy(provider, Paths(provider).Credential);
            if (provider == "codex")
            {
                var configuration = await AppServerClient.ReadAsync(executable, "config/read", token).ConfigureAwait(true);
                LoginIdentity.ValidateCodexPolicy(Get(configuration, "config"), before.Identity.Organization);
            }
            await VerifyAsync(before, executable, token).ConfigureAwait(true);
            var after = Current(provider);
            if (before.Identity.Id != after.Identity.Id) throw new IOException("The CLI login changed during verification.");
            Save(after);
        }
        finally { Interlocked.Exchange(ref switching, 0); }
    }
    internal async Task AddAsync(string provider, string executable, CancellationToken token,
        Action<string>? onReplaced = null)
    {
        token.ThrowIfCancellationRequested();
        string? replacedId = null;
        if (Interlocked.CompareExchange(ref switching, 1, 0) != 0) throw new AccountOperationBusyException();
        try
        {
            using var lease = acquireOperation();
            token.ThrowIfCancellationRequested();
            if (!OwnedProviderAccess.Enabled) CheckPolicy(provider, Paths(provider).Credential);
            if (provider == "codex" && !OwnedProviderAccess.Enabled)
            {
                var policy = await AppServerClient.ReadAsync(executable, "config/read", token).ConfigureAwait(true);
                LoginIdentity.ValidateCodexSignInPolicy(Get(policy, "config"));
            }
            var added = await IsolatedAccountSignIn.RunAsync(provider, executable, token: token).ConfigureAwait(true);
            if (provider == "codex" && !OwnedProviderAccess.Enabled)
            {
                var configuration = await AppServerClient.ReadAsync(executable, "config/read", token).ConfigureAwait(true);
                LoginIdentity.ValidateCodexPolicy(Get(configuration, "config"), added.Identity.Organization);
            }
            token.ThrowIfCancellationRequested();
            if (Save(added)) replacedId = added.Identity.Id;
        }
        finally { Interlocked.Exchange(ref switching, 0); }
        // Refresh is blocked while switching. Notify on this same UI turn after
        // releasing the lease, before a pending quota response can resume.
        if (replacedId is not null) onReplaced?.Invoke(replacedId);
    }
    internal static async Task<string> VerifyCurrentIdAsync(string provider, string executable, CancellationToken token = default)
    {
        var before = Current(provider);
        await VerifyAsync(before, executable, token).ConfigureAwait(true);
        if (Current(provider).Identity.Id != before.Identity.Id) throw new IOException("The current account changed during verification.");
        return before.Identity.Id;
    }
    private static async Task VerifyAsync(SavedLogin selected, string executable, CancellationToken token, CodexRpc? codexRpc = null)
    {
        if (selected.Provider == "codex")
        {
            var result = await (codexRpc ?? AppServerClient.ReadAsync)(executable, "account/read", token).ConfigureAwait(true);
            var active = Get(result, "account");
            if (Text(active, "type") != "chatgpt" || Text(active, "email") != selected.Identity.Email)
                throw new InvalidOperationException("The official Codex CLI could not verify the selected account.");
        }
        else
        {
            using var status = JsonDocument.Parse(await BoundedProcess.RunAsync(executable, ["auth", "status"], cancellationToken: token).ConfigureAwait(true));
            if (Get(status.RootElement, "loggedIn").ValueKind != JsonValueKind.True || Text(status.RootElement, "authMethod") != "claude.ai"
                || Text(status.RootElement, "email") != selected.Identity.Email || Text(status.RootElement, "orgId") != selected.Identity.Organization)
                throw new InvalidOperationException("The official Claude CLI could not verify the selected account.");
        }
    }
    // True only when this save replaced a login already in the vault.
    private bool Save(SavedLogin account)
    {
        var (previous, version) = ReadList(account.Provider);
        var entries = previous.Where(x => x.Identity.Id != account.Identity.Id).Append(account).ToArray();
        if (entries.Length > 12) throw new InvalidOperationException("You can save up to 12 accounts per provider.");
        var json = JsonSerializer.Serialize(entries);
        if (json.Length > 500000) throw new InvalidOperationException("The saved account vault is full.");
        var replaced = entries.Length == previous.Length;
        // Removal commits the list first. An interrupted removal must not
        // silently select a later sign-in with the same ID.
        if (OwnedProviderAccess.Enabled && !replaced && !ClearSelection(account.Provider, account.Identity.Id))
            throw new SavedAccountConflictException();
        WriteList(account.Provider, version, json);
        return replaced;
    }
    internal void Remove(string provider, string id)
    {
        if (Interlocked.CompareExchange(ref switching, 1, 0) != 0) throw new AccountOperationBusyException();
        try
        {
            using var lease = acquireOperation();
            var (previous, version) = ReadList(provider);
            WriteList(provider, version, JsonSerializer.Serialize(previous.Where(x => x.Identity.Id != id).ToArray()));
            // A selection made after this commit belongs to the newer writer.
            if (OwnedProviderAccess.Enabled)
            {
                try { _ = ClearSelection(provider, id); }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException or
                    InvalidDataException or System.Security.Cryptography.CryptographicException)
                {
                    throw new AccountRemovalCommittedException(error);
                }
            }
        }
        finally { Interlocked.Exchange(ref switching, 0); }
    }
    internal async Task SwitchAsync(SavedLogin selected, string executable, Func<Task>? waitForRefresh = null, CodexRpc? codexRpc = null, CancellationToken token = default)
    {
        if (OwnedProviderAccess.Enabled) throw new InvalidOperationException("Select this account in CodeRim instead.");
        token.ThrowIfCancellationRequested();
        if (Interlocked.CompareExchange(ref switching, 1, 0) != 0) throw new AccountOperationBusyException();
        try
        {
            using var lease = acquireOperation();
            token.ThrowIfCancellationRequested();
            if (waitForRefresh is not null) await waitForRefresh().ConfigureAwait(true);
            token.ThrowIfCancellationRequested();
            // A displayed row identifies the selection; only the current vault owns
            // its credential. Refresh may have rotated or removed it while we waited.
            selected = Read(selected.Provider).SingleOrDefault(account => account.Identity.Id == selected.Identity.Id)
                ?? throw new InvalidDataException("The saved account was removed. Refresh the account list and select it again.");
            var paths = Paths(selected.Provider);
            if (selected.Provider == "codex")
            {
                var configuration = await (codexRpc ?? AppServerClient.ReadAsync)(executable, "config/read", token).ConfigureAwait(true);
                LoginIdentity.ValidateCodexPolicy(Get(configuration, "config"), selected.Identity.Organization);
            }
            CheckPolicy(selected.Provider, paths.Credential);
            token.ThrowIfCancellationRequested();
            var before = selected.Provider == "codex" ? GuardedFile.ReadIfPresent(paths.Credential) : GuardedFile.Read(paths.Credential); var profileBefore = paths.Profile is { } file ? GuardedFile.Read(file) : null;
            var departing = before is null ? null : ParseLogin(selected.Provider, before, profileBefore);
            if (selected.Provider == "codex" && departing?.Identity.Id == selected.Identity.Id)
            {
                // Selecting an already-active login must never restore an older
                // refresh token from the saved list or require closing idle clients.
                await VerifyAsync(departing, executable, token, codexRpc).ConfigureAwait(true);
                var active = Current(selected.Provider);
                if (active.Identity.Id != selected.Identity.Id) throw new IOException("The provider login changed during verification.");
                Save(active); return;
            }
            var processes = Process.GetProcessesByName(selected.Provider);
            try { if (processes.Any(x => !x.HasExited)) throw new InvalidOperationException("Close the provider's CLI and editor sessions before switching accounts."); }
            finally { foreach (var process in processes) process.Dispose(); }
            // Save the same snapshot used by compare-and-swap, not a second file read.
            if (departing is not null) Save(departing);
            var after = selected.Provider == "claude" ? Merge(before!, selected.Credential, "claudeAiOauth") : selected.Credential;
            var profileAfter = selected.Provider == "claude" ? Merge(profileBefore!, selected.Profile!, "oauthAccount") : null;
            var credentialWritten = false; var profileWritten = false;
            try
            {
                if (before is null) GuardedFile.CreateIfAbsent(paths.Credential, after);
                else GuardedFile.Replace(paths.Credential, before, after);
                credentialWritten = true;
                if (paths.Profile is { } profilePath) { GuardedFile.Replace(profilePath, profileBefore!, profileAfter!); profileWritten = true; }
                await VerifyAsync(selected, executable, token, codexRpc).ConfigureAwait(true);
                var current = Current(selected.Provider);
                if (current.Identity.Id != selected.Identity.Id) throw new IOException("The provider login changed during verification.");
                Save(current);
            }
            catch (Exception error) when (error is not OutOfMemoryException)
            {
                // Match Mac: after committing Codex auth, keep the new login even
                // when the probe fails. Codex may have renewed credentials remotely;
                // rolling back can discard the only usable refresh token.
                if (selected.Provider == "codex" && credentialWritten) throw new AccountSwitchCommittedException();
                // Restore only our exact writes; a newer external login is never overwritten.
                var credentialStillOurs = !credentialWritten || GuardedFile.Read(paths.Credential) == after;
                var profileStillOurs = paths.Profile is null || GuardedFile.Read(paths.Profile) == (profileWritten ? profileAfter : profileBefore);
                if (credentialStillOurs && profileStillOurs)
                {
                    if (profileWritten && paths.Profile is { } profilePath) GuardedFile.Replace(profilePath, profileAfter!, profileBefore!);
                    if (credentialWritten) GuardedFile.Replace(paths.Credential, after, before!);
                }
                throw;
            }
        }
        finally { Interlocked.Exchange(ref switching, 0); }
    }
    private static LoginIdentity Identity(string provider, string credential, string? profile) => provider == "codex" ? LoginIdentity.Codex(credential) : LoginIdentity.Claude(credential, profile ?? throw new InvalidDataException("Claude account profile is missing."));
    private static string Merge(string current, string selected, string key)
    {
        var root = JsonNode.Parse(current)!.AsObject(); root[key] = JsonNode.Parse(selected)![key]!.DeepClone(); return root.ToJsonString();
    }
    internal static (string Credential, string? Profile) Paths(string provider)
    {
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        if (provider == "codex") return (CodexHomeDirectory.CredentialPath(Environment.GetEnvironmentVariable("CODEX_HOME"), home), null);
        if (provider != "claude") throw new ArgumentException("Unknown account provider.", nameof(provider));
        var config = Environment.GetEnvironmentVariable("CLAUDE_CONFIG_DIR");
        return (Path.Combine(config ?? Path.Combine(home, ".claude"), ".credentials.json"), Path.Combine(config ?? home, ".claude.json"));
    }
    private static void CheckPolicy(string provider, string credential)
    {
        var variables = provider == "codex" ? new[] { "OPENAI_API_KEY", "CODEX_API_KEY" } : new[] { "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY" };
        if (variables.Any(x => !string.IsNullOrEmpty(Environment.GetEnvironmentVariable(x)))) throw new InvalidOperationException("This provider uses external authentication. Switch through its CLI.");
        if (provider == "codex")
        {
            var config = Path.Combine(Path.GetDirectoryName(credential)!, "config.toml");
            if (File.Exists(config) && File.ReadAllLines(config).Any(x => x.TrimStart().StartsWith("cli_auth_credentials_store", StringComparison.Ordinal) && !x.Contains("\"file\"", StringComparison.Ordinal) && !x.Contains("'file'", StringComparison.Ordinal)))
                throw new InvalidOperationException("This Codex login is managed by configuration. Switch through Codex.");
        }
    }
}
