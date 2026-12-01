using System.IO;
using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using Button = System.Windows.Controls.Button;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

namespace CodeRim.Windows.Views;

internal static partial class NativeSmoke
{
    private static string FixtureVaultEntryPath(string slot) => Path.Combine(CompanionFile.DataDirectory, "vault",
        Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(slot))) + ".bin");

    // Invoked in a separate native QA process. All requests run through injected
    // handlers and the real Windows vault is confined to its new fixture directory.
    internal static async Task<string> OwnedAccountsAsync()
    {
        if (!OwnedProviderAccess.Enabled) throw new InvalidOperationException("Requires a migration build.");
        string root = Path.Combine(Path.GetTempPath(), "CodeRim-Owned-Account-Fixture-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        Environment.SetEnvironmentVariable("CODERIM_DATA_DIR", root);
        var keys = ProviderCatalog.All.SelectMany(p => p.EnvironmentKeys.Concat(OwnedProviderAccess.CredentialKeys(p.Id)))
            .Concat(["GH_TOKEN", "GITHUB_TOKEN", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "GH_CONFIG_DIR", "AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"]);
        foreach (var key in keys.Distinct(StringComparer.Ordinal)) Environment.SetEnvironmentVariable(key, null);
        foreach (var key in new[] { "CODEX_HOME", "CLAUDE_CONFIG_DIR", "GH_CONFIG_DIR", "AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE" })
            Environment.SetEnvironmentVariable(key, Path.Combine(root, "unread-foreign-" + key));
        try
        {
            var vault = new CredentialVault();
            var settings = new AppSettingsStore().Current;
            // Historical entries have no trustworthy sign-in origin. Preserve the label and bytes.
            var historical = """[{"Identity":{"Id":"old","Email":"old@example.invalid"},"Credential":"unused-fixture"}]""";
            vault.Save("accounts:codex", historical);
            var savedAccounts = new SavedAccounts(vault);
            if (savedAccounts.Read("codex").Count != 0 || savedAccounts.SelectedForCodeRim("codex") is not null
                || !savedAccounts.PreviousAccountLabels("codex").SequenceEqual(["old@example.invalid"])
                || vault.Load("accounts:codex") != historical)
                throw new InvalidDataException("Historical account provenance was lost.");
            Environment.SetEnvironmentVariable("GH_TOKEN", "unrelated-ci-fixture");
            Environment.SetEnvironmentVariable("ANTIGRAVITY_OAUTH_CREDENTIALS_JSON", "unrelated-cli-fixture");
            var requests = new List<string>();
            const string sample = "gho_synthetic_owned_fixture";
            string expectedCrof = "fixture-primary";
            var scopedOpenRouterRequests = new List<string>();
            Task<HttpResponseMessage> Reply(HttpRequestMessage request)
            {
                var endpoint = request.RequestUri?.AbsoluteUri ?? "";
                requests.Add(endpoint);
                if (request.RequestUri is { } uri && request.Method == HttpMethod.Get &&
                    ((uri.Host == "fixture.example.invalid" && uri.AbsolutePath is "/api/v1/credits" or "/api/v1/key"
                        && request.Headers.Authorization?.Parameter == "fixture-openrouter-primary")
                    || (uri.Host == "openrouter.ai" && uri.AbsolutePath == "/api/v1/activity"
                        && request.Headers.Authorization?.Parameter == "fixture-openrouter-management")))
                {
                    scopedOpenRouterRequests.Add(uri.AbsolutePath);
                    if (uri.AbsolutePath == "/api/v1/activity")
                        Environment.SetEnvironmentVariable("OPENROUTER_MANAGEMENT_API_KEY",
                            scopedOpenRouterRequests.Count(path => path == uri.AbsolutePath) == 1 ? "fixture-intermediate-owner" : "fixture-openrouter-management");
                    string data = uri.AbsolutePath switch
                    {
                        "/api/v1/credits" => """{"data":{"total_credits":80,"total_usage":5}}""",
                        "/api/v1/key" => """{"data":{"limit":50,"usage":5}}""",
                        _ => """{"data":[]}"""
                    };
                    return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(data) });
                }
                string json = endpoint switch
                {
                    "https://github.com/login/device/code" => """{"device_code":"fixture-device","user_code":"TEST-CODE","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}""",
                    "https://github.com/login/oauth/access_token" => """{"access_token":"gho_synthetic_owned_fixture"}""",
                    "https://api.github.com/copilot_internal/user" when request.Headers.Authorization?.Parameter == sample => """{"quota_snapshots":{"chat":{"remaining":300,"entitlement":400}}}""",
                    "https://api.deepseek.com/user/balance" when request.Headers.Authorization?.Parameter == "synthetic-api-key" => """{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"3","granted_balance":"0","topped_up_balance":"3"}]}""",
                    "https://api.venice.ai/api/v1/billing/balance" when request.Method == HttpMethod.Get &&
                        request.Headers.Authorization?.Parameter == "synthetic-venice-key" =>
                        """{"canConsume":true,"balances":{"diem":2.625},"diemEpochAllocation":8}""",
                    "https://api.synthetic.new/v2/quotas" when request.Method == HttpMethod.Get &&
                        request.Headers.Authorization?.Parameter == "fixture-quota-key" =>
                        """{"plan":"Fixture","weeklyTokenLimit":{"percentUsed":0.25,"windowDays":7,"resetsAt":1780000000.125}}""",
                    "https://crof.ai/usage_api/" when request.Method == HttpMethod.Get && request.Headers.Authorization?.Parameter == expectedCrof =>
                        """{"credits":45}""",
                    "https://api.cline.bot/api/v1/users/me/plan/usage-limits" when request.Method == HttpMethod.Get &&
                        request.Headers.Authorization?.Parameter == "fixture-clinepass-key" =>
                        """{"success":true,"data":{"limits":[{"type":"five_hour","percentUsed":34.125,"resetsAt":"2030-06-05T18:24:36.125Z"}]}}""",
                    _ => throw new InvalidOperationException("Unexpected fixture transport.")
                };
                return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(json) });
            }
            using var connections = new ProviderConnections(vault, new NativeProviders(new FactoryFixtureHandler(Reply)),
                new HttpProviders(new FactoryFixtureHandler(Reply)), _ => throw new InvalidOperationException("External reader invoked."),
                new ScriptProviders(new FactoryFixtureHandler(Reply)), _ => throw new InvalidOperationException("External CLI invoked."),
                (_, _, _) => throw new InvalidOperationException("External CLI invoked."),
                _ => throw new InvalidOperationException("External account invoked."), _ => throw new InvalidOperationException("External summary invoked."));
            foreach (var provider in ProviderCatalog.All)
            {
                _ = connections.Scope(provider.Id);
                _ = connections.CanCache(provider.Id);
                _ = connections.ReadAccountSummary(provider.Id);
                if (provider.Id == "claude" || OwnedProviderAccess.HasLocalEndpoint(provider.Id)) continue;
                var empty = await connections.FetchAsync(provider.Id, settings, CancellationToken.None);
                if (empty.State is not (ReadingState.NeedsAuth or ReadingState.Unsupported))
                    throw new InvalidDataException("Wrong unconnected state for " + provider.Id);
            }
            if (requests.Count != 0) throw new InvalidOperationException("An unconnected provider sent a request.");
            using var client = new HttpClient(new FactoryFixtureHandler(Reply));
            string? shown = null;
            var signed = await GitHubDeviceFlow.RunAsync(client, _ => { }, uri => shown = uri.AbsoluteUri, _ => { },
                value => vault.Save("provider:copilot", value), CancellationToken.None, (_, _) => Task.CompletedTask);
            if (!signed.SignedIn || shown != "https://github.com/login/device" || vault.Load("provider:copilot") != sample)
                throw new InvalidDataException("The official device response was not linked to the fixture vault.");
            if (new CredentialVault().Load("provider:copilot") != sample)
                throw new InvalidDataException("The device authorization could not be reopened from the synthetic CodeRim vault.");
            var a = connections.Scope("copilot");
            var usage = await connections.FetchAsync("copilot", settings, CancellationToken.None);
            if (a is null || usage.State != ReadingState.Ready) throw new InvalidDataException("Unable to read the fixture's linked GitHub account.");
            vault.Delete("provider:copilot");
            if (connections.Scope("copilot") is not null || (await connections.FetchAsync("copilot", settings, CancellationToken.None)).State != ReadingState.NeedsAuth)
                throw new InvalidDataException("A removed account fell back to another source.");
            vault.Save("provider:deepseek", "synthetic-api-key");
            var balance = await connections.FetchAsync("deepseek", settings, CancellationToken.None);
            if (balance.State != ReadingState.Ready || requests.Count != 4) throw new InvalidDataException("Explicit API key did not reach the fixed provider endpoint.");
            const string veniceSlot = "setting:venice:VENICE_API_KEY";
            vault.Save(veniceSlot, "synthetic-venice-key");
            var venice = await connections.FetchAsync("venice", settings, CancellationToken.None);
            var selected = venice.Windows.SingleOrDefault();
            if (connections.Scope("venice") is null || venice.State != ReadingState.Ready || venice.Account?.Source != "api" ||
                selected?.Id != "primary" || selected.UsedPercent != 67.1875 || selected.DisplayValue != "DIEM 2.63 / 8.00 epoch allocation" ||
                requests.Count != 5)
                throw new InvalidDataException("The official Venice balance did not reach the provider window.");
            vault.Delete(veniceSlot);
            var disconnected = await connections.FetchAsync("venice", settings, CancellationToken.None);
            if (disconnected.State != ReadingState.NeedsAuth || connections.Scope("venice") is not null || requests.Count != 5)
                throw new InvalidDataException("A removed Venice key still reached the fixture endpoint.");
            const string quotaSlot = "setting:synthetic:SYNTHETIC_API_KEY";
            vault.Save(quotaSlot, "fixture-quota-key");
            var quota = await connections.FetchAsync("synthetic", settings, CancellationToken.None);
            var weekly = quota.Windows.SingleOrDefault();
            if (connections.Scope("synthetic") is null || quota.State != ReadingState.Ready || quota.Account?.Source != "api" ||
                quota.Plan != "Fixture" || weekly?.Id != "secondary" || weekly.UsedPercent != 25 || weekly.DurationMinutes != 10080 ||
                weekly.ResetsAt?.ToUnixTimeMilliseconds() != 1780000000125 || requests.Count != 6)
                throw new InvalidDataException("The official Synthetic quota did not reach the weekly provider window.");
            vault.Delete(quotaSlot);
            if ((await connections.FetchAsync("synthetic", settings, CancellationToken.None)).State != ReadingState.NeedsAuth ||
                connections.Scope("synthetic") is not null || requests.Count != 6)
                throw new InvalidDataException("A removed Synthetic key still reached the fixture endpoint.");
            const string clineSlot = "setting:clinepass:CLINE_API_KEY";
            vault.Save(clineSlot, "fixture-clinepass-key");
            var cline = await connections.FetchAsync("clinepass", settings, CancellationToken.None);
            var limit = cline.Windows.SingleOrDefault();
            if (connections.Scope("clinepass") is null || cline.State != ReadingState.Ready || cline.Plan != "API key"
                || cline.Account?.Source != "api" || limit?.Id != "primary" || limit.UsedPercent != 34.125 || limit.DurationMinutes != 300
                || limit.ResetsAt != new DateTimeOffset(2030, 6, 5, 18, 24, 36, 125, TimeSpan.Zero) || requests.Count != 7)
                throw new InvalidDataException("The saved ClinePass key did not produce its five-hour limit.");
            vault.Delete(clineSlot);
            if ((await connections.FetchAsync("clinepass", settings, CancellationToken.None)).State != ReadingState.NeedsAuth ||
                connections.Scope("clinepass") is not null || requests.Count != 7)
                throw new InvalidDataException("A removed ClinePass key still reached the fixture endpoint.");
            vault.Save("setting:crof:CROF_API_KEY", "　 ");
            Environment.SetEnvironmentVariable("CROF_API_KEY", "  fixture-primary  ");
            Environment.SetEnvironmentVariable("CROFAI_API_KEY", "  fixture-alias  ");
            string? primaryScope = connections.Scope("crof");
            var earlierAlias = FixtureVaultEntryPath("setting:crof:CROFAI_API_KEY");
            using (var oversized = new FileStream(earlierAlias, FileMode.CreateNew, FileAccess.Write))
                oversized.SetLength(AtomicCredentialFiles.MaximumBytes + 1L);
            var primaryResult = await connections.FetchForStoreAsync("crof", settings, primaryScope, CancellationToken.None);
            if (primaryResult.SourceChanged || connections.Scope("crof") != primaryScope ||
                new FileInfo(earlierAlias).Length != AtomicCredentialFiles.MaximumBytes + 1L)
                throw new InvalidDataException("An unreadable unused alias changed the Crof owner or its stored file.");
            File.Delete(earlierAlias);
            expectedCrof = "fixture-alias";
            Environment.SetEnvironmentVariable("CROF_API_KEY", null);
            string? aliasScope = connections.Scope("crof");
            var aliasReading = await connections.FetchAsync("crof", settings, CancellationToken.None);
            if (primaryScope is null || aliasScope is null || primaryScope == aliasScope || primaryResult.Reading.State != ReadingState.Ready
                || aliasReading.State != ReadingState.Ready || requests.Count != 9)
                throw new InvalidDataException("Crof did not select the primary key and then its explicit alias after removal.");

            var damagedManager = FixtureVaultEntryPath("setting:openrouter:OPENROUTER_MANAGEMENT_API_KEY");
            using (var oversized = new FileStream(damagedManager, FileMode.CreateNew, FileAccess.Write))
                oversized.SetLength(AtomicCredentialFiles.MaximumBytes + 1L);
            var noKey = await connections.FetchForStoreAsync("openrouter", settings, null, CancellationToken.None);
            if (noKey.Reading.State != ReadingState.NeedsAuth || noKey.SourceChanged || requests.Count != 9)
                throw new InvalidDataException("Disconnected OpenRouter attempted to use its unreadable management setting.");
            Environment.SetEnvironmentVariable("OPENROUTER_API_KEY", "fixture-openrouter-primary");
            var unreadable = await connections.FetchAsync("openrouter", settings, CancellationToken.None);
            if (unreadable.State != ReadingState.Error || requests.Count != 9 ||
                new FileInfo(damagedManager).Length != AtomicCredentialFiles.MaximumBytes + 1L)
                throw new InvalidDataException("A configured unreadable management setting was silently replaced.");
            File.Delete(damagedManager);
            vault.Save("setting:openrouter:OPENROUTER_API_URL", "https://fixture.example.invalid/api/v1");
            Environment.SetEnvironmentVariable("OPENROUTER_MANAGEMENT_API_KEY", "  fixture-openrouter-management  ");
            var openRouter = await connections.FetchAsync("openrouter", settings, CancellationToken.None);
            if (openRouter.Windows.Count == 0 || scopedOpenRouterRequests.Count(path => path == "/api/v1/credits") != 1
                || scopedOpenRouterRequests.Count(path => path == "/api/v1/key") != 1 || scopedOpenRouterRequests.Count(path => path == "/api/v1/activity") != 2
                || requests.Count != 13)
                throw new InvalidDataException("OpenRouter did not preserve its primary and dedicated management request scopes.");
            string? startingScope = connections.Scope("openrouter");
            Environment.SetEnvironmentVariable("OPENROUTER_MANAGEMENT_API_KEY", "fixture-other-owner");
            var stale = await connections.FetchForStoreAsync("openrouter", settings, startingScope, CancellationToken.None);
            if (startingScope is null || !stale.SourceChanged || requests.Count != 13)
                throw new InvalidDataException("A request with a stale store owner reached the transport.");
            return JsonSerializer.Serialize(new { providers = ProviderCatalog.All.Count,
                historicalLabelPreserved = true, missingSentRequests = 0, officialDevice = signed.SignedIn, vaultRestored = true, apiKey = true, veniceBalance = selected.DisplayValue, veniceDisconnected = true, syntheticWeeklyPercent = weekly.UsedPercent, syntheticDisconnected = true, clinePassFiveHourPercent = limit.UsedPercent, clinePassDisconnected = true, crofPrimaryAndAlias = true, staleStoreScopeRejected = stale.SourceChanged, scopedManagementRequests = scopedOpenRouterRequests.Count(path => path == "/api/v1/activity"), httpRequests = requests.Count });
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    private static readonly string[] ReleasedScriptFormProviders = [
        "clawrouter", "clinepass", "crof", "deepgram", "glm", "openai", "openrouter", "poe", "sub2api", "synthetic", "venice", "xai"
    ];

    // The packaged smoke opens the production Settings page within its synthetic application profile.
    private static async Task OwnedConnectionViewsRegression(DashboardWindow dashboard, CredentialVault vault, string directory, string[] inspected)
    {
        foreach (var id in inspected)
        {
            dashboard.Navigate(id); await Idle();
            Require(Descendants<TextBlock>(dashboard).Any(text => text.Text == ProviderCatalog.Find(id)!.Name)
                && Descendants<Button>(dashboard).Any(button => AutomationProperties.GetAutomationId(button) == "provider.refresh"),
                "The provider Settings page did not open for " + id + ".");
            Require(!Descendants<Button>(dashboard).Any(button => button.Content is string title &&
                    (title.Contains("Import", StringComparison.OrdinalIgnoreCase) || title.Contains("browser profile", StringComparison.OrdinalIgnoreCase))),
                "An external credential action appeared in " + id + " Settings.");
        }
        const string clineSlot = "setting:clinepass:CLINE_API_KEY";
        vault.Save(clineSlot, "fixture-published-cline-key");
        dashboard.Navigate("clinepass"); await Idle();
        var clineKey = Descendants<PasswordBox>(dashboard).Single(field => AutomationProperties.GetName(field) == "Save credential");
        var clineSave = Descendants<Button>(dashboard).Single(button => Equals(button.Content, "Save credential"));
        Require(Descendants<TextBlock>(dashboard).Any(text => text.Text == "API key · CLINE_API_KEY"),
            "ClinePass Settings did not display the published credential label.");
        clineKey.Password = "fixture-replacement-cline-key";
        Click(clineSave);
        Require(new CredentialVault().Load(clineSlot) == "fixture-replacement-cline-key" && vault.Load("provider:clinepass") is null,
            "The ClinePass Settings replacement was not visible in the published slot.");
        dashboard.Navigate("general"); await Idle(); dashboard.Navigate("clinepass"); await Idle();
        Click(Descendants<Button>(dashboard).Single(button => Equals(button.Content, "Remove saved value")));
        Require(new CredentialVault().Load(clineSlot) is null, "The published ClinePass key survived removal in Settings.");
        await CheckEarlierVeniceKey(dashboard, vault);
        var publishedFields = new Dictionary<string, string[]>();
        foreach (string id in ReleasedScriptFormProviders)
        {
            dashboard.Navigate(id); await Idle();
            var form = Descendants<FrameworkElement>(dashboard).SingleOrDefault(control => AutomationProperties.GetAutomationId(control) == "provider.connection")
                ?? throw new InvalidDataException("The enabled " + id + " connection form did not open.");
            var fields = ScriptProviders.Catalog[id].Settings;
            string[] expected = fields.Select(field => field.Title + " · " + field.Key).ToArray();
            var shown = Descendants<TextBlock>(form).Select(text => text.Text).Where(text => expected.Contains(text, StringComparer.Ordinal)).ToArray();
            Require(shown.SequenceEqual(expected) && Descendants<PasswordBox>(form).Count() == fields.Count(field => field.Type == "secure"),
                "The released settings labels, order or secure editors differed for " + id);
            publishedFields[id] = shown;
        }
        dashboard.Navigate("ollama"); await Idle();
        T Control<T>(string id) where T : UIElement =>
            Descendants<T>(dashboard).SingleOrDefault(control => AutomationProperties.GetAutomationId(control) == "ollama." + id)
            ?? throw new InvalidDataException("Missing Ollama Settings control: " + id);
        var draft = Control<PasswordBox>("key");
        var save = Control<Button>("save");
        var remove = Control<Button>("remove");
        var feedback = Control<TextBlock>("feedback");
        const string slot = "provider:ollama";
        static void Click(Button button) => button.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
        async Task Reopen(bool saved)
        {
            var priorDraft = draft;
            dashboard.Navigate("providers"); await Idle();
            dashboard.Navigate("ollama"); await Idle();
            draft = Control<PasswordBox>("key");
            save = Control<Button>("save");
            remove = Control<Button>("remove");
            feedback = Control<TextBlock>("feedback");
            Require(!ReferenceEquals(draft, priorDraft) && draft.Password.Length == 0 && !save.IsEnabled
                && Equals(save.Content, saved ? "Replace API key" : "Save API key")
                && remove.IsEnabled == saved && feedback.Text.Length == 0,
                "Reopened Ollama Settings does not match the persisted key state.");
        }
        Require(vault.Load(slot) is null && !save.IsEnabled && !remove.IsEnabled, "Unexpected initial key controls.");
        draft.Password = " synthetic-key-one "; Click(save);
        Require(vault.Load(slot) == "synthetic-key-one" && !save.IsEnabled && remove.IsEnabled
            && Equals(save.Content, "Replace API key") && feedback.Text == "Saved.", "Saved key and displayed state disagree.");
        draft.Password = " 	  ";
        Click(save);
        Require(!save.IsEnabled && vault.Load(slot) == "synthetic-key-one", "A whitespace replacement changed the key.");
        draft.Password = "unsaved-synthetic-replacement";
        await Reopen(saved: true);
        Require(new CredentialVault().Load(slot) == "synthetic-key-one", "Leaving an unsaved replacement changed the key.");
        draft.Password = "synthetic-key-two";
        var prior = vault.Version(slot);
        var entry = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(slot))) + ".bin";
        var encrypted = Path.Combine(CompanionFile.DataDirectory, "vault", entry);
        using (File.Open(encrypted, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            Click(save);
            Require(draft.Password == "synthetic-key-two" && feedback.Text == "Could not save the key." && vault.Version(slot) == prior,
                "A rejected replacement changed the draft, key or success feedback.");
            Click(remove);
            Require(feedback.Text == "Could not remove the saved key." && remove.IsEnabled && vault.Version(slot) == prior,
                "A rejected removal hid the saved key.");
        }
        Click(save);
        Require(new CredentialVault().Load(slot) == "synthetic-key-two" && feedback.Text == "Saved.", "Key replacement did not persist.");
        await Reopen(saved: true);
        Click(remove);
        Require(new CredentialVault().Load(slot) is null && !remove.IsEnabled && Equals(save.Content, "Save API key")
            && feedback.Text == "Removed.", "Key removal did not persist.");
        await Reopen(saved: false);
        File.WriteAllText(Path.Combine(directory, "windows-owned-connection-settings.json"), JsonSerializer.Serialize(new
        {
            openRouterFields = publishedFields["openrouter"], publishedScriptFields = publishedFields,
            clinePassReleasedKeyReplacedAndRemoved = true, independentVeniceKeys = true, blankRejected = true, previousKeyPreserved = true, failedReplacementPreservesDraft = true,
            failedRemovalPreservesState = true, replacedKeyReopened = true, removedKeyReopened = true,
            abandonedDraftPreservedKey = true, savedSettingsReopened = true, removedSettingsReopened = true
        }));
    }
    private static async Task CheckEarlierVeniceKey(DashboardWindow dashboard, CredentialVault vault)
    {
        const string named = "setting:venice:VENICE_API_KEY", earlier = "provider:venice";
        vault.Save(named, "fixture-released-key");
        vault.Save(earlier, "fixture-earlier-key");
        dashboard.Navigate("venice"); await Idle();
        bool HasEarlierButton() => Descendants<Button>(dashboard).Any(button => Equals(button.Content, "Remove earlier API key"));
        await Until(HasEarlierButton, "The previously saved Venice key was not displayed.");
        Require(Find("Remove earlier API key").HorizontalAlignment == HorizontalAlignment.Left, "The earlier key action did not retain the connection button alignment.");
        Button Find(string title) => Descendants<Button>(dashboard).Single(button => Equals(button.Content, title));
        void Press(string title) => Find(title).RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
        var field = Descendants<PasswordBox>(dashboard).Single(box => AutomationProperties.GetName(box) == "Save credential");
        field.Password = "fixture-current-key";
        Press("Save credential");
        Require(vault.Load(named) == "fixture-current-key" && vault.Load(earlier) == "fixture-earlier-key",
            "The named Venice key and the earlier migration key were not saved independently.");
        Press("Remove saved value");
        Require(vault.Load(named) is null && vault.Load(earlier) == "fixture-earlier-key",
            "Removing the published Venice key changed the earlier migration key.");
        vault.Save(named, "fixture-keep-key");
        field.Password = "fixture-unsaved-draft";
        // The old selection cannot remove a key replaced by another writer.
        new CredentialVault().Save(earlier, "fixture-raced-key");
        Press("Remove earlier API key");
        await Until(() => Descendants<TextBlock>(dashboard).Any(text => text.Text == "The earlier key changed. Reopen this page to review it."),
            "Removal did not report the replacement of the selected Venice key.");
        Require(vault.Load(earlier) == "fixture-raced-key" && !Find("Remove earlier API key").IsEnabled
            && field.Password == "fixture-unsaved-draft", "A stale removal changed a key or the current draft.");
        dashboard.Navigate("general"); await Idle(); dashboard.Navigate("venice"); await Idle();
        await Until(HasEarlierButton, "The replacement Venice key was not displayed after reopening.");
        field = Descendants<PasswordBox>(dashboard).Single(box => AutomationProperties.GetName(box) == "Save credential");
        field.Password = "fixture-unsaved-draft";
        string earlierPath = FixtureVaultEntryPath(earlier);
        using (File.Open(earlierPath, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            Press("Remove earlier API key");
            await Until(() => Descendants<TextBlock>(dashboard).Any(text => text.Text == "Could not remove the earlier key."),
                "A locked earlier key did not report the deletion failure.");
            Require(vault.Load(earlier) == "fixture-raced-key" && Find("Remove earlier API key").IsEnabled,
                "Failed removal lost the earlier Venice key.");
        }
        Press("Remove earlier API key");
        await Until(() => !HasEarlierButton(), "The removed Venice key stayed on the Settings page.");
        Require(new CredentialVault().Load(earlier) is null && vault.Load(named) == "fixture-keep-key" &&
            !Descendants<Button>(dashboard).Any(button => Equals(button.Content, "Remove earlier API key"))
            && ReferenceEquals(field, Descendants<PasswordBox>(dashboard).Single(box => AutomationProperties.GetName(box) == "Save credential"))
            && field.Password == "fixture-unsaved-draft",
            "Removing the earlier key changed the published slot or left a stale removal control.");
        vault.Delete(named);
        // An oversized earlier entry must not prevent a user from repairing the named key.
        dashboard.Navigate("general"); await Idle();
        var damaged = earlierPath;
        try
        {
            using (var oversized = new FileStream(damaged, FileMode.CreateNew, FileAccess.Write))
                oversized.SetLength(AtomicCredentialFiles.MaximumBytes + 1L);
            dashboard.Navigate("venice"); await Idle();
            await Until(() => Descendants<TextBlock>(dashboard).Any(text => text.Text == "Could not check the previously saved key."),
                "Settings did not report the oversized earlier key.");
            Require(Descendants<PasswordBox>(dashboard).Any(box => AutomationProperties.GetName(box) == "Save credential")
                && new FileInfo(damaged).Length == AtomicCredentialFiles.MaximumBytes + 1L, "An oversized earlier entry hid the released key editor.");
        }
        finally { File.Delete(damaged); }
    }

}
