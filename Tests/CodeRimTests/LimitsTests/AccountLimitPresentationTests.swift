import XCTest
@testable import CodeRim

final class AccountLimitPresentationTests: XCTestCase {
    func testPrimaryWeeklyComesFirstRegardlessOfResponseOrder() {
        let weekly = window("codex-weekly", provider: "codex", minutes: 10_080)
        let sparkShort = window("spark-short", provider: "spark", minutes: 300)
        let sparkWeekly = window("spark-weekly", provider: "spark", minutes: 10_080)
        for input in [[sparkShort, weekly, sparkWeekly], [sparkWeekly, sparkShort, weekly], [weekly, sparkWeekly, sparkShort]] {
            let result = AccountLimitPresentation.visibleWindows(input, includesAdditional: true)
            XCTAssertEqual(result, [weekly, sparkShort, sparkWeekly])
        }
    }

    func testWeeklyIsFirstWhenAdditionalLimitsAreHidden() {
        let weekly = window("codex-weekly", provider: "CoDeX", minutes: 10_080)
        let short = window("codex-short", provider: "codex", minutes: 300)
        let spark = window("spark-short", provider: "spark", minutes: 300)
        XCTAssertEqual(
            AccountLimitPresentation.visibleWindows([short, spark, weekly], includesAdditional: false),
            [weekly, short]
        )
    }

    func testMissingWeeklyKeepsOtherWindowsWithoutInventingOne() {
        let short = window("spark-short", provider: "spark", minutes: 300)
        let weekly = window("spark-weekly", provider: "spark", minutes: 10_080)
        XCTAssertEqual(AccountLimitPresentation.visibleWindows([weekly, short], includesAdditional: true), [short, weekly])
        XCTAssertTrue(AccountLimitPresentation.visibleWindows([weekly, short], includesAdditional: false).isEmpty)
    }

    func testEmptyAndSingleRowResultsReleaseUnusedInputCapacity() {
        var input: [AccountLimitWindow] = []
        input.reserveCapacity(4_096)
        let empty = AccountLimitPresentation.visibleWindows(input, includesAdditional: true)
        XCTAssertTrue(empty.isEmpty)
        XCTAssertLessThan(empty.capacity, input.capacity)

        let additional = window("spark-short", provider: "spark", minutes: 300)
        input.append(additional)
        let visible = AccountLimitPresentation.visibleWindows(input, includesAdditional: true)
        XCTAssertEqual(visible, [additional])
        XCTAssertLessThan(visible.capacity, input.capacity)
        XCTAssertTrue(AccountLimitPresentation.visibleWindows(input, includesAdditional: false).isEmpty)
    }

    func testSettingsHeadlineKeepsRoundingAndTheFirstWindowAtEqualRemainingUsage() {
        XCTAssertNil(AccountLimitPresentation.settingsHeadline(from: nil))
        XCTAssertNil(headline([]))
        XCTAssertEqual(headline([42.5]), "43% of Weekly")
        XCTAssertEqual(headline([42, 76.49]), "76% of 5 hours")
        XCTAssertEqual(headline([111.5, 120]), "112% of Weekly")
        XCTAssertEqual(headline([-0.0]), "0% of Weekly")
        XCTAssertEqual(headline([-2.5]), "-3% of Weekly")
    }

    func testSettingsHeadlineDoesNotConvertUnrepresentableRestoredUsageToAnInteger() {
        for value in [Double(Int.max), -Double.greatestFiniteMagnitude, 1e100, .infinity, -.infinity, .nan] {
            XCTAssertEqual(headline([value]), "Usage unavailable")
        }
        XCTAssertEqual(headline([Double(Int.min)]), "\(Int.min)% of Weekly")
        XCTAssertEqual(headline([Double(Int.max).nextDown]), "\(Int(Double(Int.max).nextDown))% of Weekly")
    }

    private func headline(_ values: [Double]) -> String? {
        let windows = values.enumerated().map { index, value in
            AccountLimitWindow(id: String(index), limitID: "claude", displayName: "Claude",
                               windowDurationMinutes: index == 0 ? 10_080 : 300,
                               usedPercent: value, resetsAt: nil)
        }
        let snapshot = AccountLimitsSnapshot(windows: windows, resetCredits: nil, fetchedAt: .distantPast)
        return AccountLimitPresentation.settingsHeadline(from: snapshot)
    }

    private func window(_ id: String, provider: String, minutes: Int) -> AccountLimitWindow {
        AccountLimitWindow(id: id, limitID: provider, displayName: provider,
                           windowDurationMinutes: minutes, usedPercent: 12, resetsAt: nil)
    }
}
