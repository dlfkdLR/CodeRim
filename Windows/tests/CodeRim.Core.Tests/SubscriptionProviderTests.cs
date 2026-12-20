using System.Net;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Providers;
using CodeRim.Core.Services;

namespace CodeRim.Core.Tests;

public sealed class SubscriptionProviderTests
{
    private static ProviderReading Parse(string id, string value)
    { using var doc = JsonDocument.Parse(value); return NativeProviders.Parse(id, new Dictionary<string, JsonElement> { ["main"] = doc.RootElement.Clone() }); }
    [Fact]
    public void KiloMicroDollarsAndPassBonusAreIndependent()
    {
        var result = Parse("kilo", """[{"result":{"data":{"json":{"creditBlocks":[{"amount_mUsd":10000000,"balance_mUsd":4000000}]}}}},{"result":{"data":{"json":{"subscription":{"tier":"tier_19","currentPeriodUsageUsd":5,"currentPeriodBaseCreditsUsd":10,"currentPeriodBonusCreditsUsd":10,"nextBillingAt":"2026-10-01T00:00:00Z"}}}}},{"error":{"json":{"message":"Optional payment unavailable"}}}]""");
        Assert.Equal(25, result.Headline!.UsedPercent); Assert.Equal(60, result.Windows[1].UsedPercent); Assert.Equal("USD", result.Windows[1].Unit);
        Assert.StartsWith("4", result.Windows[1].DisplayValue);
    }
    [Fact]
    public void KiloBalanceWithoutDenominatorIsMoney()
    {
        var result = Parse("kilo", """{"0":{"result":{"data":{"json":{"totalBalance_mUsd":5000000}}}},"1":{"result":{"data":{"json":null}}}}""");
        Assert.Single(result.Windows); Assert.Null(result.Headline!.UsedPercent); Assert.StartsWith("5", result.Headline.DisplayValue);
    }
    [Fact]
    public void DevinHideDailyAndOnePercentAreRespected()
    {
        var result = Parse("devin", """{"hide_daily_quota":true,"daily_percentage":0.5,"weekly_percentage":1,"weekly_reset_at":"1790812800000","overage_balance_cents":1250}""");
        Assert.Equal(2, result.Windows.Count); Assert.Equal("weekly", result.Headline!.Id); Assert.Equal(1, result.Headline.UsedPercent);
        Assert.Equal(new DateTimeOffset(2026, 10, 1, 0, 0, 0, TimeSpan.Zero), result.Headline.ResetsAt);
        Assert.StartsWith("12", result.Windows[1].DisplayValue); Assert.Null(result.Windows[1].UsedPercent);
    }
    [Theory]
    [InlineData("general")]
    [InlineData("General")]
    [InlineData("MiniMax-M2")]
    public void MiniMaxTextIntervalAndWeeklyPrecedeVideoRegardlessOfArrayOrder(string textModel)
    {
        var value = JsonSerializer.Serialize(new { data = new { model_remains = new[] {
            new { model_name = "video", current_interval_remaining_percent = 30, current_weekly_remaining_percent = (int?)null },
            new { model_name = textModel, current_interval_remaining_percent = 96, current_weekly_remaining_percent = (int?)99 }
        }}});
        var result = Parse("minimax", value);
        Assert.Equal(4, result.Headline!.UsedPercent); Assert.Equal(1, result.Windows[1].UsedPercent);
        Assert.Equal(70, result.Windows[2].UsedPercent);
    }
    [Theory]
    [InlineData("text-generation", "Weekly")]
    [InlineData("Text_Generation", "Weekly")]
    [InlineData("TextGeneration", " Weekly ")]
    public void MiniMaxServiceFallbackUsesTheSameTextThenWeeklyOrdering(string service, string window)
    {
        var result = Parse("minimax", JsonSerializer.Serialize(new { services = new[] {
            new { service_type = "video", window_type = "Today", limit = 100, usage = 70 },
            new { service_type = service, window_type = window, limit = 100, usage = 1 },
            new { service_type = service, window_type = "5h", limit = 100, usage = 4 } } }));
        Assert.Equal(4, result.Headline!.UsedPercent); Assert.Equal(1, result.Windows[1].UsedPercent); Assert.Equal(70, result.Windows[2].UsedPercent);
    }
    [Theory]
    [InlineData(3600)]
    [InlineData(3600000)]
    public void MiniMaxExpiredEndUsesRelativeResetAndBoostIsNotTokens(int remaining)
    {
        var before = DateTimeOffset.Now;
        var result = Parse("minimax", JsonSerializer.Serialize(new { model_remains = new[] {
            new { model_name = "general", current_interval_remaining_percent = 75, end_time = 1000000000, remains_time = remaining, interval_boost_permill = 1500 }
        }}));
        Assert.InRange(result.Headline!.ResetsAt!.Value, before.AddSeconds(3599), DateTimeOffset.Now.AddSeconds(3601));
        Assert.Equal("1.5× quota", result.Headline.DisplayValue); Assert.Null(result.Headline.UsedCount); Assert.Null(result.Headline.Unit);
    }
    [Fact]
    public void MiniMaxRemainingCountersAreNotUsedCounters()
    {
        var result = Parse("minimax", """{"base_resp":{"status_code":0},"model_remains":[{"model_name":"MiniMax-M2","current_interval_total_count":100,"current_interval_usage_count":75,"current_weekly_total_count":1000,"current_weekly_usage_count":600}]}""");
        Assert.Equal(25, result.Headline!.UsedPercent); Assert.Equal(40, result.Windows[1].UsedPercent);
    }
    [Fact]
    public void MiniMaxPercentageOnlyUnavailableAndUnlimitedAreDistinct()
    {
        var result = Parse("minimax", """{"data":{"model_remains":[{"model_name":"general","current_interval_total_count":0,"current_interval_usage_count":0,"current_interval_remaining_percent":75,"current_weekly_status":3,"current_weekly_remaining_percent":100},{"model_name":"video","current_interval_total_count":0,"current_interval_usage_count":0,"current_interval_remaining_percent":100,"current_interval_status":3}]}}""");
        Assert.Equal(2, result.Windows.Count); Assert.Equal(25, result.Headline!.UsedPercent); Assert.Equal("Unlimited", result.Windows[1].DisplayValue); Assert.Null(result.Windows[1].UsedPercent);
    }
    [Fact]
    public async Task DevinUsesOrganizationHeaderAndBoundedFallbackPaths()
    {
        var paths = new List<string>();
        using var handler = new Handler(request =>
        {
            Assert.Equal("Bearer fixture", request.Headers.Authorization!.ToString()); Assert.Equal("org-fixture", request.Headers.GetValues("x-cog-org-id").Single());
            paths.Add(request.RequestUri!.AbsolutePath);
            return paths.Count == 1 ? new(HttpStatusCode.NotFound) : new(HttpStatusCode.OK) { Content = new StringContent("""{"weekly_percentage":0.25}""") };
        });
        using var client = new NativeProviders(handler);
        var result = await client.FetchAsync("devin", "Authorization: Bearer fixture", _ => "org-fixture", TestContext.Current.CancellationToken);
        Assert.Equal(25, result.Headline!.UsedPercent); Assert.Equal(2, paths.Count); Assert.Equal("/api/org-fixture/billing/quota/usage", paths[0]); Assert.Equal("/api/organizations/org-fixture/billing/quota/usage", paths[1]);
    }
    [Fact]
    public async Task MiniMaxRegionAndLegacyFallbackUseReadOnlyEndpoints()
    {
        var paths = new List<string>();
        using var handler = new Handler(request =>
        {
            Assert.Equal("api.minimaxi.com", request.RequestUri!.Host); Assert.Equal(HttpMethod.Get, request.Method); paths.Add(request.RequestUri.AbsolutePath);
            return paths.Count == 1 ? new(HttpStatusCode.NotFound) : new(HttpStatusCode.OK) { Content = new StringContent("""{"model_remains":[{"model_name":"general","current_interval_remaining_percent":75}]}""") };
        });
        using var client = new NativeProviders(handler);
        var result = await client.FetchAsync("minimax", "fixture", key => key == "MINIMAX_REGION" ? "cn" : null, TestContext.Current.CancellationToken);
        Assert.Equal(25, result.Headline!.UsedPercent); Assert.Equal(2, paths.Count);
        Assert.DoesNotContain("MINIMAX_COOKIE", NativeProviders.CredentialKeys("minimax")!);
    }

