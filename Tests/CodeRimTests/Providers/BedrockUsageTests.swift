import CodexBarCore
import XCTest

final class BedrockUsageTests: XCTestCase {
    private func snapshot(_ input: Int?, _ output: Int?) -> BedrockUsageSnapshot {
        BedrockUsageSnapshot(
            monthlySpend: 25, monthlyBudget: 100,
            inputTokens: input, outputTokens: output, requestCount: 42,
            region: "us-east-1", updatedAt: Date(timeIntervalSince1970: 0))
    }

    func testUnrepresentableTokenTotalKeepsBillingAndRequests() throws {
        // Each counter can be returned exactly as a Double, even when their sum overflows.
        let count = 1 << 62
        let usage = snapshot(count, count)
        XCTAssertNil(usage.totalTokens)
        let display = usage.toUsageSnapshot()
        XCTAssertEqual(display.providerCost?.used, 25)
        XCTAssertEqual(display.primary?.usedPercent, 25)
        let summary = try XCTUnwrap(display.loginMethod(for: .bedrock))
        XCTAssertTrue(summary.contains("Requests: 42"))
        XCTAssertFalse(summary.contains("Claude 14d:"))
    }

    func testRepresentableAndMissingTotalsKeepTheirDisplaySemantics() {
        XCTAssertEqual(snapshot(Int.max - 1, 1).totalTokens, Int.max)
        XCTAssertEqual(snapshot(0, 0).totalTokens, 0)
        XCTAssertNil(snapshot(nil, 1).totalTokens)
        XCTAssertNil(snapshot(1, nil).totalTokens)
        let summary = snapshot(32, 10).toUsageSnapshot().loginMethod(for: .bedrock)
        XCTAssertTrue(summary?.contains("Claude 14d: 42 tokens") == true)
    }
}
