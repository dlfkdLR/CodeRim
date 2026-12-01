using System.Globalization;
using System.Net;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;
using static CodeRim.Core.Services.RustCostActivityTotals;
using Jint;
using Jint.Runtime;
#if CODERIM_RUST_ACCOUNTING
using ScriptProgram = Jint.Prepared<Acornima.Ast.Script>;
#endif
using static CodeRim.Core.Providers.ProviderParsers;

namespace CodeRim.Core.Providers;

public sealed record ProviderSetting(string Key, string Title, string Type);
public sealed record ScriptDefinition(string Id, ProviderSetting[] Settings, string[] CookieDomains)
{
    public string? PrimaryCredential(IReadOnlyList<string> allowed) =>
        Settings.FirstOrDefault(field => field.Type == "secure" && allowed.Contains(field.Key, StringComparer.Ordinal))?.Key;
}

/// Executes only bundled, pinned vendor readers. No CLR, filesystem, subprocess, or user-script access.
public sealed partial class ScriptProviders : IDisposable
{
    private static readonly string[] Scripts = ["t3chat", "xai", "sub2api", "venice", "openai", "manus", "crof", "clawrouter", "deepgram", "qoder", "clinepass", "synthetic", "perplexity", "zai", "openrouter", "poe"];
    private readonly HttpClient client;
    private static readonly JsonSerializerOptions Options = new() { PropertyNameCaseInsensitive = true };
    private static readonly Lazy<IReadOnlyDictionary<string, ScriptDefinition>> Definitions = new(LoadDefinitions);
    public static IReadOnlyDictionary<string, ScriptDefinition> Catalog => Definitions.Value;
    public ScriptProviders(HttpMessageHandler? handler = null) => client = new HttpClient(handler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false }) { Timeout = TimeSpan.FromSeconds(15) };
    public void Dispose()
    {
#if CODERIM_RUST_ACCOUNTING
        Interlocked.Exchange(ref ownedScripts, null);
#endif
        client.Dispose();
    }
    private static string Resource(string name)
    {
        using var stream = typeof(ScriptProviders).Assembly.GetManifestResourceStream("CodeRim.Core.Resources.Plugins." + name + ".js") ?? throw new InvalidOperationException("Missing provider script.");
        using var reader = new StreamReader(stream); return reader.ReadToEnd();
    }
    private static string ScriptSource(string name) => name == "provider-plugin-prelude"
        ? "var __prelude = " + Resource(name) : Resource(name);

#if CODERIM_RUST_ACCOUNTING
    private void ExecuteResource(Engine engine, string name, bool owned)
    {
        if (owned && Volatile.Read(ref ownedScripts) is { } cache)
        {
            engine.Execute(cache.ProgramFor(name));
            return;
        }
        engine.Execute(ScriptSource(name));
    }
#else
    private static void ExecuteResource(Engine engine, string name, bool _) => engine.Execute(ScriptSource(name));
#endif
#if CODERIM_RUST_ACCOUNTING
    private OwnedScriptCache? ownedScripts = new();
    private int hasRunOwnedScript;
    private static readonly Lazy<bool> PinnedOpenRouterActivity = new(() =>
        SourceMatches("openrouter", "1252B308295FADDB8CEFAFFE656B0201A2A39F73A0B4EB310B790BDDBB5CDCEC"));

    private static readonly Lazy<bool> PinnedDeepgramUsage = new(() =>
        SourceMatches("deepgram", "4B3E91CA11E000154D97E1F48488F7AC3113405C52974F1AA55C0A194BEC8F66"));

    private sealed class OwnedScriptCache
    {
        private ScriptProgram? prelude;
        private ScriptProgram provider;
        private string? providerName;

        internal ScriptProgram ProgramFor(string name)
        {
            // Keep only the common prelude and the most recently requested
            // vendor program. The owning HTTP client's disposal releases both.
            lock (this)
            {
                if (name == "provider-plugin-prelude") return prelude ??= Prepare(name);
                if (providerName != name)
                {
                    provider = Prepare(name);
                    providerName = name;
                }
                return provider;
            }
        }

        private static ScriptProgram Prepare(string name) => Jint.Engine.PrepareScript(ScriptSource(name),
            options: new ScriptPreparationOptions { StaticAnalysis = false });
    }
