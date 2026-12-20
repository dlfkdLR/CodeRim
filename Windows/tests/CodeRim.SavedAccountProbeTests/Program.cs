using System.Text;
using System.Text.Json;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

if (args.Contains("--require-owned", StringComparer.Ordinal) && !OwnedProviderAccess.Enabled)
    throw new InvalidOperationException("The saved-account probe requires the Rust-linked build.");
var root = Path.Combine(AppContext.BaseDirectory, "coderim-saved-probe-" + Guid.NewGuid().ToString("N"));
Directory.CreateDirectory(root);
var previous = Environment.GetEnvironmentVariable("CODERIM_DATA_DIR");
Environment.SetEnvironmentVariable("CODERIM_DATA_DIR", root);
try
{
    foreach (var fails in new[] { false, true })
        foreach (var mutation in new[] { "unchanged", "remove", "sign-in" })
            await SuspendedProbe(fails, mutation);
    CompareExchangeRejectsAWriteAfterSnapshot();
    foreach (var renewed in new[] { false, true })
    {
        await InvalidResponse("""{"rateLimits":{"limitName":"\ud800"}}""", renewed);
        await InvalidResponse("""{"rateLimitsByLimitId":{"\udfff":{}}}""", renewed);
    }
    if (OwnedProviderAccess.Enabled)
    {
        await InterruptedRemoval();
        StaleSelection();
        SelectionChangedDuringRemoval();
        foreach (var failRead in new[] { false, true }) FailedSelectionCleanup(failRead);
        foreach (var remove in new[] { false, true }) RenewalAfterOtherEdit(remove);
        RenewalRetryIsBounded();
        foreach (var remove in new[] { false, true })
            foreach (var selectOther in new[] { false, true })
                await ConcurrentRenewal(remove, selectOther);
    }
    Console.WriteLine(OwnedProviderAccess.Enabled
        ? "Saved-account probe checks passed (23 scenarios)."
        : "Saved-account probe checks passed (11 scenarios).");
}
finally
{
    Environment.SetEnvironmentVariable("CODERIM_DATA_DIR", previous);
    Directory.Delete(root, recursive: true);
}

static async Task InvalidResponse(string json, bool renewed)
{
    var original = Login("1"); var replacement = Login("2");
    using var payload = JsonDocument.Parse(json);
    string? home = null;
    try
    {
        await SavedAccountLimitReader.ReadAsync(original, "synthetic-never-launched", (_, _, environment, _) =>
        {
            home = environment["CODEX_HOME"]!;
            if (renewed) File.WriteAllText(Path.Combine(home, "auth.json"), replacement.Credential);
            return Task.FromResult(payload.RootElement);
        });
        throw new InvalidOperationException("Malformed account limits were accepted.");
    }
    catch (InvalidDataException error) when (!renewed && error.InnerException is InvalidOperationException) { }
    catch (SavedAccountReadException error) when (renewed && error.InnerException is InvalidDataException)
    {
        Check(error.RotatedCredential == replacement.Credential, "malformed limits lost the renewed login");
    }
    Check(home is not null && !Directory.Exists(home), "malformed limits left the private home behind");
}

static async Task SuspendedProbe(bool fails, string mutation)
{
    var vault = new CredentialVault(); var oldPaneAccounts = new SavedAccounts(vault);
    var original = Login("1"); var renewed = Login("2"); var newer = Login("3");
    Save(vault, original);
    var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    var resume = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    var captured = oldPaneAccounts.Read("codex").Single();
    var read = SavedAccountLimitReader.ReadAsync(captured, "synthetic-never-launched", async (_, _, environment, _) =>
    {
        File.WriteAllText(Path.Combine(environment["CODEX_HOME"]!, "auth.json"), renewed.Credential);
        entered.SetResult();
        await resume.Task;
        if (fails) throw new IOException("Synthetic failed read after renewal.");
        return JsonSerializer.SerializeToElement(new { rateLimits = new { } });
    });
    await entered.Task.WaitAsync(TimeSpan.FromSeconds(5));
    // Closing a pane leaves its read alive; reopening creates an independent
    // SavedAccounts object, so its local busy state does not block this mutation.
    var reopenedPaneAccounts = new SavedAccounts(vault);
    if (mutation == "remove")
    {
        if (OwnedProviderAccess.Enabled) reopenedPaneAccounts.SelectForCodeRim(original);
        reopenedPaneAccounts.Remove("codex", original.Identity.Id);
        Check(vault.Load("selected-account:codex") is null, "removal kept the selected account");
    }
    if (mutation == "sign-in") Save(vault, newer);
    resume.SetResult();
    string? rotated;
    try { rotated = (await read).RotatedCredential; Check(!fails, "rotated failure was swallowed"); }
    catch (SavedAccountReadException error) { rotated = error.RotatedCredential; Check(fails, "unexpected probe failure"); }
    Check(rotated == renewed.Credential, "the probe lost its rotated credential");
    var stored = oldPaneAccounts.StoreRotated(captured, rotated!);
    Check(stored == (mutation == "unchanged"), "stale rotation was accepted or unchanged rotation was lost");
    var saved = reopenedPaneAccounts.Read("codex").SingleOrDefault();
    Check(saved?.Credential == (mutation == "remove" ? null : mutation == "sign-in" ? newer.Credential : renewed.Credential),
        "a suspended probe overwrote newer state or restored a removed account");
}

