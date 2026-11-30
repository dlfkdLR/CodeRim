#if CODERIM_RUST_ACCOUNTING
using System.Net;
using System.Security.Cryptography;
using System.Text;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

namespace CodeRim.Core.Providers;

public sealed partial class ScriptProviders
{
    private static readonly Lazy<bool> PinnedVenice = new(() =>
        SourceMatches("venice", "3B1550023CC5785A8056C0CC142540B0E66D0E619C24B2D88228FB3B2DD05A54") &&
        SourceMatches("provider-plugin-prelude", "CF7EA68EE1BB0EB6C3423D455F15331C1FF04426B81E19C9EE74DD3A1E2E299D"));

    private static bool SourceMatches(string script, string expected)
    {
        var source = Resource(script).Replace("\r\n", "\n", StringComparison.Ordinal);
        return Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(source))) == expected;
    }

    private ProviderReading FetchVenice(ScriptDefinition definition, Func<string, string?> setting, CancellationToken token)
    {
        const string key = "VENICE_API_KEY";
        if (string.IsNullOrWhiteSpace(setting(key))) throw new ScriptAuthenticationException();
        token.ThrowIfCancellationRequested();
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token);
        deadline.CancelAfter(TimeSpan.FromSeconds(15));
        using var request = new HttpRequestMessage(HttpMethod.Get, "https://api.venice.ai/api/v1/billing/balance");
        request.Headers.UserAgent.ParseAdd("CodeRim/" + ReleaseUpdates.CurrentVersion);
        var credential = setting(key);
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
        if (response.StatusCode != HttpStatusCode.OK) throw new InvalidDataException();
        var description = RustVeniceBalance.Project(body, out var percent);
        if (description is null)
        {
            // JavaScript accepts additional number spellings and JSON encodings.
            // Replay this exact response locally without another credential lookup or HTTP request.
            return Fetch("venice", definition, setting, null, null, token, EncodeScriptResponse(response, body));
        }
        return new("venice", ReadingState.Ready,
            [new("primary", "Primary", percent, DurationMinutes: 0, DisplayValue: description)],
            DateTimeOffset.Now, Account: new(null, "api"));
    }
}
#endif
