import AppKit
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

// The record overload is compiled with the product. This driver exercises the
// numeric API shared by that overload, session fitting, panel layout and hit tests.
struct FixtureBlock { func summary(now: Date) -> String { "" } }
struct ProviderSnapshot {
    var windows: [Int] = []
    var namedWindowGroupCount = 0
    var block: FixtureBlock? = nil
    var statusMessage: String? = nil
    var showsLocalTokens = false
    var accountPlanLabel: String? = nil
    var hasAccountPlan: Bool { accountPlanLabel != nil }
    var compactRowCount = 0
}

func fitting(_ budget: CGFloat, _ windows: Int, _ groups: Int, _ flags: Int) -> Int {
    NotchLayout.sessionsFitting(cardBudget: budget, windowCount: windows, groupCount: groups,
        hasTokenUsage: flags & 1 != 0, hasTodaysTokens: flags & 2 != 0, hasAccountRow: flags & 4 != 0)
}

if CommandLine.arguments.dropFirst().first == "--text-measurements" {
    let samples = ["", "Usage unavailable", "표시할 데이터가 없습니다", "é", "e\u{301}",
                   "👨‍👨‍👧‍👦", "שלום 29%", "رصيد\nمتاح", "ab\u{0}cd"]
        + [1023, 1024, 1025].map { String(repeating: "W", count: $0) }
        + (0..<64).map { String(repeating: "i", count: 2 * $0) + String($0) }
    func printHeights() {
        for text in samples {
            print(NotchLayout.bodyTextHeight(text).native.bitPattern)
            print(NotchLayout.bodyTextHeight(text).native.bitPattern)
        }
    }
    printHeights()
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 320, pixelsHigh: 480,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    printHeights()
    NSGraphicsContext.restoreGraphicsState()
    NotificationCenter.default.post(name: NSLocale.currentLocaleDidChangeNotification, object: nil)
    printHeights()
    #if CODERIM_RUST_ACCOUNTING
    var probe = "Usage fixture"
    let measured = NotchLayout.bodyTextHeight(probe)
    probe.withUTF8 { bytes in
        var old: UInt64 = 0, current: UInt64 = 0
        precondition(NotchLayout.cachedTextHeight(bytes, generation: &old) == measured)
        NotificationCenter.default.post(name: NSFont.fontSetChangedNotification, object: nil)
        precondition(NotchLayout.cachedTextHeight(bytes, generation: &current) == 0 && current != old)
        NotchLayout.storeTextHeight(444, bytes, generation: old)
        precondition(NotchLayout.cachedTextHeight(bytes, generation: &current) == 0)
    }
    // Byte keys must distinguish canonically equivalent strings. Both can
    // appear in a note, so a cache hit cannot use normalized String equality.
    for (key, value) in [("é", 41.0), ("e\u{301}", 43.0)] {
        var key = key
        key.withUTF8 { bytes in
            var generation: UInt64 = 0
            precondition(NotchLayout.cachedTextHeight(bytes, generation: &generation) == 0)
            NotchLayout.storeTextHeight(value, bytes, generation: generation)
            precondition(NotchLayout.cachedTextHeight(bytes, generation: &generation) == value)
        }
    }
    for count in [0, 1024, 1025] {
        var text = String(repeating: "a", count: count)
        text.withUTF8 { bytes in
            var generation: UInt64 = 0
            precondition(NotchLayout.cachedTextHeight(bytes, generation: &generation) == 0)
            NotchLayout.storeTextHeight(71, bytes, generation: generation)
            let expected: CGFloat = count == 1024 ? 71 : 0
            precondition(NotchLayout.cachedTextHeight(bytes, generation: &generation) == expected)
        }
    }
    NotificationCenter.default.post(name: NSFont.fontSetChangedNotification, object: nil)
    #endif
} else if CommandLine.arguments.dropFirst().first == "--benchmark" {
    let clock = DispatchTime.now().uptimeNanoseconds
    var total = 0
    for i in 0..<250_000 {
        total += fitting(CGFloat(i % 1200), i % 5, i % 3, i % 8)
    }
    print(total, DispatchTime.now().uptimeNanoseconds - clock)
} else {
    let messages = [nil, "", "월간 한도", String(repeating: "long status 한글 ", count: 12)] as [String?]
    for windows in [0, 1, 2, 4, 10] {
        for groups in [0, 1, 2, 5] {
            for flags in 0..<8 {
                for n in [0, 1, 4, 11, 12, 13, 27] {
                    for cap in [-1, 0, 1, 4, 12] {
                        let compact = min(windows, n % 5)
                        let height = NotchLayout.cardHeight(windowCount: windows, groupCount: groups,
                            sessionCount: n, sessionCap: cap, statusMessage: messages[n % 4],
                            blockMessage: messages[(flags + cap + 1) % 4], hasTokenUsage: flags & 1 != 0,
                            hasTodaysTokens: flags & 2 != 0, hasAccountRow: flags & 4 != 0, compactRowCount: compact)
                        print(height.native.bitPattern)
                    }
                }
                // Change the budget by one binary64 ULP either side of each row's actual threshold.
                for n in 1...NotchLayout.sessionCeiling {
                    let threshold = NotchLayout.cardHeight(windowCount: windows, groupCount: groups,
                        sessionCount: n + 1, sessionCap: n, hasTokenUsage: flags & 1 != 0,
                        hasTodaysTokens: flags & 2 != 0, hasAccountRow: flags & 4 != 0)
                    for budget in [threshold.nextDown, threshold, threshold.nextUp] {
                        print(fitting(budget, windows, groups, flags))
                    }
                }
                for budget: CGFloat in [-1, 0, .nan, .infinity] {
                    print(fitting(budget, windows, groups, flags))
                }
            }
        }
    }
}
