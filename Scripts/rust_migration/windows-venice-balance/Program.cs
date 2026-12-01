using System.Diagnostics;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;

var json = new JsonSerializerOptions { PropertyNameCaseInsensitive = true };
var id = args.FirstOrDefault() ?? "venice";
var expectedKey = id switch { "clawrouter" => "CLAWROUTER_API_KEY", "clinepass" => "CLINE_API_KEY", "venice" => "VENICE_API_KEY", "synthetic" => "SYNTHETIC_API_KEY", "crof" => "CROF_API_KEY", _ => throw new ArgumentException() };
string? line;
while ((line = Console.ReadLine()) != null)
{
    var input = JsonSerializer.Deserialize<Case>(line, json)!;
    using var cancellation = new CancellationTokenSource();
    if (input.Cancel == "before") cancellation.Cancel();
    var handler = new Mock(input, cancellation);
    using var provider = new ScriptProviders(handler);
    var keyIndex = 0;
    var settingsRead = new List<string>();
    string? Setting(string name)
    {
        if (id == "clawrouter") settingsRead.Add(name);
        if (id == "clawrouter" && name == "CLAWROUTER_BASE_URL") return input.BaseUrl;
        if (name != expectedKey) throw new InvalidOperationException();
        var keys = input.Keys ?? ["fixture"];
        return keys[Math.Min(keyIndex++, keys.Length - 1)];
    }
    var before = GC.GetTotalAllocatedBytes(true);
    var start = DateTimeOffset.Now;
    var measure = Stopwatch.StartNew();
    object result;
    try
    {
        var owned = typeof(ScriptProviders).GetMethod("FetchOwnedAsync");
        var call = owned == null ? provider.FetchAsync(id, Setting, null, cancellation.Token)
            : (Task<ProviderReading>)owned.Invoke(provider, [id, (Func<string, string?>)Setting, cancellation.Token])!;
        var reading = await call;
        result = new { reading.Id, state = reading.State.ToString(), reading.Windows,
            validTimestamp = reading.UpdatedAt is null || reading.UpdatedAt >= start && reading.UpdatedAt <= DateTimeOffset.Now,
            hasTimestamp = reading.UpdatedAt.HasValue, reading.Message, reading.Plan, reading.Account, reading.CostUsage };
    }
    catch (Exception ex)
    {
        result = new { cancelled = ex is OperationCanceledException, other = ex is OperationCanceledException ? null : ex.GetType().Name };
    }
    measure.Stop();
    var allocated = GC.GetTotalAllocatedBytes(true) - before;
    object observation = id == "clawrouter"
        ? new { result, handler.Calls, handler.Facts, reads = keyIndex, settingsRead, ms = measure.Elapsed.TotalMilliseconds, bytes = allocated }
        : new { result, handler.Calls, handler.Facts, reads = keyIndex, ms = measure.Elapsed.TotalMilliseconds, bytes = allocated };
    Console.WriteLine(JsonSerializer.Serialize(observation));
}
record Case(string? Body, string? Raw, int Status = 200, long? Declared = null, string? Cancel = null, string? Error = null, string?[]? Keys = null, string? BaseUrl = null);
sealed class Mock(Case input, CancellationTokenSource owner) : HttpMessageHandler
{
    public int Calls { get; private set; }
    public string[]? Facts { get; private set; }
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage req, CancellationToken token)
    {
        Calls++;
        Facts = [req.Method.ToString(), req.RequestUri!.ToString(), string.Join(",", req.Headers.UserAgent),
            req.Headers.TryGetValues("Authorization", out var values) ? Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(string.Join(",", values)))) : "",
            string.Join(",", req.Headers.Select(h => h.Key).Order())];
        if (input.Cancel == "inside") { owner.Cancel(); token.ThrowIfCancellationRequested(); }
        if (input.Error == "network") throw new HttpRequestException();
        if (input.Error == "io") throw new IOException();
        if (input.Error == "timeout") throw new OperationCanceledException();
        var raw = input.Raw == null ? Encoding.UTF8.GetBytes(input.Body ?? "") : Convert.FromBase64String(input.Raw);
        HttpContent body = input.Declared is null ? new ByteArrayContent(raw) : new StreamContent(new MemoryStream(raw));
        if (input.Declared.HasValue) body.Headers.ContentLength = input.Declared.Value;
        return Task.FromResult(new HttpResponseMessage((HttpStatusCode)input.Status) { Content = body });
    }
}
