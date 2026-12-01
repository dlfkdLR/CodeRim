using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Providers;

if (args is ["--deepgram-cases"])
{
    await DeepgramCases.Run();
    return;
}

if (args is ["--activity-cases"])
{
    await ActivityCases.Run();
    return;
}

var sizes = new[] { 0, 1, 128, 512 };
var results = new List<object>();
var activityDate = args[0];
foreach (int rows in sizes)
{
    using var handler = new ActivityReplies(rows, activityDate);
    using var provider = new ScriptProviders(handler);
    string? Setting(string key) => key switch
    {
        "OPENROUTER_API_KEY" => "fixture-primary",
        "OPENROUTER_MANAGEMENT_API_KEY" => "fixture-management",
        _ => null
    };
    var samples = new List<object>();
    string? digest = null;
    for (int i = 0; i < 10; i++)
    {
        int beforeVisits = handler.Visits;
        long beforeBytes = GC.GetTotalAllocatedBytes(true);
        var timer = Stopwatch.StartNew();
#if OWNED
        var reading = await provider.FetchOwnedAsync("openrouter", Setting, CancellationToken.None);
#else
        var reading = await provider.FetchAsync("openrouter", Setting, null);
#endif
        timer.Stop();
        long allocated = GC.GetTotalAllocatedBytes(true) - beforeBytes;
        if (reading.CostUsage?.Entries.Count != rows || handler.Visits - beforeVisits != 4)
            throw new InvalidDataException("Incomplete activity response or unexpected HTTP request count.");
        byte[] payload = JsonSerializer.SerializeToUtf8Bytes(new
        {
            reading.Id, reading.State, reading.Windows, reading.CostUsage, reading.Plan, reading.Account, reading.Message
        });
        var hash = Convert.ToHexString(SHA256.HashData(payload));
        if (digest != null && hash != digest) throw new InvalidDataException("The reading changed between calls.");
        digest = hash;
        samples.Add(new { elapsedUs = timer.Elapsed.TotalMicroseconds, allocated });
    }
    results.Add(new { rows, digest, handler.Visits, samples });
}
Console.WriteLine(JsonSerializer.Serialize(results));

sealed class ActivityReplies : HttpMessageHandler
{
    private readonly string history;
    public int Visits { get; private set; }

    public ActivityReplies(int rows, string date)
    {
        var entries = Enumerable.Range(0, rows).Select(i => new
        {
            date, model = "model-" + i.ToString(CultureInfo.InvariantCulture),
            prompt_tokens = i + 1, completion_tokens = 5, reasoning_tokens = 2,
            requests = 1, usage = i / 100.0, byok_usage_inference = 0.01
        });
        history = JsonSerializer.Serialize(new { data = entries });
    }

    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        Visits++;
        var uri = request.RequestUri!;
        bool activity = uri.AbsolutePath == "/api/v1/activity";
        if (uri.GetLeftPart(UriPartial.Authority) != "https://openrouter.ai" ||
            request.Method != HttpMethod.Get ||
            request.Headers.Authorization?.Parameter != (activity ? "fixture-management" : "fixture-primary"))
            throw new InvalidDataException("Unexpected request or account in the local fixture.");
        var body = uri.AbsolutePath switch
        {
            "/api/v1/credits" => """{"data":{"total_credits":20,"total_usage":2}}""",
            "/api/v1/key" => """{"data":{"limit":10,"usage":2}}""",
            "/api/v1/activity" => uri.Query.Length == 0 ? history : """{"data":[]}""",
            _ => throw new InvalidDataException("Unexpected endpoint.")
        };
        return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            { Content = new StringContent(body, Encoding.UTF8, "application/json") });
    }
}
