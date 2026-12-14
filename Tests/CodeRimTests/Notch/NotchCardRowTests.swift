import XCTest
@testable import CodeRim

@MainActor
final class NotchCardRowTests: XCTestCase {
    private func snapshot(_ windows: [LimitWindow]) -> ProviderSnapshot {
        ProviderSnapshot(id: "provider", displayName: "Provider", glyph: .openai,
            fidelity: .official, status: .ok, windows: windows)
    }

    func testNamedGroupsCountRunsSeparatedByOtherOrUnnamedWindows() {
        let names: [String?] = ["a", "a", nil, "a", "b", "b", "", nil, "é", "e\u{301}"]
        let windows = names.enumerated().map { index, group in
            LimitWindow(id: String(index), group: group, label: "Window", usedFraction: 0.1)
        }
        XCTAssertEqual(snapshot(windows).namedWindowGroupCount, 5)
        XCTAssertEqual(snapshot([]).namedWindowGroupCount, 0)
        XCTAssertEqual(snapshot([windows[2]]).namedWindowGroupCount, 0)
    }

    func testOnlyUsedCountsWithoutFractionsAreCompact() {
        let windows = [
            LimitWindow(id: "zero", label: "Zero", usedFraction: nil, used: 0),
            LimitWindow(id: "used", label: "Used", usedFraction: nil, remaining: 1, used: 9),
            LimitWindow(id: "left", label: "Left", usedFraction: nil, remaining: 1),
            LimitWindow(id: "bar", label: "Bar", usedFraction: 0, used: 0),
            LimitWindow(id: "empty", label: "Empty", usedFraction: nil),
        ]
        XCTAssertEqual(snapshot(windows).compactRowCount, 2)
        XCTAssertEqual(snapshot([]).compactRowCount, 0)
    }

    func testPlanRowAndDisplayedLabelAgreeAcrossPlanChanges() {
        var item = snapshot([LimitWindow(id: "window", label: "Window", usedFraction: 0.1)])
        let cases: [(String?, String?)] = [
            (nil, nil), ("", nil), (" \t\u{a0}\n", nil), ("  plus_preview  ", "Plus Preview"),
            (" Pro_20x\n", "Pro_20x"), ("연간", "연간"), ("_", " "), ("  ", nil),
            ("\u{2028}\u{3000}", nil), ("  e\u{301}  ", "E\u{301}"),
        ]
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        for (plan, label) in cases {
            item.accountPlan = plan
            XCTAssertEqual(item.accountPlanLabel, label)
            XCTAssertEqual(item.hasAccountPlan, label != nil)
            for action in [false, true] {
                let expected = NotchLayout.cardHeight(windowCount: 1, hasAccountRow: action || label != nil)
                XCTAssertEqual(NotchLayout.cardHeight(for: item, now: now, showsAccountAction: action), expected)
            }
        }
    }
}