    [Fact]
    public void KiloLegacyPassPreservesMicroDollarsBonusAndRenewal()
    {
        var reading = Parse("kilo", """[{"result":{"data":{"json":{"blocks":[{"usedCredits":0,"totalCredits":19,"remainingCredits":19}]}}}},{"result":{"data":{"json":{"planName":"Starter","amount_mUsd":28500000,"used_mUsd":3500000,"bonus_mUsd":9500000,"nextRenewalAt":"2026-10-01T00:00:00Z"}}}},{"result":{"data":{"json":{"enabled":false}}}}]""");
        Assert.Equal("pass", reading.Headline!.Id); Assert.Equal(3.5 / 28.5 * 100, reading.Headline.UsedPercent);
        Assert.NotNull(reading.Headline.ResetsAt); Assert.Equal("bonus", reading.Windows[^1].Id); Assert.StartsWith("9", reading.Windows[^1].DisplayValue);
    }
    [Theory]
    [InlineData("405")]
    [InlineData("malformed")]
    [InlineData("network")]
    public async Task MiniMaxUnavailableModernApiFallsBack(string failure)
    {
        var calls = 0;
        using var handler = new Handler(_ =>
        {
            calls++;
            if (calls == 1)
            {
                if (failure == "network") throw new HttpRequestException("Fixture");
                return new(failure == "405" ? HttpStatusCode.MethodNotAllowed : HttpStatusCode.OK) { Content = new StringContent("malformed") };
            }
            return new(HttpStatusCode.OK) { Content = new StringContent("""{"model_remains":[{"model_name":"general","current_interval_remaining_percent":75}]}""") };
        });
        using var provider = new NativeProviders(handler);
        Assert.Equal(25, (await provider.FetchAsync("minimax", "fixture", key => key == "MINIMAX_REGION" ? "cn" : null, TestContext.Current.CancellationToken)).Headline!.UsedPercent);
        Assert.Equal(2, calls);
    }
    [Fact]
    public async Task MiniMaxKeepsCredentialRejectionWhenLegacyIsMissing()
    {
        var calls = 0;
        using var provider = new NativeProviders(new Handler(_ => ++calls == 1
            ? new(HttpStatusCode.OK) { Content = new StringContent("""{"base_resp":{"status_code":1004,"status_msg":"invalid api key"}}""") }
            : new(HttpStatusCode.NotFound)));
        Assert.Equal(ReadingState.NeedsAuth, (await provider.FetchAsync("minimax", "fixture", key => key == "MINIMAX_REGION" ? "cn" : null, TestContext.Current.CancellationToken)).State);
    }
    [Fact]
    public async Task KiloStructuredAuthenticationCodeWinsOverGenericMessage()
    {
        using var provider = new NativeProviders(new Handler(_ => new(HttpStatusCode.OK) { Content = new StringContent("""[{"error":{"json":{"message":"Missing bearer token","data":{"code":"UNAUTHORIZED"}}}}]""") }));
        Assert.Equal(ReadingState.NeedsAuth, (await provider.FetchAsync("kilo", "fixture", _ => null, TestContext.Current.CancellationToken)).State);
    }

