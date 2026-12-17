using System.IO;
using System.Security.Cryptography;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using CodeRim.Core.Providers;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

namespace CodeRim.Windows.Views;

internal sealed partial class DashboardWindow
{
    private void AddOwnedConnection(string id)
    {
        if (id == "gemini")
        {
            body.Children.Add(Ui.Text(ConnectionPlan(id).Note, 12));
            body.Children.Add(Ui.Text("Google OAuth client ID", 12));
            AddSettingField("setting:gemini:ANTIGRAVITY_OAUTH_CLIENT_ID", id);
            body.Children.Add(Ui.Text("Google OAuth client secret", 12));
            AddSecretField("setting:gemini:ANTIGRAVITY_OAUTH_CLIENT_SECRET", id, "Save OAuth client secret");
            return;
        }
        var credentials = OwnedProviderAccess.CredentialKeys(id);
        ScriptDefinition? script = null;
        if ((credentials.Count != 0 || OwnedProviderAccess.HasLocalEndpoint(id))
            && ScriptProviders.TryGetOwnedDefinition(id, out script) && script.PrimaryCredential(credentials) is { } primary)
        {
            // The released form uses the plugin's order, titles and named keys.
            // GLM's former connection hint described an external login source.
            if (id == "glm") body.Children.Add(Ui.Text(ConnectionPlan(id).Note, 12));
            foreach (var field in script.Settings)
            {
                if (OwnedProviderAccess.IsConnectionSetting(field.Key)
                    && (field.Key == primary || !credentials.Contains(field.Key, StringComparer.Ordinal)))
                    AddScriptConnectionField(id, field);
            }
            if (id != "clinepass") AddEarlierScriptKey(id);
            return;
        }
        body.Children.Add(Ui.Text(ConnectionPlan(id).Note, 12));
        if (credentials.Count == 0 && !OwnedProviderAccess.HasLocalEndpoint(id)) return;
        if (credentials.Count != 0 && id != "clinepass") AddKeyLink(id);
        if (credentials.Count != 0)
        {
            var key = id switch
            {
                "moonshot" => "provider:moonshot:" + (MoonshotAuthentication.Region(ProviderConnections.EffectiveSetting(vault, id, "MOONSHOT_REGION")) ?? "international"),
                "minimax" => "provider:minimax:" + (MiniMaxAuthentication.Region(ProviderConnections.EffectiveSetting(vault, id, "MINIMAX_REGION")) ?? "global"),
                _ => "provider:" + id
            };
            if (id == "moonshot") body.Children.Add(Ui.Text(key.EndsWith(":china", StringComparison.Ordinal) ? "Moonshot China API key" : "Moonshot International API key"));
            if (id == "minimax") AddPendingMiniMaxKey(key);
            if (id == "ollama") AddOwnedOllamaKey(key);
            else AddSecretField(key, id, id == "copilot" ? "Save access token" : "Save API key");
        }
        var fields = NativeProviders.Settings(id).Select(x => (x.Key, Title: x.Label, Type: x.Key.Contains("SECRET", StringComparison.Ordinal) || x.Key.EndsWith("_TOKEN", StringComparison.Ordinal) ? "secure" : "text"));
        if (script is not null)
            fields = fields.Concat(script.Settings.Select(x => (x.Key, x.Title, x.Type)));
        foreach (var field in fields.DistinctBy(x => x.Key))
        {
            if (!OwnedProviderAccess.IsConnectionSetting(field.Key) || credentials.Contains(field.Key, StringComparer.Ordinal)) continue;
            string key = "setting:" + id + ":" + field.Key;
            if (field.Key is "MOONSHOT_REGION" or "MINIMAX_REGION")
            {
                var moonshot = id == "moonshot";
                var region = ProviderConnections.EffectiveSetting(vault, id, field.Key);
                var local = moonshot ? "International" : "Global";
                var selected = (moonshot ? MoonshotAuthentication.Region(region) == "china" : MiniMaxAuthentication.Region(region) == "cn")
                    ? "China" : local;
                body.Children.Add(SettingsUi.Picker("Region", new[] { local, "China" }, selected, value =>
                    SaveProviderSetting(id, key, value == "China" ? (moonshot ? "china" : "cn") : local.ToLowerInvariant(),
                        "Could not save the region.")));
                continue;
            }
            body.Children.Add(Ui.Text(field.Title, 12));
            if (field.Type == "secure") AddSecretField(key, id, "Save credential");
            else AddSettingField(key, id);
        }
    }

