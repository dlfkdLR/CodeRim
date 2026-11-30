using System.Diagnostics;
using System.Net;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;

string[] approved = ["xai", "sub2api", "venice", "openai", "crof", "clawrouter", "deepgram", "synthetic", "glm", "openrouter", "poe"];
var ids = args.Length == 0 ? approved : args;
var timer = Stopwatch.StartNew();
var before = GC.GetTotalAllocatedBytes(precise: true);
var fields = new List<object>();
foreach (var id in ids)
{
#if RUST_CATALOG
    var found = ScriptProviders.TryGetOwnedDefinition(id, out var definition);
#else
    var found = ScriptProviders.Catalog.TryGetValue(id, out var definition);
#endif
    fields.Add(new { id, found, definition });
}
var elapsed = timer.Elapsed.TotalMilliseconds;
var allocated = GC.GetTotalAllocatedBytes(precise: true) - before;
if (args.Length != 0)
{
    Console.WriteLine(JsonSerializer.Serialize(new { fields, elapsed, allocated }));
    return;
}

var handler = new FixtureHandler();
using var client = new ScriptProviders(handler);
var readings = new List<object>();
foreach (var id in approved.Append("openrouter"))
{
    var connected = readings.Count == approved.Length;
    string? Setting(string key) => connected && key == "OPENROUTER_API_KEY" ? "synthetic-qa" : null;
#if RUST_CATALOG
    var reading = await client.FetchOwnedAsync(id, Setting, CancellationToken.None);
#else
    var reading = await client.FetchAsync(id, Setting, null);
#endif
    if (!connected && (handler.Paths.Count != 0 || reading.State != ReadingState.NeedsAuth))
        throw new InvalidDataException("Missing-key fixture did not retain its released state for " + id);
    if (connected && (handler.Paths.Count == 0 || reading.Windows.Count == 0))
        throw new InvalidDataException("The owned OpenRouter request did not produce quota windows.");
    readings.Add(new { reading.Id, reading.State, reading.Windows, reading.Plan, reading.Message });
}
Console.WriteLine(JsonSerializer.Serialize(new { fields, elapsed, allocated, readings, handler.Paths }));

sealed class FixtureHandler : HttpMessageHandler
{
    internal List<string> Paths { get; } = [];
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var uri = request.RequestUri!;
        if (uri.Host != "openrouter.ai") throw new InvalidDataException("Unexpected synthetic target");
        Paths.Add(uri.AbsolutePath);
        var body = uri.AbsolutePath.EndsWith("/credits", StringComparison.Ordinal)
            ? """{"data":{"total_credits":100,"total_usage":10}}"""
            : """{"data":{"usage":1,"limit":10,"limit_remaining":9}}""";
        return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(body) });
    }
}
