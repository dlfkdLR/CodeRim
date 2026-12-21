using System.Collections;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Services;

internal static partial class Program
{
    // Run in two independent WPF processes. Never let a missing override open
    // the user's default vault, even when this fixture is invoked directly.
    private static async Task PrepareWriter(string mode)
    {
        var root = new DirectoryInfo(Environment.CurrentDirectory);
        var data = Path.Combine(root.FullName, "profile");
        if (mode is not ("writer-left" or "writer-right" or "writer-reopen") ||
            !OperatingSystem.IsWindows() || !OwnedProviderAccess.Enabled ||
            !root.Name.StartsWith("coderim-writers-", StringComparison.Ordinal) ||
            !string.Equals(root.Parent?.FullName, Path.TrimEndingDirectorySeparator(Path.GetFullPath(Path.GetTempPath())),
                StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(CompanionFile.DataDirectory, data, StringComparison.OrdinalIgnoreCase) ||
            (root.Attributes & FileAttributes.ReparsePoint) != 0 ||
            (File.GetAttributes(data) & FileAttributes.ReparsePoint) != 0)
            throw new InvalidOperationException("Account writer requires a private test directory.");
        if (mode == "writer-left" && Directory.EnumerateFileSystemEntries(data).Any())
            throw new InvalidOperationException("Expected a new profile.");
        if (mode != "writer-left") await AwaitMarker("seeded");
    }

    // Keep the real dispatcher and user checks, without taking the user's
    // global account mutex. Bind the fixture name to Acquire(string).
    private static Delegate WriterLease(Assembly assembly)
    {
        var type = assembly.GetType("CodeRim.Windows.Services.AccountOperationLease", true)!;
        var acquire = type.GetMethod("Acquire", BindingFlags.NonPublic | BindingFlags.Static, null,
            [typeof(string)], null)!;
        var name = "CodeRim.AccountOperations.Test." + new DirectoryInfo(Environment.CurrentDirectory).Name;
        return acquire.CreateDelegate(typeof(Func<>).MakeGenericType(type), name);
    }

    // Markers contain no account data. They coordinate distinct commits, not
    // instruction timing inside the production read / compare / retry loop.
    private static void Mark(string stage) => File.Open(stage, FileMode.CreateNew, FileAccess.Write).Dispose();

    private static async Task AwaitMarker(string stage)
    {
        var elapsed = Stopwatch.StartNew();
        while (!File.Exists(stage))
        {
            if (elapsed.Elapsed >= TimeSpan.FromSeconds(30))
                throw new TimeoutException("Missing account writer stage " + stage);
            await Task.Delay(10);
        }
    }

    private static async Task<int> CheckWriters(string mode, object vault, object saved)
    {
        const string key = "official-accounts:codex";
        var side = mode["writer-".Length..];
        var peer = side == "left" ? "right" : "left";
        var parse = saved.GetType().GetMethod("ParseCredential", BindingFlags.Static | BindingFlags.NonPublic)!;
        static string Credential(string subject, string revision)
        {
            var payload = Convert.ToBase64String(Encoding.UTF8.GetBytes(JsonSerializer.Serialize(new
            {
                sub = subject, email = subject + "@example.invalid"
            }))).TrimEnd('=').Replace('+', '-').Replace('/', '_');
            return JsonSerializer.Serialize(new
            {
                auth_mode = "chatgpt",
                tokens = new { access_token = "test-" + revision, refresh_token = "test-" + revision,
                    id_token = "e30." + payload + ".signature", account_id = "synthetic-workspace" }
            });
        }
        object Row(string subject, string revision = "base") =>
            parse.Invoke(null, ["codex", Credential(subject, revision)])!;
        static void Check(bool ok, string stage)
        {
            if (!ok) throw new InvalidDataException("Account writer failed at " + stage);
        }
        async Task Both(string stage)
        {
            Mark(stage + "-" + side);
            await AwaitMarker(stage + "-" + peer);
        }
        static string Winner(string stage)
        {
            var left = File.Exists(stage + "-left");
            Check(left != File.Exists(stage + "-right"), stage);
            return left ? "left" : "right";
        }
        object[] Read() => ((IEnumerable)Call(saved, "Read", "codex")!).Cast<object>().ToArray();
        object? Selected() => Call(saved, "SelectedForCodeRim", "codex");
        var initial = new[] { Row("version"), Row("renew"), Row("keep"), Row("remove"), Row("untouched") };
        if (side == "left")
        {
            Call(vault, "Save", key, JsonSerializer.Serialize(initial));
            Call(saved, "SelectForCodeRim", initial[3]);
            Mark("seeded");
        }
        if (side != "reopen")
        {
            var rows = Read();
            var snapshot = Call(vault, "LoadVersioned", key)!;
            var version = (string)snapshot.GetType().GetProperty("Version")!.GetValue(snapshot)!;
            Check(rows.SequenceEqual(initial) && Equals(Selected(), rows[3]), "initial");
            await Both("read");
            // Force the identical expected version into the real DPAPI-backed CAS.
            var exchange = vault.GetType().GetMethod("SaveIfUnchanged", Methods, null,
                [typeof(string), typeof(string), typeof(string)], null)!;
            rows[0] = Row("version", side);
            if ((bool)exchange.Invoke(vault, [key, version, JsonSerializer.Serialize(rows)])!) Mark("cas-" + side);
            await Both("committed");
            rows[0] = Row("version", Winner("cas"));
            Check(Read().SequenceEqual(rows), "versioned commit");
            await Both("probed");
            if (Call(saved, "StoreRotatedIdentity", rows[1], Credential("renew", side)) is not null)
                Mark("renewed-" + side);
            await Both("rotated");
            rows[1] = Row("renew", Winner("renewed"));
            Check(Read().SequenceEqual(rows) && Equals(Selected(), rows[3]), "renewal");
            await Both("observed");
            if (side == "right")
            {
                var id = ((LoginIdentity)rows[3].GetType().GetProperty("Identity")!.GetValue(rows[3])!).Id;
                Call(saved, "Remove", "codex", id);
                Mark("removed");
            }
            else
            {
                await AwaitMarker("removed");
                Check(Call(saved, "StoreRotatedIdentity", rows[3], Credential("remove", "late")) is null, "late response");
                Check(Call(saved, "StoreRotatedIdentity", rows[2], Credential("keep", "updated")) is not null, "other account");
                Mark("finished");
            }
        }
        await AwaitMarker("finished");
        var cas = Winner("cas");
        var renewal = Winner("renewed");
        var expected = new[] { Row("version", cas), Row("renew", renewal), Row("keep", "updated"), Row("untouched") };
        Check(Read().SequenceEqual(expected) && Selected() is null &&
            Call(vault, "Load", "selected-account:codex") is null, "final list and selection");
        Console.WriteLine(JsonSerializer.Serialize(new { side, cas, renewal }));
        return 0;
    }
}
