#if CODERIM_RUST_ACCOUNTING
using System.Globalization;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Providers;

public sealed partial class ScriptProviders
{
    private sealed record FixedQuota(string Key, string Endpoint, Lazy<bool> SourceMatches)
    {
        internal volatile bool UseBundledScript;
    }
    private static readonly Lazy<bool> PinnedQuotaPrelude = new(() =>
        SourceMatches("provider-plugin-prelude", "CF7EA68EE1BB0EB6C3423D455F15331C1FF04426B81E19C9EE74DD3A1E2E299D"));
    private static readonly FixedQuota ClawRouterLedger = new("CLAWROUTER_API_KEY", "https://clawrouter.openclaw.ai/v1/usage",
        new(() => SourceMatches("clawrouter", "A639D0A3744D0517234AD017FCFDA5BDD7A632B53E6B9D3A6E84973B94F62315")));
    private static readonly FixedQuota ClinePassQuota = new("CLINE_API_KEY", "https://api.cline.bot/api/v1/users/me/plan/usage-limits",
        new(() => SourceMatches("clinepass", "B70DD47F48459624E047EE518068E8051C3DEB7D3E0B309D2257F559E16ADCA8")));
    private static readonly FixedQuota CrofQuota = new("CROF_API_KEY", "https://crof.ai/usage_api/",
        new(() => SourceMatches("crof", "B6F2651716D467ECD6C4C0C49D4B198E039DD4C53DBF8DCBC9100B54AA59532B")));
    private static readonly FixedQuota VeniceBalance = new("VENICE_API_KEY", "https://api.venice.ai/api/v1/billing/balance",
        new(() => SourceMatches("venice", "3B1550023CC5785A8056C0CC142540B0E66D0E619C24B2D88228FB3B2DD05A54")));
    private static readonly FixedQuota SyntheticQuota = new("SYNTHETIC_API_KEY", "https://api.synthetic.new/v2/quotas",
        new(() => SourceMatches("synthetic", "89715F5D075F086DC35A87F11D50F9BC618339F4ECA48939A25F7643A4BE2021")));

    private static FixedQuota? PinnedQuota(string id)
    {
        var quota = id switch
        {
            "clawrouter" => ClawRouterLedger,
            "clinepass" => ClinePassQuota,
            "crof" => CrofQuota,
            "synthetic" => SyntheticQuota,
            "venice" => VeniceBalance,
            _ => null
        };
        return quota is not null && !quota.UseBundledScript && quota.SourceMatches.Value && PinnedQuotaPrelude.Value ? quota : null;
    }