    [Fact]
    public async Task CopilotPreservesCounterPairsOrderAndResetPrecedence()
    {
        const string body = """
            {"quota_reset_date_utc":"2027-02-01T00:00:00Z","quota_snapshots":{
              "z":{"remaining":2,"reset_at":10},"chat":{"entitlement":5},
              "premium_interactions":{"used":7,"remaining":1,"entitlement":4,"reset_date":1790812800},
              "a":{"used":3,"unlimited":true},"no_access":{"entitlement":0,"used":1},
              "second_limit":{"entitlement":10,"remaining":11}}}
            """;
        using var provider = new HttpProviders(new Handler(_ => new(HttpStatusCode.OK) { Content = new StringContent(body) }));
        var reading = await provider.FetchAsync("copilot", "fixture", TestContext.Current.CancellationToken);
        Assert.Equal(ReadingState.Ready, reading.State);
        var rootReset = new DateTimeOffset(2027, 2, 1, 0, 0, 0, TimeSpan.Zero);
        Assert.Equal(new LimitWindow[]
        {
            new("premium_interactions", "premium interactions", 175, DateTimeOffset.FromUnixTimeSeconds(1790812800),
                UsedCount: 7, RemainingCount: 1, Unit: "requests"),
            new("z", "z", ResetsAt: rootReset, RemainingCount: 2, Unit: "requests"),
            new("second_limit", "second limit", 0, rootReset, RemainingCount: 11, Unit: "requests")
        }, reading.Windows);
    }