#endif
    private static Engine Engine(CancellationToken token) => new(options => options.LimitMemory(64_000_000).MaxStatements(1_000_000)
        .LimitRecursion(128).TimeoutInterval(TimeSpan.FromSeconds(30)).CancellationToken(token));
    private static Dictionary<string, ScriptDefinition> LoadDefinitions()
    {
        var definitions = new Dictionary<string, ScriptDefinition>(StringComparer.Ordinal);
        foreach (var script in Scripts)
        {
            using var engine = Engine(default);
            engine.Execute("var __provider; function defineProvider(p) { __provider = p; }").Execute(Resource(script));
            using var json = JsonDocument.Parse(engine.Evaluate("JSON.stringify(__provider)").AsString()); var root = json.RootElement;
            var settings = JsonSerializer.Deserialize<ProviderSetting[]>(Get(root, "settings").GetRawText(), Options) ?? [];
            var cookies = Get(root, "cookieDomains");
            definitions[script == "zai" ? "glm" : script] = new(script, settings, cookies.ValueKind == JsonValueKind.Array ? cookies.EnumerateArray().Select(x => x.GetString()!).ToArray() : []);
        }
        return definitions;
    }
    private sealed class ScriptAuthenticationException : Exception { }
    private static bool IsClassifiedAuth(Exception error)
    {
        if (error is ScriptAuthenticationException) return true;
        var reason = error switch {
            JavaScriptException script => script.Error,
            PromiseRejectedException promise => promise.RejectedValue,
            _ => Jint.Native.JsValue.Undefined
        };
        if (!reason.IsObject()) return false;
        var message = reason.AsObject().Get("message");
        if (!message.IsString()) return false;
        var text = message.AsString();
        return text is "authentication-expired" or "missing-credential"
            || text.StartsWith("__CODEXBAR_FAILURE_V2__:authentication-expired:", StringComparison.Ordinal)
            || text.StartsWith("__CODEXBAR_FAILURE_V2__:missing-credential:", StringComparison.Ordinal);
    }

    public Task<ProviderReading> FetchAsync(string id, Func<string, string?> setting, string? cookie, CancellationToken token = default)
        => FetchAsync(id, setting, cookie, null, token);

    public Task<ProviderReading> FetchAsync(string id, Func<string, string?> setting, string? cookie, Func<Uri, string?>? cookieForUri, CancellationToken token = default)
        => FetchAsync(id, setting, cookie, cookieForUri, owned: false, token);

    private async Task<ProviderReading> FetchAsync(string id, Func<string, string?> setting, string? cookie,
        Func<Uri, string?>? cookieForUri, bool owned, CancellationToken token)
    {
        if (!(owned ? TryGetOwnedDefinition(id, out var definition) : Catalog.TryGetValue(id, out definition)))
            return new(id, ReadingState.Unsupported, []);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromSeconds(30));
        try
        {
#if CODERIM_RUST_ACCOUNTING
            if (owned && PinnedQuota(id) is { } quota)
                return await Task.Run(() => FetchFixedQuota(quota, definition, setting, deadline.Token), deadline.Token).ConfigureAwait(false);
#endif
            return await Task.Run(() => Fetch(id, definition, setting, cookie, cookieForUri, deadline.Token, ownedScript: owned), deadline.Token).ConfigureAwait(false);
        }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            token.ThrowIfCancellationRequested();
            // Never include the raw script/network exception; it may contain vendor response data.
            var auth = IsClassifiedAuth(error);
            return new(id, auth ? ReadingState.NeedsAuth : ReadingState.Error, [], Message: auth ? "Connect the provider or update its credential." : "The provider could not return a reading. Check the connection and refresh.");
        }
    }
    private ProviderReading Fetch(string id, ScriptDefinition definition, Func<string, string?> setting, string? cookie, Func<Uri, string?>? cookieForUri, CancellationToken token, string? bufferedResponse = null, bool ownedScript = false)
    {
        using var engine = Engine(token);
#if CODERIM_RUST_ACCOUNTING
        var ownedDeepgram = ownedScript && id == "deepgram";
        if (ownedScript && id == "openrouter" && PinnedOpenRouterActivity.Value && PinnedQuotaPrelude.Value)
            engine.SetValue("__codeRimOpenRouterActivity", new Func<string, string, string, string?>(RustOpenRouterActivity.Project));
        // A one-shot probe cannot reuse prepared code. Start caching on this
        // client's second scripted read, including when two reads overlap.
        if (ownedScript) ownedScript = Interlocked.Exchange(ref hasRunOwnedScript, 1) != 0;
#endif
        engine.Execute("var __provider; function defineProvider(p) { __provider = p; }");
        ExecuteResource(engine, definition.Id, ownedScript);
        using var meta = JsonDocument.Parse(engine.Evaluate("JSON.stringify(__provider)").AsString());
        var root = meta.RootElement; var auth = Get(root, "auth");
        var secretKey = Text(auth, "secret");
        if (bufferedResponse is null && secretKey is not null && string.IsNullOrWhiteSpace(setting(secretKey))) throw new ScriptAuthenticationException();
        if (definition.CookieDomains.Length > 0 && string.IsNullOrWhiteSpace(cookie) && cookieForUri is null) throw new ScriptAuthenticationException();
        var count = 0; var totalBytes = 0L; var lastRequiredRequestWasAuthenticationFailure = false;
        engine.SetValue("__setting", new Func<string, string?>(key => definition.Settings.Any(x => x.Key == key) ? setting(key) : null));
        engine.SetValue("__cookie", new Func<string, string, string?>((domain, requestUrl) =>
        {
            if (!definition.CookieDomains.Contains(domain, StringComparer.OrdinalIgnoreCase)) return null;
            var url = requestUrl.Length == 0 ? "https://" + domain + "/" : requestUrl;
            if (!Uri.TryCreate(url, UriKind.Absolute, out var target) || target.Scheme != Uri.UriSchemeHttps
                || target.UserInfo.Length > 0 || target.Fragment.Length > 0
                || !(target.IdnHost.Equals(domain, StringComparison.OrdinalIgnoreCase) || target.IdnHost.EndsWith("." + domain, StringComparison.OrdinalIgnoreCase))
                || requestUrl.Length > 0 && !IsAllowed(target, Get(root, "endpoints"), setting)) return null;
            return cookieForUri is null ? cookie : cookieForUri(target);
        }));
        engine.SetValue("__reset", new Func<string, double, double>((zone, hour) => NextReset(zone, (int)hour).ToUnixTimeMilliseconds()));
        engine.SetValue("__request", new Func<string, string, string, string>((url, method, optionsJson) =>
        {
            try
            {
            token.ThrowIfCancellationRequested();
            if (bufferedResponse is not null) return bufferedResponse;
            if (++count > 32) throw new InvalidDataException("Request budget exceeded.");
            var uri = new Uri(url, UriKind.Absolute);
            if (!IsAllowed(uri, Get(root, "endpoints"), setting)) throw new InvalidDataException("Provider endpoint rejected.");
            // OpenRouter activity uses an optional management credential; it cannot classify the primary account key.
            var auxiliaryAuthentication = id == "openrouter" && uri.AbsolutePath == "/api/v1/activity";
            if (!auxiliaryAuthentication) lastRequiredRequestWasAuthenticationFailure = false;
            using var options = JsonDocument.Parse(optionsJson); var requestOptions = options.RootElement;
            using var requestDeadline = CancellationTokenSource.CreateLinkedTokenSource(token);
            requestDeadline.CancelAfter(TimeSpan.FromSeconds(Math.Clamp(Number(requestOptions, "timeoutSeconds") ?? 15, 0.1, 15)));
            var requestToken = requestDeadline.Token;
            using var request = new HttpRequestMessage(method == "POST" ? HttpMethod.Post : HttpMethod.Get, uri);
            request.Headers.UserAgent.ParseAdd("CodeRim/" + Services.ReleaseUpdates.CurrentVersion);
            var headers = Get(requestOptions, "headers");
            if (headers.ValueKind == JsonValueKind.Object) foreach (var header in headers.EnumerateObject())
            {
                if (header.Name.Equals("Host", StringComparison.OrdinalIgnoreCase) || header.Name.Equals("Content-Length", StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException();
                request.Headers.TryAddWithoutValidation(header.Name, header.Value.GetString());
            }
            if (cookieForUri is not null)
            {
                request.Headers.Remove("Cookie");
                if (cookieForUri(uri) is { Length: > 0 } scopedCookie) request.Headers.TryAddWithoutValidation("Cookie", scopedCookie);
            }
            if (secretKey is not null)
            {
                var management = Get(requestOptions, "openRouterManagementAuth").ValueKind == JsonValueKind.True;
                if (management && (id != "openrouter" || uri.GetLeftPart(UriPartial.Authority) != "https://openrouter.ai" || uri.AbsolutePath != "/api/v1/activity")) throw new InvalidDataException("Management endpoint rejected.");
                var credential = setting(management ? "OPENROUTER_MANAGEMENT_API_KEY" : secretKey);
                if (string.IsNullOrWhiteSpace(credential)) throw new ScriptAuthenticationException();
                var type = Text(auth, "type");
                var name = type == "header" ? Text(auth, "header")! : type == "x-api-key" ? "x-api-key" : "Authorization";
                var value = type == "bearer" ? "Bearer " + credential : type == "authorization-scheme" ? Text(auth, "scheme") + " " + credential : credential;
                request.Headers.Remove(name); request.Headers.TryAddWithoutValidation(name, value);
            }
            if (method == "POST") request.Content = new StringContent(Text(requestOptions, "bodyJSON") ?? "{}", Encoding.UTF8, "application/json");
            using var response = client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, requestToken).GetAwaiter().GetResult();
            if (!auxiliaryAuthentication) lastRequiredRequestWasAuthenticationFailure = response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden;
            var body = ReadScriptBody(response, requestToken, ref totalBytes);
#if CODERIM_RUST_ACCOUNTING
            // The first request is a breakdown only when a project was explicitly selected.
            // Leave discovered projects on the original per-engine statement and memory budget.
            if (ownedDeepgram && count == 1 && response.StatusCode == HttpStatusCode.OK &&
                body.Length is >= 1536 and <= 64 * 1024 && uri.AbsolutePath.EndsWith("/usage/breakdown", StringComparison.Ordinal) &&
                PinnedDeepgramUsage.Value && PinnedQuotaPrelude.Value)
            {
                Span<byte> compact = stackalloc byte[1024];
                int length = RustDeepgramUsage.Project(body, compact);
                if (length > 0) return EncodeScriptResponse(response, compact[..length]);
            }
#endif
            return EncodeScriptResponse(response, body);
            }
            catch (Exception error) when (!token.IsCancellationRequested && error is HttpRequestException or IOException or OperationCanceledException)
            {
                // Convert only recoverable network failures to JS errors so optional vendor requests can degrade.
                // Global cancellation and resource/policy limits still leave the engine immediately.
                return JsonSerializer.Serialize(new { hostError = error is OperationCanceledException ? "Request timed out" : "Network request failed" });
            }
        }));
        ExecuteResource(engine, "provider-plugin-prelude", ownedScript);
        var localZone = TimeZoneInfo.Local.Id;
        if (TimeZoneInfo.TryConvertWindowsIdToIanaId(localZone, out var ianaZone)) localZone = ianaZone;
        engine.SetValue("__timeZone", localZone);
        engine.Execute("var __ctx = __prelude({__codexbarNowMillis: Date.now(), env:{timeZone:__timeZone}}, {" +
            "http:(u,o,m,j,res,rej)=>{try{let r=JSON.parse(__request(u,m,JSON.stringify(o)));if(r.hostError)throw new Error(r.hostError);if(r.status===401||r.status===403)throw new Error('authentication-expired');if(j)r.json=JSON.parse(r.bodyText);res(r);}catch(e){rej(e);}}," +
            "settingGet:(k,s)=>__setting(k),cookieHeader:(d,u,res,rej)=>{let c=__cookie(d,u);c?res(c):rej(new Error('missing-credential'));}," +
            "nextDailyReset:(z,h)=>__reset(z,h),pct:(u,l)=>l>0?Math.max(0,u/l*100):0,amountFromPercent:(p,l)=>p*l/100," +
            "isDetailLabel:v=>typeof v==='string'&&v.length>0,log:()=>{},cacheGet:()=>null,cacheSet:()=>{}});");
        Jint.Native.JsValue result;
        try { result = engine.Evaluate("__provider.fetchUsage(__ctx).then(value=>JSON.stringify(value))").UnwrapIfPromise(token); }
        catch (PromiseRejectedException) when (lastRequiredRequestWasAuthenticationFailure && !token.IsCancellationRequested)
        {
            // Some plugins wrap the required HTTP failure. A later service/parse failure must not inherit earlier rejected auth.
            throw new ScriptAuthenticationException();
        }
        var jsonText = result.AsString();
        if (jsonText.Length > 2 * 1024 * 1024) throw new InvalidDataException();
        using var output = JsonDocument.Parse(jsonText);
        return MapProjection(id, output.RootElement, definition, null, fromScriptText: true);
    }
    private static byte[] ReadScriptBody(HttpResponseMessage response, CancellationToken token, ref long totalBytes)
    {
        const int responseLimit = 2 * 1024 * 1024;
        if (response.Content.Headers.ContentLength > responseLimit) throw new InvalidDataException();
        using var stream = response.Content.ReadAsStream(token);
        using var memory = new MemoryStream();
        var buffer = new byte[16384];
        int length;
        while ((length = stream.ReadAsync(buffer, token).AsTask().GetAwaiter().GetResult()) > 0)
        {
            totalBytes += length;
            if (memory.Length + length > responseLimit || totalBytes > 8 * 1024 * 1024) throw new InvalidDataException();
            memory.Write(buffer, 0, length);
        }
        return memory.ToArray();
    }

    private static string EncodeScriptResponse(HttpResponseMessage response, ReadOnlySpan<byte> body) =>
        JsonSerializer.Serialize(new { status = (int)response.StatusCode,
            headers = response.Headers.ToDictionary(x => x.Key.ToLowerInvariant(), x => string.Join(",", x.Value)),
            bodyText = Encoding.UTF8.GetString(body) });

    public static bool IsAllowed(Uri uri, JsonElement endpoints, Func<string, string?> setting)
    {
        if (uri.UserInfo.Length > 0 || uri.Fragment.Length > 0 || endpoints.ValueKind != JsonValueKind.Array) return false;
        foreach (var endpoint in endpoints.EnumerateArray())
        {
            var source = endpoint.ValueKind == JsonValueKind.String ? endpoint.GetString() : setting(Text(endpoint, "setting") ?? "");
            if (!Uri.TryCreate(source, UriKind.Absolute, out var origin) || origin.UserInfo.Length > 0) continue;
            if (!string.Equals(origin.GetLeftPart(UriPartial.Authority), uri.GetLeftPart(UriPartial.Authority), StringComparison.OrdinalIgnoreCase)) continue;
            if (uri.Scheme == "https") return true;
            // HTTP is permitted only on explicitly configured loopback services, never arbitrary LAN URLs.
            if (uri.Scheme == "http" && uri.IsLoopback && Text(endpoint, "policy") is "https-or-loopback-http" or "https-or-private-network-http") return true;
        }
        return false;
    }
    private static DateTimeOffset NextReset(string zone, int hour)
    {
        var timezone = TimeZoneInfo.FindSystemTimeZoneById(zone); var now = DateTimeOffset.UtcNow;
        var local = TimeZoneInfo.ConvertTime(now, timezone); var next = local.Date.AddHours(hour);
        if (next <= local.DateTime) next = next.AddDays(1);
        return new DateTimeOffset(next, timezone.GetUtcOffset(next));
    }
    public static ProviderReading Map(string id, JsonElement root) => MapProjection(id, root, null, null);

    private static ProviderReading MapProjection(string id, JsonElement root, ScriptDefinition? definition, Func<JsonElement, DateTimeOffset?>? reset, bool fromScriptText = false)
    {
        var windows = new List<LimitWindow>();
        void AddWindow(string key, string name, JsonElement value)
        {
            var percent = Number(value, "usedPercent");
            if (percent is not null && percent >= 0) windows.Add(new(key, name, percent, reset is null ? Date(Get(value, "resetsAt")) : reset(Get(value, "resetsAt")), (int)Math.Clamp(Number(value, "windowMinutes") ?? 0, 0, int.MaxValue), DisplayValue: Text(value, "resetDescription")));
        }
        foreach (var (key, name) in new[] { ("primary", "Primary"), ("secondary", "Secondary"), ("tertiary", "Tertiary") }) AddWindow(key, name, Get(root, key));
        var extra = Get(root, "extraWindows");
        if (extra.ValueKind == JsonValueKind.Array) foreach (var row in extra.EnumerateArray()) AddWindow("extra-" + windows.Count, Text(row, "title") ?? "Quota", Get(row, "window").ValueKind == JsonValueKind.Object ? Get(row, "window") : row);
        var activity = ReadCostUsage(Get(root, "costUsage"), fromScriptText);
        if (activity is not null) AddActivityWindows(windows, activity);
        var cost = Get(root, "cost");
        if (Number(cost, "used") is { } used) windows.Add(new("cost", Text(cost, "period") ?? "Cost", Unit: Text(cost, "currency") ?? "USD", DisplayValue: used.ToString("N2", CultureInfo.CurrentCulture) + " / " + (Number(cost, "limit")?.ToString("N2", CultureInfo.CurrentCulture) ?? "—") + " " + (Text(cost, "currency") ?? "USD")));
        var details = Get(root, "details");
        if (details.ValueKind == JsonValueKind.Array) foreach (var detail in details.EnumerateArray())
        {
            var rows = Get(detail, "rows");
            if (rows.ValueKind != JsonValueKind.Array) continue;
            foreach (var row in rows.EnumerateArray().Take(100))
                if (Text(row, "value") is { } display) windows.Add(new("detail-" + windows.Count, Text(row, "label") ?? Text(detail, "title") ?? "Usage", DisplayValue: display + (Text(row, "secondaryValue") is { } secondary ? " · " + secondary : "")));
        }
        var identity = Get(root, "identity");
        if (definition is null) Catalog.TryGetValue(id, out definition);
        var account = definition is not null
            ? new ProviderAccountMetadata(ProviderAccountMetadata.DisplayText(Text(identity, "accountEmail")),
                definition.CookieDomains.Length > 0 ? "web" : "api") : null;
        return new(id, windows.Count > 0 ? Text(root, "dataConfidence") == "estimated" ? ReadingState.Partial : ReadingState.Ready : ReadingState.Unavailable, windows, DateTimeOffset.Now, Plan: ProviderAccountMetadata.DisplayText(Text(identity, "loginMethod")), CostUsage: activity, Account: account);
    }
    private static void AddActivityWindows(List<LimitWindow> windows, ProviderCostUsage activity)
    {
        var rows = activity.Entries;
        Totals? native = null;
#if CODERIM_RUST_ACCOUNTING
        if (rows.Count >= 16) native = RustCostActivity.Summarize(rows);
#endif
        var label = activity.HistoryLabel + " · Provider account · ";
        string Title(string name, long known) => label + name + (known < rows.Count ? " subtotal" : "");
        void Amount(string key, string name, Money? metric, Func<ProviderCostEntry, double?> value)
        {
            if (metric is null)
            {
                var known = rows.Select(value).Where(x => x.HasValue).Select(x => x!.Value).ToArray();
                metric = new(known.Sum(), known.Length);
            }
            var sum = metric.Value;
            if (sum.Known == 0) return;
            if (!double.IsFinite(sum.Total)) throw new InvalidDataException("Invalid activity total.");
            windows.Add(new(key, Title(name, sum.Known), Unit: activity.Currency,
                DisplayValue: sum.Total.ToString("N2", CultureInfo.CurrentCulture) + " " + activity.Currency));
        }
        void Quantity(string key, string name, string unit, Count? metric, Func<ProviderCostEntry, long?> value)
        {
            if (metric is null)
            {
                var known = rows.Select(value).Where(x => x.HasValue).Select(x => x!.Value).ToArray();
                metric = new(known.Sum(), known.Length);
            }
            var sum = metric.Value;
            if (sum.Known == 0) return;
            if (sum.Total < 0) throw new OverflowException();
            windows.Add(new(key, Title(name, sum.Known), UsedCount: sum.Total, Unit: unit,
                DisplayValue: sum.Total.ToString("N0", CultureInfo.CurrentCulture) + " " + unit));
        }

        bool hasEstimates = native.HasValue ? native.Value.HasEstimates != 0 : rows.Any(x => x.EstimatedCost > 0);
        Amount("activity-cost", hasEstimates ? "Cost including estimates" : "Reported cost", native?.Cost, x => x.Cost);
        if (hasEstimates)
            Amount("activity-estimated-cost", "Estimated portion (included above)", native?.Estimated, x => x.EstimatedCost);
        Quantity("activity-input", "Input", "tokens", native?.Input, x => x.InputTokens);
        Quantity("activity-output", "Output", "tokens", native?.Output, x => x.OutputTokens);
        Quantity("activity-reasoning", "Reasoning", "tokens", native?.Reasoning, x => x.ReasoningTokens);
        Quantity("activity-requests", "Requests", "requests", native?.Requests, x => x.Requests);
    }

    private static ProviderCostUsage? ReadCostUsage(JsonElement value, bool fromScriptText)
    {
        if (value.ValueKind != JsonValueKind.Object) return null;
        // Fetch parsed the bundled script's UTF-16 result. Its JSON document already
        // has valid UTF-8. Keep GetRawText's validation for arbitrary caller documents.
        var result = (fromScriptText ? value.Deserialize<ProviderCostUsage>(Options)
            : JsonSerializer.Deserialize<ProviderCostUsage>(value.GetRawText(), Options))
            ?? throw new InvalidDataException("Invalid provider activity.");
        result.ValidateDecoded();
        return result;
    }

}
