using System.Net;
using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

public sealed record MobileWindow(string Name, double? RemainingPercent, double? ResetsAt);
public sealed record MobileProvider(string Id, string Name, string State, IReadOnlyList<MobileWindow> Windows, long? TodayTokens, string LocalState, double? UpdatedAt);
public sealed record MobileSession(string ProviderID, string Phase, string Title, double? Since);
public sealed record MobileSnapshot(int SchemaVersion, double GeneratedAt, IReadOnlyList<MobileProvider> Providers, IReadOnlyList<MobileSession> Sessions);
public sealed record MobileToken(string Token, double ExpiresAt);
public sealed record MobileCredential(string Endpoint, string Token, double ExpiresAt, bool ShareTitles = false);
public sealed record MobileDesktopLabel(string Platform, string Name);
public sealed record MobilePairingStart(string Id, string Secret, double ExpiresAt);
public sealed record MobilePairingRequest(string Id, string Secret);
public sealed record MobilePairingPoll(bool? Pending, string? Token, double? ExpiresAt, string? DeviceID);
/// <summary>Interval is the heartbeat the free relay can afford today; Notice is set while it rations.</summary>
public sealed record MobileSnapshotReply(bool Ok, double? Interval, string? Notice);

/// <summary>App-only QR/paste envelope; never route the pairing capability through a custom URL scheme.</summary>
public static class MobilePairingLink
{
    public static string Create(Uri relay, MobilePairingStart offer) =>
        "CODERIM-PAIR-1\n" + relay.AbsoluteUri.TrimEnd('/') + "\n" + offer.Id + "\n" + offer.Secret;
}

public static partial class MobileSnapshotBuilder
{
    private static readonly JsonSerializerOptions Compare = new(JsonSerializerDefaults.Web);
    /// <summary>The free relay can afford changes as they happen plus a heartbeat every few minutes.</summary>
    public static bool ShouldSend(MobileSnapshot body, MobileSnapshot? last, DateTimeOffset? lastAt, TimeSpan heartbeat, DateTimeOffset now)
    {
        if (last is null || lastAt is not { } sent || now - sent >= heartbeat) return true;
        // Desktop reports use arrays. Preserve the serializer's enumeration and
        // error behavior for other collections, unexpected shapes and invalid numbers.
        if (TryCompareReports(last, body, out bool changed)) return changed;
        return JsonSerializer.Serialize(last with { GeneratedAt = 0 }, Compare) != JsonSerializer.Serialize(body with { GeneratedAt = 0 }, Compare);
    }

    private static bool TryCompareReports(MobileSnapshot previous, MobileSnapshot next, out bool changed)
    {
        changed = false;
        if (next is null || previous.SchemaVersion != next.SchemaVersion ||
            previous.Providers is not MobileProvider[] left || next.Providers is not MobileProvider[] right || left.Length != right.Length ||
            previous.Sessions is not MobileSession[] sessions || next.Sessions is not MobileSession[] updates || sessions.Length != updates.Length)
            return false;

        // Check every number even after a change. The serializer rejects nonfinite
        // values and writes different representations for positive and negative zero.
        static bool CompareNumber(double? a, double? b, ref bool different)
        {
            if (a is { } x && !double.IsFinite(x) || b is { } y && !double.IsFinite(y)) return false;
            different |= a.HasValue != b.HasValue ||
                BitConverter.DoubleToInt64Bits(a.GetValueOrDefault()) != BitConverter.DoubleToInt64Bits(b.GetValueOrDefault());
            return true;
        }

        static bool TextChanged(string? a, string? b)
        {
            if (a == b) return false;
            // Distinct unpaired surrogates can encode as the same replacement character.
            if (!a.AsSpan().ContainsAnyInRange('\uD800', '\uDFFF') && !b.AsSpan().ContainsAnyInRange('\uD800', '\uDFFF')) return true;
            return JsonSerializer.Serialize(a, Compare) != JsonSerializer.Serialize(b, Compare);
        }

        for (int i = 0; i < left.Length; i++)
        {
            var a = left[i]; var b = right[i];
            if (a is null || b is null || !CompareNumber(a.UpdatedAt, b.UpdatedAt, ref changed) ||
                a.Windows is not MobileWindow[] first || b.Windows is not MobileWindow[] second || first.Length != second.Length)
                return false;
            changed = changed || a.TodayTokens != b.TodayTokens || TextChanged(a.Id, b.Id) || TextChanged(a.Name, b.Name) ||
                TextChanged(a.State, b.State) || TextChanged(a.LocalState, b.LocalState);
            for (int j = 0; j < first.Length; j++)
            {
                var x = first[j]; var y = second[j];
                if (x is null || y is null || !CompareNumber(x.RemainingPercent, y.RemainingPercent, ref changed) ||
                    !CompareNumber(x.ResetsAt, y.ResetsAt, ref changed)) return false;
                changed = changed || TextChanged(x.Name, y.Name);
            }
        }
        for (int i = 0; i < sessions.Length; i++)
        {
            var a = sessions[i]; var b = updates[i];
            if (a is null || b is null || !CompareNumber(a.Since, b.Since, ref changed)) return false;
            changed = changed || TextChanged(a.ProviderID, b.ProviderID) || TextChanged(a.Phase, b.Phase) || TextChanged(a.Title, b.Title);
        }
        return true;
    }

