using System.Globalization;
using System.Runtime.CompilerServices;
using System.Text;
using Copilot = CodeRim.Core.Domain.RustCopilotQuota;
using Ollama = CodeRim.Core.Domain.RustOllamaQuota;

namespace CodeRim.UsageCore.Tests;

// Exercise the actual exports. A managed retry would hide a missing symbol or an ABI mismatch.
public sealed class RustQuotaProjectionTests
{
    private static string Text(ReadOnlySpan<byte> body, nuint offset, nuint length) =>
        Encoding.UTF8.GetString(body.Slice(checked((int)offset), checked((int)length)));

    [Fact]
    public void CopilotReturnsBorrowedIdsAndDatesRelativeToTheInputSlice()
    {
        Assert.Equal(32, Unsafe.SizeOf<Copilot.Stamp>());
        Assert.Equal(64, Unsafe.SizeOf<Copilot.RootDates>());
        Assert.Equal(72, Unsafe.SizeOf<Copilot.Row>());
        var bytes = Encoding.UTF8.GetBytes("""
            !{"quota_reset_date_utc":1800000000,"quota_reset_date":"2027-01-16",
              "quota_snapshots":{"대화":{"used":0,"reset_date":"2027-01-15T09:00:00Z"},
                                 "premium_interactions":{"entitlement":8,"used":5,"remaining":3,"reset_date":1799999999}}}!
            """);
        var body = bytes.AsSpan(1, bytes.Length - 2);
        var guard = new Copilot.Row(1, 2, 3, 4, 5, default);
        Copilot.Row[] rows = [guard, default, default, guard];

        Assert.Equal(2, Copilot.Read(body, rows.AsSpan(1, 2), out var dates));
        Assert.Equal(guard, rows[0]);
        Assert.Equal(guard, rows[3]);
        Assert.Equal("premium_interactions", Text(body, rows[1].IdOffset, rows[1].IdLength));
        Assert.Equal((5L, 3L, 62.5), (rows[1].Used, rows[1].Remaining, rows[1].Percent));
        Assert.Equal((2u, 1799999999d), (rows[1].Reset.Kind, rows[1].Reset.Number));
        Assert.Equal("대화", Text(body, rows[2].IdOffset, rows[2].IdLength));
        Assert.Equal((0L, -1L, -1d), (rows[2].Used, rows[2].Remaining, rows[2].Percent));
        Assert.Equal(1u, rows[2].Reset.Kind);
        Assert.Equal("2027-01-15T09:00:00Z", Text(body, rows[2].Reset.Offset, rows[2].Reset.Length));
        Assert.Equal((2u, 1800000000d), (dates.Utc.Kind, dates.Utc.Number));
        Assert.Equal(1u, dates.Day.Kind);
        Assert.Equal("2027-01-16", Text(body, dates.Day.Offset, dates.Day.Length));
    }

    [Fact]
    public void OllamaSeparatesFractionRowsFromZeroAndWideModelCounts()
    {
        Assert.Equal(40, Unsafe.SizeOf<Ollama.Row>());
        var bytes = Encoding.UTF8.GetBytes("""
            !{"limits":{"session":{"models":[{"name":"차세대","request_count":5000000000}]},
                        "monthly":{"usage":0.375},"weekly":{"models":[{"name":"模型","request_count":0}]}}}!
            """);
        var body = bytes.AsSpan(1, bytes.Length - 2);
        var guard = new Ollama.Row(1, 2, 3, 4, 5);
        Ollama.Row[] rows = [guard, default, default, default, guard];

        Assert.Equal(3, Ollama.Read(body, rows.AsSpan(1, 3)));
        Assert.Equal(guard, rows[0]);
        Assert.Equal(guard, rows[4]);
        Assert.Equal((1u, -1L, 0.375), (rows[1].Period, rows[1].Requests, rows[1].Fraction));
        Assert.Equal((3u, 0L), (rows[2].Period, rows[2].Requests));
        Assert.Equal("模型", Text(body, rows[2].Offset, rows[2].Length));
        Assert.Equal((2u, 5_000_000_000L), (rows[3].Period, rows[3].Requests));
        Assert.Equal("차세대", Text(body, rows[3].Offset, rows[3].Length));
    }

