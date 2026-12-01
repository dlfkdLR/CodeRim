using System.Net;
#if OWNED
using System.Globalization;
using System.Reflection;
using CodeRim.Core.Domain;
#endif
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Providers;

internal static class ActivityCases
{
    // Use one client for different account histories so the same check also covers reuse.
    internal static async Task Run()
    {
        using var replies = new CaseReplies();
        using var provider = new ScriptProviders(replies);
        string? Setting(string key) => key switch
        {
            "OPENROUTER_API_KEY" => "fixture-primary",
            "OPENROUTER_MANAGEMENT_API_KEY" => "fixture-management",
            _ => null
        };
#if OWNED
        var project = typeof(WindowsTimelineLayout).Assembly.GetType("CodeRim.Core.Domain.RustOpenRouterActivity", true)!
            .GetMethod("Project", BindingFlags.Static | BindingFlags.NonPublic)!
            .CreateDelegate<Func<string, string, string, string?>>();
        string endDay = DateTime.UtcNow.AddDays(-1).ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
#endif
        while (Console.ReadLine() is { } line)
        {
            using var item = JsonDocument.Parse(line);
            var test = item.RootElement;
            replies.History = test.GetProperty("history").GetString()!;
            replies.Latest = test.GetProperty("latest").GetString()!;
            replies.Paths.Clear();
            object? projection = null;
#if OWNED
            if (test.TryGetProperty("measureProjection", out var measure) && measure.GetBoolean())
            {
                project(replies.History, replies.Latest, endDay);
                long before = GC.GetAllocatedBytesForCurrentThread();
                var projected = project(replies.History, replies.Latest, endDay);
                long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
                projection = new { accepted = projected != null, allocated };
            }
            var reading = await provider.FetchOwnedAsync("openrouter", Setting, CancellationToken.None);
#else
            var reading = await provider.FetchAsync("openrouter", Setting, null);
#endif
            if (replies.Paths.Count != 4) throw new InvalidDataException("Activity request count changed.");
            var result = JsonSerializer.SerializeToUtf8Bytes(new
            {
                reading.Id, reading.State, reading.Windows, reading.CostUsage, reading.Plan, reading.Account,
                reading.Message, reading.AccountPlanUpdate, stamped = reading.UpdatedAt.HasValue
            });
            Console.WriteLine(JsonSerializer.Serialize(new
            {
                name = test.GetProperty("name").GetString(),
                digest = Convert.ToHexString(SHA256.HashData(result)), rows = reading.CostUsage?.Entries.Count,
                paths = replies.Paths, projection
            }));
        }
    }

    private sealed class CaseReplies : HttpMessageHandler
    {
        public string History { get; set; } = "";
        public string Latest { get; set; } = "";
        public List<string> Paths { get; } = [];

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
        {
            token.ThrowIfCancellationRequested();
            var uri = request.RequestUri!;
            var path = uri.AbsolutePath;
            var key = path == "/api/v1/activity" ? "fixture-management" : "fixture-primary";
            if (uri.GetLeftPart(UriPartial.Authority) != "https://openrouter.ai" ||
                request.Method != HttpMethod.Get || request.Headers.Authorization?.Parameter != key)
                throw new InvalidDataException("Unexpected synthetic request.");
            string body = path switch
            {
                "/api/v1/credits" => """{"data":{"total_credits":20,"total_usage":2}}""",
                "/api/v1/key" => """{"data":{"limit":10,"usage":2}}""",
                "/api/v1/activity" => uri.Query.Length == 0 ? History : Latest,
                _ => throw new InvalidDataException("Unexpected synthetic endpoint.")
            };
            Paths.Add(uri.PathAndQuery);
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
                { Content = new StringContent(body, Encoding.UTF8, "application/json") });
        }
    }
}