    private static bool SourceMatches(string script, string expected)
    {
        var source = Resource(script).Replace("\r\n", "\n", StringComparison.Ordinal);
        return Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(source))) == expected;
    }

    private static DateTimeOffset? SyntheticReset(JsonElement value)
    {
        if (value.ValueKind is JsonValueKind.Undefined or JsonValueKind.Null) return null;
        if (value.ValueKind == JsonValueKind.Number) return DateTimeOffset.FromUnixTimeMilliseconds(value.GetInt64());
        // The plugin serializes JavaScript Date as UTC with millisecond precision.
        // Other date forms are interpreted by its original engine using the buffered response.
        var text = value.GetString();
        if (text is null || text.Length < 20 || !(text.EndsWith('Z') || text[^6] is '+' or '-'))
            throw new FormatException();
        if (DateTimeOffset.TryParseExact(text, ["yyyy-MM-dd'T'HH:mm:ssK", "yyyy-MM-dd'T'HH:mm:ss.FFFK"],
            CultureInfo.InvariantCulture, DateTimeStyles.None, out var when)) return when.ToUniversalTime();
        throw new FormatException();
    }

    private ProviderReading FetchFixedQuota(FixedQuota quota, ScriptDefinition definition, Func<string, string?> setting, CancellationToken token)
    {
        var initialKey = setting(quota.Key);
        if (string.IsNullOrWhiteSpace(initialKey)) throw new ScriptAuthenticationException();
        return quota == ClawRouterLedger ? FetchClawRouterLedger(definition, setting, initialKey, token)
            : FetchFixedEndpoint(quota, definition, setting, token);
    }

    private ProviderReading FetchClawRouterLedger(ScriptDefinition definition, Func<string, string?> setting, string initialKey, CancellationToken token)
    {
        const string baseSetting = "CLAWROUTER_BASE_URL";
        var baseUrl = setting(baseSetting);
        if (!string.IsNullOrEmpty(baseUrl))
        {
            // The original script owns custom URL construction and endpoint
            // checks. Replay only the two settings already read in this call.
            bool firstKey = true, firstBase = true;
            string? CustomSetting(string name)
            {
                if (name == ClawRouterLedger.Key && firstKey) { firstKey = false; return initialKey; }
                if (name == baseSetting && firstBase) { firstBase = false; return baseUrl; }
                return setting(name);
            }
            return Fetch(definition.Id, definition, CustomSetting, null, null, token, ownedScript: true);
        }
        return FetchFixedEndpoint(ClawRouterLedger, definition, name => name == baseSetting ? baseUrl : setting(name), token);
    }

    private ProviderReading FetchFixedEndpoint(FixedQuota quota, ScriptDefinition definition, Func<string, string?> setting, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token);
        deadline.CancelAfter(TimeSpan.FromSeconds(15));
        using var request = new HttpRequestMessage(HttpMethod.Get, quota.Endpoint);
        request.Headers.UserAgent.ParseAdd("CodeRim/" + ReleaseUpdates.CurrentVersion);
        var credential = setting(quota.Key);
        if (string.IsNullOrWhiteSpace(credential)) throw new ScriptAuthenticationException();
        request.Headers.TryAddWithoutValidation("Authorization", "Bearer " + credential);
        using var response = client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, deadline.Token).GetAwaiter().GetResult();
        var authFailure = response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden;
        long totalBytes = 0;
        byte[] body;
        try
        {
            body = ReadScriptBody(response, deadline.Token, ref totalBytes);
        }
        catch (Exception error) when (authFailure && !token.IsCancellationRequested
            && error is IOException or OperationCanceledException or HttpRequestException)
        {
            throw new ScriptAuthenticationException();
        }
        token.ThrowIfCancellationRequested();
        if (authFailure) throw new ScriptAuthenticationException();
        if (quota == ClawRouterLedger ? !response.IsSuccessStatusCode : response.StatusCode != HttpStatusCode.OK)
            throw new InvalidDataException();
        try
        {
            if (ProjectFixedQuota(quota, definition, body) is { } reading) return reading;
        }
        catch (EntryPointNotFoundException)
        {
            // An older installed bridge can still use this response. Later
            // reads from this process go directly through the bundled reader.
            quota.UseBundledScript = true;
        }
        // The pinned ledger script uses the body only as JSON. The raw byte
        // limit was checked before this point, including for a previous DLL.
        var json = quota == ClawRouterLedger ? RustClawRouterLedger.JsonBody(body) : body;
        return Fetch(definition.Id, definition, setting, null, null, token, EncodeScriptResponse(response, json), ownedScript: true);
    }

    private static ProviderReading? ProjectFixedQuota(FixedQuota quota, ScriptDefinition definition, byte[] body)
    {
        if (quota == VeniceBalance)
        {
            var description = RustVeniceBalance.Project(body, out var percent);
            if (description is not null)
                return new(definition.Id, ReadingState.Ready,
                    [new("primary", "Primary", percent, DurationMinutes: 0, DisplayValue: description)],
                    DateTimeOffset.Now, Account: new(null, "api"));
        }
        else if (quota == CrofQuota)
        {
            using var snapshot = RustCrofQuota.Project(body);
            if (snapshot is not null)
                return MapProjection(definition.Id, snapshot.RootElement, definition,
                    marker => marker.ValueKind == JsonValueKind.True ? NextReset("America/Chicago", 0).ToUniversalTime() : null);
        }
        else
        {
            using var snapshot = quota == ClawRouterLedger ? RustClawRouterLedger.Project(body)
                : quota == ClinePassQuota ? RustClinePassQuota.Project(body) : RustSyntheticQuota.Project(body);
            if (snapshot is not null)
            {
                try { return MapProjection(definition.Id, snapshot.RootElement, definition, SyntheticReset); }
                catch (FormatException) { /* Let the bundled plugin parse the original dates. */ }
            }
        }
        return null;
    }
}
#endif