    public static MobileSnapshot Create(CompanionSnapshot snapshot, IReadOnlyList<SessionActivity> sessions, bool shareTitles, DateTimeOffset now)
    {
        var providers = snapshot.Providers.Where(p => p.Enabled).Take(100).Select(p =>
        {
            var reading = p.Limits.Evaluated(now);
            var windows = reading.Headline is { } headline
                ? new[] { headline }.Concat(reading.Windows.Where(window => window.Id != headline.Id)) : reading.Windows;
            var local = p.LocalUsage?.Evaluated(now);
            var tokens = local?.Totals.GetValueOrDefault("today").TotalTokens;
            return new MobileProvider(p.Id, Short(p.Name, 32), State(reading.State), windows.Take(2).Select(w => new MobileWindow(Short(w.Name, 32),
                w.UsedPercent is { } used && double.IsFinite(used) && used is >= 0 and <= 100 ? 100 - used : null,
                Seconds(w.ResetsAt))).ToArray(), tokens is >= 0 and <= 9_007_199_254_740_991 ? tokens : null,
                local is { Stale: true } ? "stale" : local?.State ?? "unavailable", Seconds(reading.UpdatedAt));
        }).ToArray();
        var enabled = providers.Select(p => p.Id).ToHashSet(StringComparer.Ordinal);
#if CODERIM_RUST_ACCOUNTING
        if (TrySelectSessions(sessions, enabled, shareTitles) is { } selected)
            return new(1, now.ToUnixTimeMilliseconds() / 1000d, providers, selected);
#endif
        var activity = sessions.Where(s => enabled.Contains(s.Provider)).Select(s => new MobileSession(s.Provider,
            s.State switch { "busy" => "working", "waiting" => "waiting", "idle" => "idle", _ => "unavailable" },
            shareTitles ? Short(s.Name, 60) : "", Seconds(s.Since)))
            .OrderBy(s => s.Phase switch { "waiting" => 0, "working" => 1, "idle" => 2, _ => 3 }).ThenByDescending(s => s.Since).Take(64).ToArray();
        return new(1, now.ToUnixTimeMilliseconds() / 1000d, providers, activity);
    }
    private static double? Seconds(DateTimeOffset? value) => value?.ToUnixTimeMilliseconds() / 1000d;
    // Limits count Unicode scalars, including one replacement per unpaired surrogate.
    private static string Short(string value, int maximum)
    {
        int end = 0;
        bool repair = false;
        for (int count = 0; count < maximum && end < value.Length; count++)
        {
            if (Rune.TryGetRuneAt(value, end, out var rune)) end += rune.Utf16SequenceLength;
            else { end++; repair = true; }
        }
        if (!repair) return end == value.Length ? value : value[..end];

        // U+FFFD occupies the same single UTF-16 code unit as the invalid input.
        return string.Create(end, value, static (buffer, text) =>
        {
            int offset = 0;
            var runes = text.AsSpan(0, buffer.Length).EnumerateRunes();
            while (runes.MoveNext()) offset += runes.Current.EncodeToUtf16(buffer[offset..]);
        });
    }
    private static string State(ReadingState state) => state switch {
        ReadingState.Ready => "ready", ReadingState.Stale => "stale", ReadingState.Loading => "loading",
        ReadingState.NeedsAuth => "needsAuth", ReadingState.Unsupported => "unsupported",
        // The relay and the Mac publisher use these names; collapsing them hid usable partial data on iPhone.
        ReadingState.Partial => "partial", ReadingState.Disabled => "disabled", _ => "unavailable" };
}

