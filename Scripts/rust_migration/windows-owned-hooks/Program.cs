using System.Collections;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Text.Json;
using System.Windows;
using CodeRim.Core.Services;

internal static partial class Program
{
    private const BindingFlags Methods = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
    private static readonly Stopwatch Elapsed = Stopwatch.StartNew();
    private static void Phase(string name) =>
        Console.Error.WriteLine($"Owned-account fixture {name} at {Elapsed.ElapsedMilliseconds} ms");

    [STAThread]
    private static int Main(string[] args)
    {
        Phase("process entered");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        Phase("WPF application created");
        app.Dispatcher.BeginInvoke(async () =>
        {
            try
            {
                Phase("dispatcher ready");
                var code = await RunOnDispatcher(args.Single());
                Phase("shutdown requested");
                app.Shutdown(code);
            }
            catch (Exception error) { Console.Error.WriteLine(error.GetBaseException()); app.Shutdown(1); }
        });
        Phase("dispatcher callback queued");
        return app.Run();
    }

    private static object? Call(object instance, string name, params object?[] arguments) =>
        instance.GetType().GetMethod(name, Methods)!.Invoke(instance, arguments);

    private static async Task<int> RunOnDispatcher(string mode)
    {
        var writer = mode.StartsWith("writer-", StringComparison.Ordinal);
        if (writer) await PrepareWriter(mode);
        var assembly = Assembly.Load("CodeRim");
        var vaultType = assembly.GetType("CodeRim.Windows.Services.CredentialVault", true)!;
        var savedType = assembly.GetType("CodeRim.Windows.Services.SavedAccounts", true)!;
        var vault = Activator.CreateInstance(vaultType)!;
        Phase("vault opened");
        var saved = Activator.CreateInstance(savedType, Methods, null, [vault, writer ? WriterLease(assembly) : null], null)!;
        if (writer) return await CheckWriters(mode, vault, saved);
        if (mode == "-")
        {
            Call(vault, "Delete", "selected-account:claude");
            return 0;
        }
        if (mode == "read")
        {
            var selection = Call(saved, "SelectedForCodeRim", "claude");
            var scope = selection?.GetType().GetProperty("Identity")?.GetValue(selection) as LoginIdentity;
            var read = assembly.GetType("CodeRim.Windows.Services.ProviderConnections", true)!
                .GetMethod("ReadClaudeSnapshotAsync", BindingFlags.Static | BindingFlags.NonPublic)!;
            var request = (Task)read.Invoke(null, [(Func<string?>)(() => scope?.Id), CancellationToken.None])!;
            await request;
            var result = request.GetType().GetProperty("Result")!.GetValue(request)!;
            Console.WriteLine(JsonSerializer.Serialize(result));
            return 0;
        }
        var restored = mode == "reopen-A";
        if (mode is not ("A" or "B" or "reopen-A")) throw new ArgumentOutOfRangeException(nameof(mode));
        if (Call(vault, "Load", "official-accounts:claude") is null)
        {
            var seed = new List<object>();
            foreach (var key in new[] { "A", "B" })
            {
                const string credential = """{"claudeAiOauth":{"accessToken":"synthetic","refreshToken":"synthetic","expiresAt":1900000000000,"scopes":["user:inference"]}}""";
                var email = key == "A" ? "one@example.invalid" : "two@example.invalid";
                var profile = JsonSerializer.Serialize(new { oauthAccount = new { emailAddress = email, organizationUuid = "local-org", accountUuid = "subject-" + key } });
                var identity = LoginIdentity.Claude(credential, profile);
                seed.Add(new { Provider = "claude", Identity = identity, Credential = credential, Profile = profile });
            }
            Call(vault, "Save", "official-accounts:claude", JsonSerializer.Serialize(seed));
        }
        Phase("seed checked");
        var items = (IEnumerable)Call(saved,"Read","claude")!;
        foreach (var item in items)
        {
            var id = (LoginIdentity)item.GetType().GetProperty("Identity")!.GetValue(item)!;
            if (id.Email != (mode == "B" ? "two@example.invalid" : "one@example.invalid")) continue;
            if (restored)
            {
                // An earlier migration installation selected this account before hook metadata existed.
                Call(vault, "Save", "selected-account:claude", id.Id);
                Phase("owner saved");
                if (Call(saved, "SelectedForCodeRim", "claude") is null) throw new InvalidDataException();
            }
            else Call(saved,"SelectForCodeRim",item);
            Console.WriteLine(id.Id);
            return 0;
        }
        throw new InvalidDataException("Synthetic account missing");
    }
}
