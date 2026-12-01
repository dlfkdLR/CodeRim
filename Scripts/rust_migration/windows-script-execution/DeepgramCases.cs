using System.Diagnostics;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Providers;

internal static class DeepgramCases
{
    internal static async Task Run()
    {
        using var handler = new Replies();
        using var client = new ScriptProviders(handler);
        foreach (var (name, rows, status) in new (string, int, int)[] {
            ("empty", 0, 200), ("one", 1, 200), ("medium", 48, 200), ("large", 384, 200),
            ("over-cap", 768, 200), ("discovery", 48, 200), ("missing-rows", 48, 200),
            ("fractional-requests", 48, 200), ("future-field", 48, 200), ("auth", 48, 401),
            ("throttle", 48, 429), ("unavailable", 48, 503)
        })
        {
            var body = JsonSerializer.Serialize(new {
                start = "2025-01-16", end = "2025-01-23", resolution = new { units = "day", amount = 1 },
                results = Enumerable.Range(0, rows).Select(i => new {
                    hours = (i % 13) / 10.0, total_hours = i % 5 + 0.75, agent_hours = i % 7 / 32.0,
                    tokens_in = i + 1, tokens_out = 17, requests = i % 9, tts_characters = i % 103,
                    grouping = new { endpoint = "listen" }
                })
            });
            handler.Body = name switch {
                "missing-rows" => "{}",
                "fractional-requests" => body.Replace("\"requests\":0", "\"requests\":0.5", StringComparison.Ordinal),
                "future-field" => body.Replace("\"hours\":", "\"future\":true,\"hours\":", StringComparison.Ordinal),
                _ => body
            };
            handler.Status = status;
            string? Setting(string key) => key switch {
                "DEEPGRAM_API_KEY" => "fixture-token",
                "DEEPGRAM_PROJECT_ID" when name != "discovery" => "project-one",
                _ => null
            };
            var samples = new List<object>();
            string? digest = null;
            int repeats = name is "medium" or "large" or "over-cap" ? 8 : 1;
            for (int i = 0; i < repeats; ++i)
            {
                handler.Paths.Clear();
                long before = GC.GetTotalAllocatedBytes(true);
                var timer = Stopwatch.StartNew();
#if OWNED
                var reading = await client.FetchOwnedAsync("deepgram", Setting, CancellationToken.None);
#else
                var reading = await client.FetchAsync("deepgram", Setting, null);
#endif
                timer.Stop();
                var allocated = GC.GetTotalAllocatedBytes(true) - before;
                byte[] wire = JsonSerializer.SerializeToUtf8Bytes(new {
                    reading.Id, reading.State, reading.Windows, reading.CostUsage, reading.Plan, reading.Account, reading.Message
                });
                string current = Convert.ToHexString(SHA256.HashData(wire));
                if (digest is not null && current != digest) throw new InvalidDataException(name);
                digest = current;
                samples.Add(new { elapsedUs = timer.Elapsed.TotalMicroseconds, allocated });
            }
            Console.WriteLine(JsonSerializer.Serialize(new { name, digest, calls = handler.Paths, samples }));
        }
    }

    private sealed class Replies : HttpMessageHandler
    {
        public string Body { get; set; } = "";
        public int Status { get; set; }
        public List<string> Paths { get; } = [];

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
        {
            token.ThrowIfCancellationRequested();
            var uri = request.RequestUri!;
            if (request.Method != HttpMethod.Get || uri.GetLeftPart(UriPartial.Authority) != "https://api.deepgram.com" ||
                request.Headers.Authorization?.ToString() != "Token fixture-token") throw new InvalidDataException("Unexpected request.");
            Paths.Add(uri.PathAndQuery);
            string body = uri.AbsolutePath switch {
                "/v1/projects" => """{"projects":[{"project_id":"project-one"},{"project_id":"project-two"}]}""",
                "/v1/projects/project-one/usage/breakdown" or "/v1/projects/project-two/usage/breakdown" => Body,
                _ => throw new InvalidDataException("Unexpected project path.")
            };
            return Task.FromResult(new HttpResponseMessage((HttpStatusCode)Status)
                { Content = new StringContent(body, Encoding.UTF8, "application/json") });
        }
    }
}
