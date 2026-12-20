import CodexBarCore
import XCTest

final class ChutesUsageTests: XCTestCase {
    private struct Fixture: ProviderHTTPTransport {
        let period: String

        func data(for request: URLRequest) async throws -> (Data, URLResponse) {
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/users/me/subscription_usage")
            let body = """
                {
                  "rolling_window": {"used": 2.25, "limit": 5, \(period)},
                  "monthly": {"used": 10, "limit": 20}
                }
                """
            let response = try XCTUnwrap(HTTPURLResponse(
                url: url, statusCode: 200, httpVersion: nil, headerFields: nil))
            return (Data(body.utf8), response)
        }
    }

    private func rollingMinutes(_ field: String) async throws -> Int? {
        let snapshot = try await ChutesUsageFetcher.fetchUsage(
            apiKey: "fixture", environment: [:], transport: Fixture(period: field),
            now: Date(timeIntervalSince1970: 0))
        let usage = snapshot.toUsageSnapshot()
        XCTAssertEqual(usage.primary?.usedPercent, 45)
        XCTAssertEqual(usage.primary?.resetDescription, "2.25/5 credits")
        XCTAssertEqual(usage.secondary?.usedPercent, 50)
        XCTAssertEqual(usage.secondary?.windowMinutes, 43_200)
        return usage.primary?.windowMinutes
    }

    func testOutOfRangeDurationsUseTheWindowDefault() async throws {
        let fields = [
            #""window_minutes": 9223372036854775808"#, #""window_hours": "1e308""#,
            #""window_days": "-1e308""#, #""window_seconds": 1e30"#,
            #""window": "1e30 min""#, #""window": "1e30 hours""#,
            #""window": "1e30 d""#, #""window": "1e30 months""#,
        ]
        for field in fields {
            let minutes = try await rollingMinutes(field)
            XCTAssertEqual(minutes, 240, field)
        }
    }

    func testValidDurationsPreserveRoundingAndUnits() async throws {
        for (field, expected) in [
            (#""period_minutes": 12.5"#, 13), (#""period_hours": 1.25"#, 75),
            (#""period_days": 1.5"#, 2160), (#""period_seconds": 90"#, 2),
            (#""duration": "8 min""#, 8), (#""duration": "2.5 h""#, 150),
            (#""duration": "2 d""#, 2880), (#""duration": "1 mo""#, 43_200),
        ] {
            let minutes = try await rollingMinutes(field)
            XCTAssertEqual(minutes, expected, field)
        }
    }

    func testQuotaDescriptionDoesNotNarrowLargeAmounts() {
        let large = Double(Int.max)
        let quota = ChutesQuotaWindow(
            label: nil, used: large, limit: large * 2, remaining: nil, usedPercent: nil,
            windowMinutes: 60, resetsAt: nil, unit: "requests")
        let window = quota.rateWindow(defaultWindowMinutes: nil)
        XCTAssertEqual(window?.usedPercent, 50)
        XCTAssertEqual(window?.resetDescription, "\(large)/\(large * 2) requests")
        let ordinary = ChutesQuotaWindow(
            label: nil, used: 3.00001, limit: 10.50, remaining: nil, usedPercent: nil,
            windowMinutes: nil, resetsAt: nil, unit: "  credits ")
        XCTAssertEqual(ordinary.rateWindow(defaultWindowMinutes: nil)?.resetDescription, "3/10.5 credits")
    }
}
