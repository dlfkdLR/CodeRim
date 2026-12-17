using CodeRim.Core.Domain;

namespace CodeRim.Core.Tests;

public sealed class LocalHeadlineTests
{
    [Theory]
    [InlineData("codex")]
    [InlineData("claude")]
    public void RingAndAlertsFollowTheMostUsedLocalLimit(string id)
    {
        var now = DateTimeOffset.UtcNow;
        var reading = new ProviderReading(id, ReadingState.Ready, [new("session", "5 hours", 20, now.AddHours(1)), new("weekly", "Weekly", 85, now.AddDays(1))], now);
        Assert.Equal("weekly", reading.Headline!.Id);
        var tracker = new ThresholdTracker(); Assert.Equal([80], tracker.Observe(reading, now));
        Assert.Empty(tracker.Observe(reading, now));
        Assert.Equal([100], tracker.Observe(reading with { Windows = [reading.Windows[0], reading.Windows[1] with { UsedPercent = 100 }] }, now));
    }
    [Fact]
    public void ProviderDefinedOrderingAndNonpercentageFallbackArePreserved()
    {
        var first = new LimitWindow("first", "Primary", 10); var next = new LimitWindow("next", "Secondary", 95);
        Assert.Equal(first, new ProviderReading("cursor", ReadingState.Ready, [first, next]).Headline);
        var reset = new LimitWindow("reset", "Reset credits", RemainingCount: 2);
        Assert.Equal(next, new ProviderReading("codex", ReadingState.Ready, [reset, first, next]).Headline);
        Assert.Equal(reset, new ProviderReading("codex", ReadingState.Ready, [reset]).Headline);
        Assert.Null(new ProviderReading("codex", ReadingState.Ready, []).Headline);
    }

    [Theory]
    [InlineData("pro", 270)]
    [InlineData(" Pro ", 300)]
    [InlineData("PRO", 330)]
    public void ProAlertsTrackTheWeeklyQuotaWithoutChangingTheSource(string plan, int minutes)
    {
        var now = DateTimeOffset.UtcNow;
        var tracker = new ThresholdTracker();
        var session = new LimitWindow("session", "5 hours", 100, now.AddHours(2), minutes);
        var weekly = new LimitWindow("weekly", "Weekly", 40, now.AddDays(2), 10080);
        var raw = new ProviderReading("codex", ReadingState.Ready, [session, weekly], now, Plan: plan);
        Assert.Empty(tracker.Observe(raw, now, "a"));
        Assert.Same(session, raw.Headline);
        Assert.Equal(weekly.Id, Assert.Single(CompanionLimitPresentation.ForDisplay(raw, plan).Windows).Id);
        var crossed = raw with { Windows = [session, weekly with { UsedPercent = 85 }] };
        Assert.Equal([80], tracker.Observe(crossed, now, "a"));
        Assert.Empty(tracker.Observe(crossed, now, "a"));
        var full = raw with { Windows = [session, weekly with { UsedPercent = 100 }] };
        Assert.Equal([100], tracker.Observe(full, now, "a"));
        Assert.Equal([80, 100], tracker.Observe(full, now, "b"));
    }

    [Fact]
    public void CreditsDoNotSuppressTheOnlyQuotaAndNonProKeepsBoth()
    {
        var now = DateTimeOffset.UtcNow;
        var credits = new LimitWindow("rate-limit-reset-credits", "Reset credits", RemainingCount: 2);
        var five = new LimitWindow("five", "5 hours", 95, DurationMinutes: 300);
        var week = new LimitWindow("week", "Weekly", 10, DurationMinutes: 10080);
        var raw = new ProviderReading("codex", ReadingState.Ready, [credits, five], now, Plan: "pro");
        var tracker = new ThresholdTracker();
        Assert.Equal([80], tracker.Observe(raw, now));
        Assert.Empty(tracker.Observe(raw with { Windows = [credits] }, now));
        Assert.Empty(tracker.Observe(raw, now));
        Assert.Equal([80], tracker.Observe(raw with { Windows = [five, week], Plan = "plus" }, now, "other"));
        Assert.Equal([80], tracker.Observe(raw with { Windows = [five, week], Id = "claude" }, now, "claude"));
    }

    [Fact]
    public void WindowsThresholdsRequireTheSameWindowAndMoreThanThirtyMinutes()
    {
        var now = DateTimeOffset.UtcNow;
        var tracker = new ThresholdTracker();
        ProviderReading At(string id, DateTimeOffset? reset) => new("codex", ReadingState.Ready,
            [new(id, "Weekly", 100, reset, 10080)], now, Plan: "pro");
        var reset = now.AddDays(1);
        Assert.Equal([80, 100], tracker.Observe(At("a", reset), now));
        Assert.Empty(tracker.Observe(At("b", reset.AddDays(1)), now));
        Assert.Empty(tracker.Observe(At("b", null), now));
        reset = reset.AddDays(1).AddMinutes(30);
        Assert.Empty(tracker.Observe(At("b", reset), now));
        Assert.Equal([80, 100], tracker.Observe(At("b", reset.AddMinutes(30).AddTicks(1)), now));
    }
}