    [Theory]
    [InlineData("""{"quota_snapshots":{"a":{"used":1},"b":{"used":1.5,"entitlement":2}}}""")]
    [InlineData("""{"quota_snapshots":{"a":{"used":1},"b":{"used":6,"used":3,"entitlement":4}}}""")]
    public async Task CopilotReusesOneResponseWhenTheLastQuotaRequiresManagedDecoding(string body)
    {
        var requests = 0;
        using var provider = new HttpProviders(new Handler(_ =>
        {
            requests++;
            return new(HttpStatusCode.OK) { Content = new StringContent(body) };
        }));
        var reading = await provider.FetchAsync("copilot", "fixture", TestContext.Current.CancellationToken);
        Assert.Equal(1, requests);
        Assert.Equal(ReadingState.Ready, reading.State);
        Assert.Equal(2, reading.Windows.Count);
        Assert.Equal(1L, reading.Windows[0].UsedCount);
        Assert.Equal(75.0, reading.Windows[1].UsedPercent);
    }

    [Theory]
    [InlineData("""{"quota_snapshots":{"\ud800":{"used":1}}}""")]
    [InlineData("""{"quota_snapshots":{"a":{"used":1,"reset_date":"\udfff"}}}""")]
    [InlineData("""{"quota_snapshots":{"a":{"used":1,"entitlement":5e-324}}}""")]
    [InlineData("""{"quota_snapshots":{"a":{"used":1},"\u0061":{"used":2}}}""")]
    [InlineData("""{"quota_snapshots":{"a":{"used":1},"_":{"used":2}}}""")]
    [InlineData("""{"quota_snapshots":{"\u2028":{"used":1}}}""")]
    public async Task CopilotRejectsUnsavableReadingsBeforePublication(string body)
    {
        var requests = 0;
        using var provider = new HttpProviders(new Handler(_ =>
        {
            requests++;
            return new(HttpStatusCode.OK) { Content = new StringContent(body) };
        }));
        var reading = await provider.FetchAsync("copilot", "fixture", TestContext.Current.CancellationToken);
        Assert.Equal(1, requests);
        Assert.Equal(ReadingState.Error, reading.State);
        Assert.Empty(reading.Windows);
        Assert.Null(reading.UpdatedAt);
        Assert.Equal("Unable to refresh. Check the provider connection.", reading.Message);
    }

    [Theory]
    [InlineData(512, ReadingState.Ready)]
    [InlineData(513, ReadingState.Error)]
    public async Task CopilotSnapshotLimitCountsOnlyMeteredQuotas(int count, ReadingState state)
    {
        var quotas = Enumerable.Range(0, count).ToDictionary(i => "q" + i, _ => (object)new { used = 1 });
        quotas.Add("hidden", new { used = 2, unlimited = true });
        var body = JsonSerializer.Serialize(new { quota_snapshots = quotas });
        using var provider = new HttpProviders(new Handler(_ => new(HttpStatusCode.OK) { Content = new StringContent(body) }));
        var reading = await provider.FetchAsync("copilot", "fixture", TestContext.Current.CancellationToken);
        Assert.Equal(state, reading.State);
        Assert.Equal(state == ReadingState.Ready ? count : 0, reading.Windows.Count);
    }

    [Theory]
    [InlineData('a', 1080000, ReadingState.Ready)]
    [InlineData('가', 360000, ReadingState.Error)]
    [InlineData('<', 1080000, ReadingState.Error)]
    public async Task CopilotChecksEscapedQuotaSizeWithoutAnIdentifierLengthCutoff(char value, int count, ReadingState state)
    {
        var body = "{\"quota_snapshots\":{\"" + new string(value, count) + "\":{\"used\":1}}}";
        using var provider = new HttpProviders(new Handler(_ => new(HttpStatusCode.OK) { Content = new StringContent(body) }));
        var reading = await provider.FetchAsync("copilot", "fixture", TestContext.Current.CancellationToken);
        Assert.Equal(state, reading.State);
        if (state == ReadingState.Ready) Assert.Equal(count, Assert.Single(reading.Windows).Id.Length);
        else Assert.Empty(reading.Windows);
    }