/// Internet HTTPS transport; no LAN discovery, desktop listener or provider credential transfer.
public sealed class MobileRelayClient : IDisposable
{
    private readonly HttpClient http;
    private readonly TimeSpan requestTimeout;
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    public Uri Endpoint { get; }
    public MobileRelayClient(string endpoint, HttpMessageHandler? handler = null) : this(endpoint, handler, TimeSpan.FromSeconds(15)) { }
    internal MobileRelayClient(string endpoint, HttpMessageHandler? handler, TimeSpan requestTimeout)
    {
        this.requestTimeout = requestTimeout;
        Endpoint = ValidateEndpoint(endpoint);
        http = new HttpClient(handler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false }) { Timeout = TimeSpan.FromSeconds(35) };
    }
    public static Uri ValidateEndpoint(string value)
    {
        if (!Uri.TryCreate(value.Trim(), UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps || string.IsNullOrEmpty(uri.Host)
            || !string.IsNullOrEmpty(uri.UserInfo) || !string.IsNullOrEmpty(uri.Query) || !string.IsNullOrEmpty(uri.Fragment) || uri.AbsolutePath != "/")
            throw new ArgumentException("Enter an HTTPS server origin without a path or credentials.", nameof(value));
        return uri;
    }
    public Task<MobilePairingStart> StartPairingAsync(string name, CancellationToken cancellationToken)
        => SendAsync<MobilePairingStart>(HttpMethod.Post, "/v1/pairing/start", new MobileDesktopLabel("windows", name), null, cancellationToken);
    /// <summary>The relay holds this request until the iPhone scans or about 20 seconds pass.</summary>
    public async Task<MobileToken?> PollPairingAsync(MobilePairingStart offer, CancellationToken cancellationToken)
    {
        var result = await SendAsync<MobilePairingPoll>(HttpMethod.Post, "/v1/pairing/poll", new MobilePairingRequest(offer.Id, offer.Secret),
            null, cancellationToken, TimeSpan.FromSeconds(30)).ConfigureAwait(false);
        return result.Token is { } token && result.ExpiresAt is { } expiresAt ? ValidateIssuedToken(new(token, expiresAt), DateTimeOffset.UtcNow) : null;
    }
    public Task<MobileSnapshotReply> PublishAsync(MobileSnapshot snapshot, string token, CancellationToken cancellationToken)
        => SendAsync<MobileSnapshotReply>(HttpMethod.Post, "/v1/snapshot", snapshot, token, cancellationToken);
    public async Task DisconnectAsync(string token, CancellationToken cancellationToken)
        => _ = await SendAsync<JsonElement>(HttpMethod.Delete, "/v1/session", new { }, token, cancellationToken).ConfigureAwait(false);
    private async Task<T> SendAsync<T>(HttpMethod method, string path, object body, string? token, CancellationToken cancellationToken, TimeSpan? timeout = null)
    {
        // One deadline from the request to the decoded body. HttpClient.Timeout stops at the headers when
        // ResponseHeadersRead is used, so a relay or proxy that sends 200 and never finishes the body
        // would otherwise hold pairing, sharing and disconnect forever.
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(timeout ?? requestTimeout); cancellationToken = deadline.Token;
        var bytes = JsonSerializer.SerializeToUtf8Bytes(body, Json);
        if (bytes.Length > 262144) throw new InvalidDataException("Mobile snapshot exceeds the transfer limit.");
        using var request = new HttpRequestMessage(method, new Uri(Endpoint, path)) { Content = new ByteArrayContent(bytes) };
        request.Content.Headers.ContentType = new MediaTypeHeaderValue("application/json");
        if (token is not null)
        {
            ValidateBearerToken(token);
            request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        }
        using var response = await http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancellationToken).ConfigureAwait(false);
        if ((int)response.StatusCode is >= 300 and < 400) throw new HttpRequestException("Relay redirects are not accepted.", null, response.StatusCode);
        response.EnsureSuccessStatusCode();
        // Disposing the response aborts the connection, and WaitAsync returns at the deadline even if
        // a stream does not observe cancellation itself.
        using var abort = cancellationToken.Register(static state => ((IDisposable)state!).Dispose(), response);
        try
        {
            await response.Content.LoadIntoBufferAsync(262144, cancellationToken).WaitAsync(cancellationToken).ConfigureAwait(false);
            var result = await response.Content.ReadFromJsonAsync<T>(Json, cancellationToken).WaitAsync(cancellationToken).ConfigureAwait(false);
            return result ?? throw new InvalidDataException("Empty relay response.");
        }
        catch (ObjectDisposedException error) when (cancellationToken.IsCancellationRequested)
        {
            // The deadline can dispose the content just before buffering starts.
            throw new OperationCanceledException("Relay request deadline elapsed or was cancelled.", error, cancellationToken);
        }
    }
    public static MobileToken ValidateIssuedToken(MobileToken issued, DateTimeOffset now)
    {
        ValidateBearerToken(issued.Token);
        var nowSeconds = now.ToUnixTimeMilliseconds() / 1000d;
        var maximum = nowSeconds + TimeSpan.FromDays(366).TotalSeconds;
        if (!double.IsFinite(issued.ExpiresAt) || issued.ExpiresAt <= nowSeconds || issued.ExpiresAt > maximum)
            throw new InvalidDataException("Relay token expiry is invalid.");
        return issued;
    }
    public static void ValidateBearerToken(string token)
    {
        if (string.IsNullOrEmpty(token) || token.Length is < 32 or > 128 || token.Any(character =>
                character is not (>= 'A' and <= 'Z')
                    and not (>= 'a' and <= 'z')
                    and not (>= '0' and <= '9')
                    and not '_' and not '-'))
            throw new InvalidDataException("Relay token format is invalid.");
    }
    public void Dispose() => http.Dispose();
}