    [Fact]
    public void BothReadersRequireSpaceForTheCompleteProjection()
    {
        var ids = Enumerable.Range(1, 32).Select(i => i.ToString(CultureInfo.InvariantCulture)).ToArray();
        var quotas = string.Join(',', ids.Select(id => "\"" + id + "\":{\"used\":" + id + "}"));
        var models = string.Join(',', ids.Select(id => "{\"name\":\"" + id + "\",\"request_count\":" + id + "}"));
        var a = Encoding.UTF8.GetBytes("{\"quota_snapshots\":{" + quotas + "}}");
        var b = Encoding.UTF8.GetBytes("{\"limits\":{\"weekly\":{\"models\":[" + models + "]}}}");
        var first = new Copilot.Row[33];
        var second = new Ollama.Row[33];
        var guardA = new Copilot.Row(1, 2, 3, 4, 5, default);
        var guardB = new Ollama.Row(1, 2, 3, 4, 5);
        first[31] = guardA;
        second[31] = guardB;

        Assert.Equal(-1, Copilot.Read(a, first.AsSpan(0, 31), out _));
        Assert.Equal(-1, Ollama.Read(b, second.AsSpan(0, 31)));
        Assert.Equal(guardA, first[31]);
        Assert.Equal(guardB, second[31]);
        Assert.Equal(-1, Copilot.Read(a, first, out _));
        Assert.Equal(-1, Ollama.Read(b, second));
        Assert.Equal(32, Copilot.Read(a, first.AsSpan(0, Copilot.Capacity), out _));
        Assert.Equal(32, Ollama.Read(b, second.AsSpan(0, Ollama.Capacity)));
        Assert.Equal(32L, first[31].Used);
        Assert.Equal(32L, second[31].Requests);
    }

    [Fact]
    public void BothReadersHonorTheExactInputByteLimit()
    {
        const int limit = 2 * 1024 * 1024;
        var padded = new byte[limit + 1];
        padded.AsSpan().Fill((byte)' ');
        """{"quota_snapshots":{"a":{"used":0}},"limits":{"monthly":{"usage":0}}}"""u8.CopyTo(padded);
        Span<Copilot.Row> first = stackalloc Copilot.Row[1];
        Span<Ollama.Row> second = stackalloc Ollama.Row[1];

        Assert.Equal(-1, Copilot.Read(padded, first, out _));
        Assert.Equal(-1, Ollama.Read(padded, second));
        Assert.Equal(1, Copilot.Read(padded.AsSpan(0, limit), first, out _));
        Assert.Equal(1, Ollama.Read(padded.AsSpan(0, limit), second));
    }

    [Fact]
    public void InvalidOrUnsupportedDocumentsDeferTheWholeBodyAndDoNotDisableLaterCalls()
    {
        Span<Copilot.Row> first = stackalloc Copilot.Row[2];
        Span<Ollama.Row> second = stackalloc Ollama.Row[2];
        var invalid = """{"quota_snapshots":{},"limits":{}}!"""u8;
        Assert.Equal(-1, Copilot.Read(invalid, first, out _));
        Assert.Equal(-1, Ollama.Read(invalid, second));

        // Failure can follow a valid first row. No row or date may be consumed after -1.
        var a = """{"quota_snapshots":{"a":{"used":1},"b":{"used":0.5}}}"""u8;
        var b = """{"limits":{"monthly":{"usage":1},"weekly":{"usage":false}}}"""u8;
        Assert.Equal(-1, Copilot.Read(a, first, out _));
        Assert.Equal(-1, Ollama.Read(b, second));
        var empty = """{"quota_snapshots":{},"limits":{}}"""u8;
        Assert.Equal(0, Copilot.Read(empty, first, out _));
        Assert.Equal(0, Ollama.Read(empty, second));
        var valid = """{"quota_snapshots":{"a":{"used":3}},"limits":{"session":{"usage":0.5}}}"""u8;
        Assert.Equal(1, Copilot.Read(valid, first, out _));
        Assert.Equal(1, Ollama.Read(valid, second));
        Assert.Equal(3L, first[0].Used);
        Assert.Equal(0.5, second[0].Fraction);
    }

    [Fact]
    public Task ParallelCallsKeepRowsAndDatesWithTheirOwnInput() =>
        Parallel.ForAsync(1, 17, TestContext.Current.CancellationToken, (i, cancellation) =>
        {
            const string template = """
                {"quota_reset_date_utc":@,"quota_snapshots":{"@":{"used":@}},
                 "limits":{"weekly":{"models":[{"name":"@","request_count":@}]}}}
                """;
            var id = i.ToString(CultureInfo.InvariantCulture);
            var body = Encoding.UTF8.GetBytes(template.Replace("@", id, StringComparison.Ordinal));
            Span<Copilot.Row> first = stackalloc Copilot.Row[1];
            Span<Ollama.Row> second = stackalloc Ollama.Row[1];

            Assert.Equal(1, Copilot.Read(body, first, out var dates));
            Assert.Equal(1, Ollama.Read(body, second));
            Assert.Equal((2u, (double)i), (dates.Utc.Kind, dates.Utc.Number));
            Assert.Equal((long)i, first[0].Used);
            Assert.Equal((long)i, second[0].Requests);
            Assert.Equal(id, Text(body, first[0].IdOffset, first[0].IdLength));
            Assert.Equal(id, Text(body, second[0].Offset, second[0].Length));
            return ValueTask.CompletedTask;
        });
}