static void CompareExchangeRejectsAWriteAfterSnapshot()
{
    var vault = new CredentialVault(); var accounts = new SavedAccounts(vault);
    var original = Login("1"); var renewed = Login("2"); var newer = Login("3");
    Save(vault, original);
    vault.BeforeCompareExchange = () => Save(vault, newer);
    Check(!accounts.StoreRotated(original, renewed.Credential), "a late write bypassed CAS");
    Check(accounts.Read("codex").Single().Credential == newer.Credential, "CAS lost the newer login");
}

static async Task InterruptedRemoval()
{
    const string marker = "selected-account:codex";
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1"); var replacement = Login("2");
    var other = Login("3", "other-subject");
    string? replaced = null;
    async Task Add(SavedLogin account)
    {
        replaced = null;
        IsolatedAccountSignIn.Result = account;
        try { await accounts.AddAsync("codex", "synthetic-never-launched", default, id => replaced = id); }
        finally { IsolatedAccountSignIn.Result = null; }
    }

    // Only the selected ID survives an interrupted removal.
    vault.Save(marker, first.Identity.Id);
    await Add(first);
    Check(replaced is null && vault.Load(marker) is null && new SavedAccounts(vault).SelectedForCodeRim("codex") is null,
        "re-adding a missing account silently restored an old selection");
    accounts.SelectForCodeRim(first);
    var selected = vault.LoadVersioned(marker);
    await Add(replacement);
    Check(replaced == first.Identity.Id && vault.LoadVersioned(marker) == selected &&
        accounts.SelectedForCodeRim("codex") == replacement, "same-ID sign-in lost its selection");
    await Add(other);
    Check(replaced is null && vault.LoadVersioned(marker) == selected && accounts.Read("codex").SequenceEqual(new[] { replacement, other }),
        "adding another account replaced the selected login");

    accounts.Remove("codex", other.Identity.Id);
    vault.Save(marker, other.Identity.Id);
    vault.BeforeCompareExchange = () => vault.Save(marker, first.Identity.Id);
    try { await Add(other); throw new InvalidOperationException("unexpected admission after selection changed"); }
    catch (SavedAccountConflictException) { }
    finally { vault.BeforeCompareExchange = null; }
    Check(accounts.SelectedForCodeRim("codex") == replacement && accounts.Read("codex").Count == 1,
        "conditional cleanup erased a newer selection");

    vault.BeforeCompareExchange = () => Save(vault, first);
    try { await Add(other); throw new InvalidOperationException("unexpected admission after list changed"); }
    catch (SavedAccountConflictException) { }
    finally { vault.BeforeCompareExchange = null; }
    Check(accounts.SelectedForCodeRim("codex") == first && accounts.Read("codex").Count == 1,
        "adding an account lost a concurrent rotation");
}

static void StaleSelection()
{
    const string marker = "selected-account:codex";
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var login = Login("1");
    vault.Save(marker, login.Identity.Id);
    vault.AfterLoad = key =>
    {
        if (key != marker) return;
        vault.AfterLoad = null;
        vault.Delete(marker);
        Save(vault, login);
    };
    Check(accounts.SelectedForCodeRim("codex") is null && accounts.Read("codex").Single() == login,
        "a reader combined a retired marker with a later sign-in");
}

static void SelectionChangedDuringRemoval()
{
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1"); var other = Login("2", "second");
    vault.Save("official-accounts:codex", JsonSerializer.Serialize(new[] { first, other }));
    accounts.SelectForCodeRim(first);
    var writes = 0;
    vault.BeforeCompareExchange = () =>
    {
        if (++writes == 2) vault.Save("selected-account:codex", other.Identity.Id);
    };
    accounts.Remove("codex", first.Identity.Id);
    Check(writes == 2 && accounts.Read("codex").Single() == other && accounts.SelectedForCodeRim("codex") == other,
        "removal cleared another selection");
}