    [Theory]
    [InlineData(ReadingState.Ready)]
    [InlineData(ReadingState.Stale)]
    public void OversizedCopilotCacheCannotBlockAnotherProvidersRefresh(ReadingState state)
    {
        var now = DateTimeOffset.UtcNow;
        var id = new string('a', 1080000);
        var reading = new ProviderReading("copilot", state, [new(id, id, UsedCount: 1)], now);
        var copilot = new CompanionProvider("copilot", "GitHub Copilot", true, null, reading, "scope");
        var other = new CompanionProvider("elevenlabs", "ElevenLabs", true, null,
            new("elevenlabs", ReadingState.Ready, [new("characters", "Characters", UsedCount: 17)], now));
        var snapshot = new CompanionSnapshot(1, now, [copilot, other]);
        var directory = Directory.CreateTempSubdirectory("coderim-quota-");
        try
        {
            var path = Path.Combine(directory.FullName, "snapshot.json");
            Assert.Same(snapshot, CompanionFile.WriteDashboard(snapshot, path));
            var original = File.ReadAllBytes(path);
            var cached = copilot with { CachedLimits = reading with { Account = new(null, "GitHub") } };
            var oversized = snapshot with { Providers = [cached, other] };
            Assert.Throws<InvalidDataException>(() => CompanionFile.Write(oversized, path));
            Assert.Equal(original, File.ReadAllBytes(path));
            var published = CompanionFile.WriteDashboard(oversized, path);
            foreach (var result in new[] { published, CompanionFile.Read(path) })
            {
                Assert.Equal(ReadingState.Error, result.Providers[0].Limits.State);
                Assert.Empty(result.Providers[0].Limits.Windows);
                Assert.Null(result.Providers[0].CachedLimits);
                Assert.Equal("scope", result.Providers[0].AccountScope);
                Assert.Equal(17, result.Providers[1].Limits.Headline!.UsedCount);
            }
        }
        finally { directory.Delete(true); }
    }

    [Theory]
    [InlineData("""{"character_count":9,"character_limit":4,"open_invoices":[{"amount_due_cents":200}]}""", 9L, 0L, 225.0)]
    [InlineData("""{"character_count":2.0,"character_limit":4}""", 2L, 2L, 50.0)]
    [InlineData("""{"character_count":1,"character_count":3,"character_limit":4}""", 3L, 1L, 75.0)]
    [InlineData("""{"character_count":2,"character_limit":0}""", 2L, 0L, null)]
    [InlineData("""{"character_count":2}""", 2L, null, null)]
    public async Task ElevenLabsShowsSubscriptionCredits(string response, long used, long? remaining, double? percent)
    {
        using var provider = new HttpProviders(new Handler(request =>
        {
            Assert.Equal(HttpMethod.Get, request.Method);
            Assert.Equal(new Uri("https://api.elevenlabs.io/v1/user/subscription"), request.RequestUri);
            Assert.Equal("fixture-key", Assert.Single(request.Headers.GetValues("xi-api-key")));
            return new(HttpStatusCode.OK) { Content = new StringContent(response) };
        }));
        var reading = await provider.FetchAsync("elevenlabs", "fixture-key", TestContext.Current.CancellationToken);
        Assert.Equal(ReadingState.Ready, reading.State);
        var window = Assert.Single(reading.Windows);
        Assert.Equal("characters", window.Id);
        Assert.Equal("Subscription credits", window.Name);
        Assert.Equal("credits", window.Unit);
        Assert.Equal(used, window.UsedCount);
        Assert.Equal(remaining, window.RemainingCount);
        Assert.Equal(percent, window.UsedPercent);
        Assert.Null(window.ResetsAt);
    }

    [Theory]
    [InlineData("null", null)]
    [InlineData("10000000000", 10000000000L)]
    [InlineData("10000001000", 10000001L)]
    [InlineData("\"2026-01-01T00:00:00Z\"", 1767225600L)]
    public async Task ElevenLabsPreservesTheResetInstant(string reset, long? expectedUnixSeconds)
    {
        using var provider = new HttpProviders(new Handler(_ => new(HttpStatusCode.OK)
        {
            Content = new StringContent($$"""{"character_count":1,"character_limit":2,"next_character_count_reset_unix":{{reset}}}""")
        }));
        var reading = await provider.FetchAsync("elevenlabs", "fixture-key", TestContext.Current.CancellationToken);
        var window = Assert.Single(reading.Windows);
        Assert.Equal(expectedUnixSeconds.HasValue ? DateTimeOffset.FromUnixTimeSeconds(expectedUnixSeconds.Value) : (DateTimeOffset?)null, window.ResetsAt);
    }

    [Fact]
    public async Task ElevenLabsRequiresTheUsedCountBeforeShowingCredits()
    {
        using var provider = new HttpProviders(new Handler(_ => new(HttpStatusCode.OK)
        {
            Content = new StringContent("""{"character_limit":100}""")
        }));
        var reading = await provider.FetchAsync("elevenlabs", "fixture-key", TestContext.Current.CancellationToken);
        Assert.Equal(ReadingState.Unavailable, reading.State);
        Assert.Empty(reading.Windows);
        Assert.Equal("No metered usage was returned.", reading.Message);
    }

    private sealed class Handler(Func<HttpRequestMessage,HttpResponseMessage> respond) : HttpMessageHandler
    { protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token) => Task.FromResult(respond(request)); }
}
