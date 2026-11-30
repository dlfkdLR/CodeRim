using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Parsing;

namespace CodeRim.Core.Tests;

public sealed class CodexImportLedgerTests
{
    private static readonly DateTimeOffset Start = DateTimeOffset.UnixEpoch.AddSeconds(10).AddTicks(9_000_000);
    private static SessionMetadata Fork(long? ordinal) => new("child", null, "parent", ordinal, Start);

    [Fact]
    public void RepeatedForkMetadataReopensReplayAndKeepsItsCumulativeWatermark()
    {
        var ledger = new CodexImportLedger();
        var unit = new TokenUsage(10, 2, 4);
        Assert.True(ledger.Metadata(Fork(2)));
        Assert.Null(ledger.Token(new(Start, 2, unit, unit), null, "child").Delta);
        var first = ledger.Token(new(Start, 3, unit, new(20, 4, 8)), null, "child");
        Assert.Equal(unit, first.Delta);
        Assert.False(ledger.Metadata(Fork(99)));
        Assert.Null(ledger.Token(new(Start, 1, unit, new(30, 6, 12)), null, "child").Delta);
        Assert.False(ledger.Attachment(2, Start.AddHours(1)));
        Assert.True(ledger.Attachment(3, Start.AddHours(-1)));
        Assert.Equal(unit, ledger.Token(new(Start, 4, unit, new(40, 8, 16)), null, "child").Delta);
    }

    [Fact]
    public void TaskBoundariesUseWholeSecondsAndAttachmentBoundariesKeepTicks()
    {
        var original = new CodexImportLedger();
        Assert.True(original.Metadata(Fork(null)));
        var copy = original;
        Assert.False(original.Attachment(null, Start.AddTicks(-1)));
        Assert.True(original.Attachment(null, Start));
        Assert.False(copy.Attachment(null, Start.AddTicks(-1)));
        copy.Task(new(Start.AddDays(1), DateTimeOffset.UnixEpoch.AddSeconds(10), null));
        Assert.True(copy.Attachment(null, Start.AddTicks(-1)));
    }

    [Fact]
    public void AnEnrichedDuplicateCannotOverwriteAnotherSessionAndARepairedZeroStillEmits()
    {
        var ledger = new CodexImportLedger();
        var unit = new TokenUsage(40, 0, 0);
        var delta = ledger.Token(new(Start, null, unit, unit), null, "child");
        Assert.Equal(PricingContext.Standard, delta.Pricing);
        var eventRow = new UsageEvent("fixture", Start, unit, SessionId: "child");
        var enriched = new TokenObservation(Start, null, new(40, 0, 0, 2), unit);
        Assert.False(ledger.Token(enriched, eventRow, "different").Enrich);
        Assert.True(ledger.Token(enriched, eventRow, "child").Enrich);
        var repair = ledger.Token(new(Start, null, unit, new(40, 7, 0)), eventRow, "child");
        Assert.True(repair.Repaired && repair.Partial);
        Assert.True(repair.Delta!.Value.IsZero);
        Assert.False(repair.Uncounted);
    }

    [Theory]
    [InlineData("2024-02-29T23:59:59Z")]
    [InlineData("2024-02-29T23:59:59.01-04:30")]
    [InlineData("2024-02-29T23:59:59.1000001+12:45")]
    [InlineData("2024-02-29T23:59:59.99999995+12:45")]
    [InlineData("2001-02-29T23:59:59Z")]
    [InlineData("9999-12-31T23:59:59-14:00")]
    public void CanonicalAndFallbackTokenDatesMatchTheManagedParser(string timestamp)
    {
        var usage = new { input_tokens = 9, cached_input_tokens = 1, output_tokens = 3 };
        var bytes = JsonSerializer.SerializeToUtf8Bytes(new { type = "event_msg", timestamp,
            payload = new { type = "token_count", info = new { last_token_usage = usage, total_token_usage = usage } } });
        var source = CodexJsonlParser.ParseManaged(bytes);
        var actual = CodexJsonlParser.Parse(bytes);
        Assert.Equal(source.Kind, actual.Kind);
        Assert.Equal(source.Token?.OccurredAt.UtcTicks, actual.Token?.OccurredAt.UtcTicks);
        Assert.Equal(source.Token?.OccurredAt.Offset, actual.Token?.OccurredAt.Offset);
    }
}
