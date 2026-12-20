using System.Net;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;
using CodeRim.Core.Services;

namespace CodeRim.Core.Tests;

public sealed class NativeProviderTests
{
    private static JsonElement Json(string text) { using var document = JsonDocument.Parse(text); return document.RootElement.Clone(); }
    private static ProviderReading Parse(string id, string json, params (string Key, string Value)[] extra)
    {
        var payload = new Dictionary<string, JsonElement>(StringComparer.Ordinal) { ["main"] = Json(json) };
        foreach (var item in extra) payload[item.Key] = Json(item.Value);
        return NativeProviders.Parse(id, payload);
    }
    [Fact]
    public void OpenCodeKeepsZeroAndAccountWindows()
    {
        var reading = Parse("opencode", """{"usage":{"rolling":{"percent":0,"resetsAt":"2026-10-01T12:00:00.123Z"},"weekly":{"percent":42},"monthly":{"percent":16}}}""");
        Assert.Equal(3, reading.Windows.Count); Assert.Equal(0, reading.Headline!.UsedPercent); Assert.Equal(300, reading.Headline.DurationMinutes);
    }
    [Fact]
    public void OllamaFractionsAreNotMoneyAndDoNotInventReset()
    {
        var reading = Parse("ollama", """{"limits":{"monthly":{"usage":0.152,"models":[{"name":"test","request_count":8}]}}}""");
        Assert.Equal(15.2, reading.Headline!.UsedPercent!.Value, 5); Assert.Null(reading.Headline.ResetsAt);
        Assert.Equal("requests", reading.Windows[1].Unit); Assert.Equal(8, reading.Windows[1].UsedCount);
    }
    private sealed class OllamaHandler(byte[] body) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Assert.Equal(new Uri("https://ollama.com/api/usage"), request.RequestUri);
            Assert.Equal(HttpMethod.Get, request.Method);
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(body) });
        }
    }

    private static async Task<ProviderReading> FetchOllama(string json, bool invalidUtf8 = false)
    {
        var body = System.Text.Encoding.UTF8.GetBytes(json);
        if (invalidUtf8) body[Array.IndexOf(body, (byte)'!')] = 0xff;
        using var provider = new NativeProviders(new OllamaHandler(body));
        return await provider.FetchAsync("ollama", "fixture", _ => null, TestContext.Current.CancellationToken);
    }

    [Fact]
    public async Task OllamaKeepsZeroUsageAndFirstMeteredModelPerPeriod()
    {
        var reading = await FetchOllama("""
            {"limits":{"monthly":{"usage":0},"session":{"usage":1.5},"weekly":{"models":[
              {"name":"a"},{"name":"a","request_count":0},{"name":"a","request_count":7},
              {"name":"A","request_count":3},{"name":"서울","request_count":1}]}}}
            """);
        Assert.Equal(ReadingState.Ready, reading.State);
        Assert.Equal(["monthly", "weekly.a", "weekly.A", "weekly.서울", "session"], reading.Windows.Select(x => x.Id));
        Assert.Equal(0, reading.Headline!.UsedPercent);
        Assert.Equal(0, reading.Windows[1].UsedCount);
        Assert.Equal(150, reading.Windows[^1].UsedPercent);
        Assert.Equal("Ollama", reading.Account!.Source);
    }

    [Theory]
    [InlineData("", false)]
    [InlineData("   ", false)]
    [InlineData("\u3000", false)]
    [InlineData("\\uD800", false)]
    [InlineData("!", true)]
    public async Task OllamaInvalidMeteredNameFailsOnlyThisRefresh(string name, bool invalidUtf8)
    {
        var reading = await FetchOllama("{\"limits\":{\"weekly\":{\"usage\":0.25,\"models\":[{\"name\":\""
            + name + "\",\"request_count\":1}]}}}", invalidUtf8);
        Assert.Equal(ReadingState.Error, reading.State);
        Assert.Empty(reading.Windows);
        Assert.Null(reading.UpdatedAt);
        Assert.Equal("Unable to refresh provider usage. Check the connection.", reading.Message);
    }

    [Theory]
    [InlineData(511, ReadingState.Ready)]
    [InlineData(512, ReadingState.Error)]
    public async Task OllamaCountsOnlyDistinctMeteredWindowsIncludingUsage(int count, ReadingState state)
    {
        var models = Enumerable.Range(0, count).Append(0).Select(i => new { name = "q" + i, request_count = 1 });
        var reading = await FetchOllama(JsonSerializer.Serialize(new { limits = new { monthly = new { usage = 0, models } } }));
        Assert.Equal(state, reading.State);
        Assert.Equal(state == ReadingState.Ready ? 512 : 0, reading.Windows.Count);
    }

    [Theory]
    [InlineData('a', 1020000, ReadingState.Ready)]
    [InlineData('a', 1080000, ReadingState.Error)]
    [InlineData('<', 360000, ReadingState.Error)]
    public async Task OllamaAccountsForEscapingAndRestartCopy(char c, int length, ReadingState state)
    {
        var reading = await FetchOllama("{\"limits\":{\"monthly\":{\"models\":[{\"name\":\""
            + new string(c, length) + "\",\"request_count\":1}]}}}");
        Assert.Equal(state, reading.State);
        if (state == ReadingState.Ready) Assert.Equal(length, Assert.Single(reading.Windows).Name.Length);
        else Assert.Empty(reading.Windows);
    }

    [Theory]
    [InlineData(ReadingState.Ready)]
    [InlineData(ReadingState.Stale)]
    public void OllamaDashboardIsolatesOnlyTheDominantReading(ReadingState state)
    {
        var now = DateTimeOffset.Now;
        var name = new string('x', 1020000);
        var limits = new ProviderReading("ollama", state, [new("weekly." + name, name, UsedCount: 7)], now);
        var ollama = new CompanionProvider("ollama", "Ollama", true, null, limits, "scope", limits with { Account = new(null, "Ollama") });
        var other = new string('a', 80000);
        var copilot = new CompanionProvider("copilot", "GitHub Copilot", true, null,
            new("copilot", ReadingState.Ready, [new(other, other, UsedCount: 4)], now));
        var snapshot = new CompanionSnapshot(1, now, [copilot, ollama]);
        var directory = Directory.CreateTempSubdirectory("coderim-ollama-");
        try
        {
            var path = Path.Combine(directory.FullName, "snapshot.json");
            CompanionFile.Write(snapshot with { Providers = [ollama] }, path);
            var before = File.ReadAllBytes(path);
            Assert.Throws<InvalidDataException>(() => CompanionFile.Write(snapshot, path));
            Assert.Equal(before, File.ReadAllBytes(path));
            var published = CompanionFile.WriteDashboard(snapshot, path);
            Assert.Same(copilot, published.Providers[0]);
            foreach (var result in new[] { published, CompanionFile.Read(path) })
            {
                Assert.Equal(4, result.Providers[0].Limits.Headline!.UsedCount);
                Assert.Equal(ReadingState.Error, result.Providers[1].Limits.State);
                Assert.Empty(result.Providers[1].Limits.Windows);
                Assert.Equal("scope", result.Providers[1].AccountScope);
                Assert.Null(result.Providers[1].CachedLimits);
            }
        }
        finally { directory.Delete(true); }
    }

    [Fact]
    public void CursorUsesAutoInsteadOfBlendedTotal()
    {
        var reading = Parse("cursor", """{"individualUsage":{"plan":{"autoPercentUsed":0,"apiPercentUsed":80,"totalPercentUsed":60}}}""");
        Assert.Equal("auto", reading.Headline!.Id); Assert.Equal(0, reading.Headline.UsedPercent); Assert.Equal(80, reading.Windows[1].UsedPercent);
    }
    [Fact]
    public void GrokFreshWeeklyPlanHasZeroReading()
    {
        var reading = Parse("grok", """{"config":{"currentPeriod":{"type":"WEEKLY","end":"2026-10-01T12:00:00Z"}}}""");
        Assert.Equal(0, reading.Headline!.UsedPercent); Assert.Equal("Weekly limit", reading.Headline.Name);
    }
    [Fact]
    public void CommandCodeUsesMonthlyBalanceAndPreservesAbsentReset()
    {
        var reading = Parse("commandcode", "{}", ("usage", """{"totalCost":20}"""), ("credits", """{"credits":{"monthlyCredits":80},"windowLimits":{"fiveHour":{"cap":40,"used":8,"resetAt":0}}}"""));
        Assert.Equal(20, reading.Headline!.UsedPercent); Assert.Null(reading.Windows[1].ResetsAt);
    }
    [Fact]
    public void FireworksDoesNotMixCurrenciesOrInventQuota()
    {
        var reading = Parse("fireworks", """{"lineItems":[{"totalCost":{"units":"2","nanos":500000000,"currencyCode":"USD"}},{"totalCost":{"units":"200","nanos":0,"currencyCode":"EUR"}}]}""");
        Assert.Null(reading.Headline!.UsedPercent); Assert.Equal("USD", reading.Headline.Unit); Assert.StartsWith("2", reading.Headline.DisplayValue);
    }
    [Fact]
    public void DeepInfraConvertsOnlyUsageCents()
    {
        var reading = Parse("deepinfra", """{"stripe_balance":-100,"recent":20}""", ("usage", """{"months":[{"total_cost":1234}]}"""));
        Assert.StartsWith("80", reading.Windows[0].DisplayValue); Assert.StartsWith("12", reading.Windows[2].DisplayValue); Assert.All(reading.Windows, x => Assert.Null(x.UsedPercent));
    }
    [Fact]
    public void CodebuffBalanceWithoutQuotaIsCredits()
    {
        var reading = Parse("codebuff", """{"remainingBalance":1200}""");
        Assert.Equal("credits", reading.Headline!.Unit); Assert.Null(reading.Headline.UsedPercent);
    }
    [Fact]
    public void NeuralwattReportsAccountBalanceAndKeyAllowanceSeparately()
    {
        var reading = Parse("neuralwatt", """{"balance":{"credits_remaining_usd":75,"total_credits_usd":100},"key":{"allowance":{"limit_usd":10,"spent_usd":5}}}""");
        Assert.Equal(50, reading.Headline!.UsedPercent); Assert.Equal("balance", reading.Windows[1].Id); Assert.Null(reading.Windows[1].UsedPercent);
    }
    [Fact]
    public async Task GrokCredentialIsSentOnlyToFixedVendorEndpoint()
    {
        using var handler = new RecordingHandler(); using var provider = new NativeProviders(handler);
        var result = await provider.FetchAsync("grok", "fixture-token", _ => null, TestContext.Current.CancellationToken);
        Assert.Equal(ReadingState.Ready, result.State); Assert.Equal("cli-chat-proxy.grok.com", handler.Host);
        Assert.Equal("Bearer fixture-token", handler.Authorization); Assert.Equal("xai-grok-cli", handler.TokenHeader);
    }
    private sealed class RecordingHandler : HttpMessageHandler
    {
        internal string? Host, Authorization, TokenHeader;
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Host = request.RequestUri!.Host; Authorization = request.Headers.Authorization!.ToString(); TokenHeader = request.Headers.GetValues("X-XAI-Token-Auth").Single();
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("""{"config":{"creditUsagePercent":40}}""") });
        }
    }
}