    private void AddPendingMiniMaxKey(string key)
    {
        const string legacy = "provider:minimax";
        const string marker = ProviderConnections.MiniMaxMarker;
        string? Region() => MiniMaxAuthentication.Region(ProviderConnections.EffectiveSetting(vault, "minimax", "MINIMAX_REGION"));
        try
        {
            if (vault.Version(legacy) is not { } version || vault.Version(key) is not null
                || vault.LoadVersioned(marker) is not { Value: ProviderConnections.MiniMaxPending } pending
                || Region() is not { } region || key != legacy + ":" + region) return;
            var name = region == "cn" ? "China" : "Global";
            var feedback = Ui.Text("An earlier MiniMax API key is saved. Confirm its region to use it.", 12);
            body.Children.Add(feedback);
            body.Children.Add(Ui.Button("Use earlier key for " + name, () =>
            {
                try
                {
                    if (!ProviderConnections.ConfirmMiniMaxRegion(vault, region, version, pending.Version))
                    {
                        feedback.Text = "The connection changed. Reopen MiniMax settings.";
                        return;
                    }
                    store.InvalidateAccount("minimax");
                    Navigate("minimax");
                    _ = store.RefreshProviderAsync("minimax");
                }
                catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or CryptographicException)
                { feedback.Text = "Could not confirm the key’s region."; }
            }));
        }
        catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or CryptographicException)
        { body.Children.Add(Ui.Text("Could not check the earlier MiniMax key.", 12)); }
    }

    private void AddEarlierScriptKey(string id)
    {
        var slot = "provider:" + id;
        var controls = new StackPanel();
        controls.Loaded += ReadEarlierKey;
        body.Children.Add(controls);

        async void ReadEarlierKey(object sender, RoutedEventArgs args)
        {
            controls.Loaded -= ReadEarlierKey;
            string? version;
            try { version = await Task.Run(() => vault.Version(slot)); }
            catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or CryptographicException)
            {
                controls.Children.Add(Ui.Text("Could not check the previously saved key.", 11));
                return;
            }
            if (version is null) return;
            controls.Children.Add(Ui.Text("An earlier migration saved a separate API key. It can be used when the named API key is empty.", 12));
            var feedback = Ui.Text("", 11);
            var remove = Ui.Button("Remove earlier API key", () => { });
            remove.HorizontalAlignment = HorizontalAlignment.Left;
            remove.Click += async (_, _) =>
            {
                if (!remove.IsEnabled) return;
                remove.IsEnabled = false;
                try
                {
                    if (!await Task.Run(() => vault.DeleteIfUnchanged(slot, version)))
                    {
                        feedback.Text = "The earlier key changed. Reopen this page to review it.";
                        return;
                    }
                }
                catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or CryptographicException)
                {
                    feedback.Text = "Could not remove the earlier key.";
                    remove.IsEnabled = true;
                    return;
                }
                controls.Children.Clear();
                controls.Visibility = Visibility.Collapsed;
                store.InvalidateAccount(id);
                _ = store.RefreshProviderAsync(id);
            };
            controls.Children.Add(remove);
            controls.Children.Add(feedback);
        }
    }

    private void AddOwnedOllamaKey(string key)
    {
        var draft = new PasswordBox { MaxLength = 32768, Padding = new Thickness(8), Margin = new Thickness(0, 6, 0, 8) };
        AutomationProperties.SetName(draft, "Ollama API key");
        var feedback = Ui.Text("", 11, "#B7B8BD");
        var save = Ui.Button("Save API key", () => { });
        var remove = Ui.Button("Remove saved value", () => { });
        bool hasSavedKey;
        try { hasSavedKey = vault.Version(key) is not null; }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or CryptographicException)
        {
            feedback.Text = "Could not read the saved key.";
            hasSavedKey = false;
        }
        void Update()
        {
            var label = hasSavedKey ? "Replace API key" : "Save API key";
            save.Content = label;
            AutomationProperties.SetName(save, label);
            save.IsEnabled = !string.IsNullOrWhiteSpace(draft.Password);
            remove.IsEnabled = hasSavedKey;
        }
        void Commit(bool delete)
        {
            if (!delete && string.IsNullOrWhiteSpace(draft.Password)) return;
            try
            {
                if (delete) vault.Delete(key);
                else vault.Save(key, draft.Password.Trim());
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or CryptographicException)
            {
                feedback.Text = delete ? "Could not remove the saved key." : "Could not save the key.";
                return;
            }
            hasSavedKey = !delete;
            draft.Clear();
            Update();
            feedback.Text = delete ? "Removed." : "Saved.";
            store.InvalidateAccount("ollama");
            _ = store.RefreshProviderAsync("ollama");
        }
        AutomationProperties.SetAutomationId(draft, "ollama.key");
        AutomationProperties.SetAutomationId(save, "ollama.save");
        AutomationProperties.SetAutomationId(remove, "ollama.remove");
        AutomationProperties.SetAutomationId(feedback, "ollama.feedback");
        save.Click += (_, _) => Commit(false);
        remove.Click += (_, _) => Commit(true);
        draft.PasswordChanged += (_, _) => Update();
        draft.KeyDown += (_, e) => { if (e.Key == Key.Return) { e.Handled = true; Commit(false); } };
        Update();
        foreach (var element in new UIElement[] { draft, save, remove, feedback }) body.Children.Add(element);
    }
}