static async Task ConcurrentRenewal(bool remove, bool selectOther)
{
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1"); var replacement = Login("2");
    var other = Login("3", "second"); var renewed = Login("4", "second");
    vault.Save("official-accounts:codex", JsonSerializer.Serialize(new[] { first, other }));
    accounts.SelectForCodeRim(selectOther ? other : first);
    string? replaced = null;
    async Task Edit()
    {
        if (remove) { accounts.Remove("codex", first.Identity.Id); return; }
        IsolatedAccountSignIn.Result = replacement;
        try { await accounts.AddAsync("codex", "synthetic-never-launched", default, id => replaced = id); }
        finally { IsolatedAccountSignIn.Result = null; }
    }
    vault.BeforeCompareExchange = () =>
    {
        vault.BeforeCompareExchange = null;
        Check(new SavedAccounts(vault).StoreRotated(other, renewed.Credential), "renewal was not saved");
    };
    try { await Edit(); throw new InvalidOperationException("a stale list write succeeded"); }
    catch (SavedAccountConflictException) { }
    Check(replaced is null && accounts.Read("codex").SequenceEqual(new[] { first, renewed }) &&
        accounts.SelectedForCodeRim("codex") == (selectOther ? renewed : first), "a stale edit lost a renewal or selection");

    await Edit();
    Check(accounts.Read("codex").SequenceEqual(remove ? new[] { renewed } : new[] { renewed, replacement }) &&
        replaced == (remove ? null : replacement.Identity.Id) &&
        accounts.SelectedForCodeRim("codex") == (selectOther ? renewed : remove ? null : replacement),
        "retry did not preserve the other login, selection or notification");
}

static void FailedSelectionCleanup(bool failRead)
{
    const string marker = "selected-account:codex";
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1");
    Save(vault, first);
    accounts.SelectForCodeRim(first);
    var failure = new IOException("synthetic cleanup failure");
    if (failRead) vault.AfterLoad = key => { if (key == marker) throw failure; };
    else
    {
        var writes = 0;
        vault.BeforeCompareExchange = () => { if (++writes == 2) throw failure; };
    }
    try { accounts.Remove("codex", first.Identity.Id); throw new InvalidOperationException("cleanup failure was hidden"); }
    catch (AccountRemovalCommittedException error) when (error.InnerException == failure) { }
    finally { vault.AfterLoad = null; vault.BeforeCompareExchange = null; }
    Check(!SavedAccounts.OperationInProgress && accounts.Read("codex").Count == 0 &&
        vault.Load(marker) == first.Identity.Id && accounts.SelectedForCodeRim("codex") is null,
        "failed cleanup reversed the removal, blocked edits or revived the selected login");
}

static void RenewalAfterOtherEdit(bool remove)
{
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1"); var replacement = Login("2");
    var other = Login("3", "second"); var renewed = Login("4", "second");
    vault.Save("official-accounts:codex", JsonSerializer.Serialize(new[] { first, other }));
    accounts.SelectForCodeRim(other);
    vault.BeforeCompareExchange = () =>
    {
        vault.BeforeCompareExchange = null;
        if (remove) accounts.Remove("codex", first.Identity.Id);
        else
        {
            IsolatedAccountSignIn.Result = replacement;
            try { accounts.AddAsync("codex", "synthetic-never-launched", default).GetAwaiter().GetResult(); }
            finally { IsolatedAccountSignIn.Result = null; }
        }
    };
    Check(accounts.StoreRotatedIdentity(other, renewed.Credential) == renewed.Identity &&
        accounts.Read("codex").SequenceEqual(remove ? new[] { renewed } : new[] { renewed, replacement }) &&
        accounts.SelectedForCodeRim("codex") == renewed, "an unrelated edit discarded an in-flight renewal");
}

static void RenewalRetryIsBounded()
{
    var vault = new CredentialVault();
    var accounts = new SavedAccounts(vault);
    var first = Login("1"); var renewed = Login("2");
    Save(vault, first);
    var writes = 0;
    vault.BeforeCompareExchange = () =>
    {
        Check(++writes <= 2, "unbounded renewal retry");
        vault.Save("official-accounts:codex", JsonSerializer.Serialize(new[] { first, Login(writes.ToString(
            System.Globalization.CultureInfo.InvariantCulture), "other") }));
    };
    Check(!accounts.StoreRotated(first, renewed.Credential) && writes == 2 &&
        accounts.Read("codex").SequenceEqual(new[] { first, Login("2", "other") }), "a repeated conflict lost the latest edit");
}

static SavedLogin Login(string revision, string subject = "synthetic-subject")
{
    var payload = Convert.ToBase64String(Encoding.UTF8.GetBytes(JsonSerializer.Serialize(new
    {
        sub = subject, email = "synthetic@example.invalid"
    }))).TrimEnd('=').Replace('+', '-').Replace('/', '_');
    var credential = JsonSerializer.Serialize(new
    {
        auth_mode = "chatgpt",
        tokens = new { access_token = "access-" + revision, refresh_token = "refresh-" + revision,
            id_token = "e30." + payload + ".signature", account_id = "synthetic-workspace" }
    });
    return SavedAccounts.ParseCredential("codex", credential);
}
static void Save(CredentialVault vault, SavedLogin login) =>
    vault.Save(OwnedProviderAccess.Enabled ? "official-accounts:codex" : "accounts:codex", JsonSerializer.Serialize(new[] { login }));
static void Check(bool condition, string message)
{
    if (!condition) throw new InvalidOperationException(message);
}
