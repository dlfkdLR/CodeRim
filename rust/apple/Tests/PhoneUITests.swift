import UIKit
import XCTest

@MainActor
final class PhoneUITests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch(connected: Bool = false, korean: Bool = false, options: [String] = []) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-fixture", "-AppleLanguages", korean ? "(ko)" : "(en)",
                               "-AppleLocale", korean ? "ko_KR" : "en_US"]
        if connected { app.launchArguments.append("--ui-connected") }
        app.launchArguments += options
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 30))
        return app
    }
    private func tap(_ item: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(item.waitForExistence(timeout: 10), file: file, line: line)
        if !item.isEnabled {
            XCTAssertTrue(item.wait(for: \.isEnabled, toEqual: true, timeout: 10), file: file, line: line)
        }
        item.tap()
    }
    private func dismissSettings(_ app: XCUIApplication, file: StaticString = #filePath, line: UInt = #line) {
        let done = app.buttons["done"]
        tap(done, file: file, line: line)
        // A covered dashboard can already report a missing provider and an
        // enabled toolbar button while the sheet is still sliding away.
        XCTAssertTrue(done.waitForNonExistence(timeout: 10), file: file, line: line)
        XCTAssertTrue(app.buttons["settings"].wait(for: \.isHittable, toEqual: true, timeout: 10),
                      file: file, line: line)
    }
    private func capture(_ name: String, _ app: XCUIApplication) {
        let image = XCTAttachment(screenshot: app.screenshot())
        image.name = name
        image.lifetime = .keepAlways
        add(image)
    }
    private func paste(_ value: String) {
        UIPasteboard.general.setItems([["public.utf8-plain-text": value]], options: [
            .localOnly: true, .expirationDate: Date(timeIntervalSinceNow: 60)
        ])
    }

    func testScannerAndPaste() {
        let app = launch()
        tap(app.buttons["scan"])
        XCTAssertFalse(app.textFields.firstMatch.exists)
        paste("coderim://pair?legacy=invalid")
        tap(app.buttons["pastePairingLink"])
        XCTAssertTrue(app.staticTexts["invalidPairing"].waitForExistence(timeout: 8))
        capture("Scanner", app)
        paste("CODERIM-PAIR-1\nhttps://fixture.invalid\nfixture-pairing-id\nfixture-pairing-secret")
        tap(app.buttons["pastePairingLink"])
        XCTAssertTrue(app.buttons["provider-codex"].waitForExistence(timeout: 10))
        capture("Connected", app)
    }

    func testDashboardFiltersAndDeviceScope() {
        let app = launch(connected: true)
        tap(app.buttons["provider-claude"])
        XCTAssertTrue(app.staticTexts["currentProvider"].wait(for: \.label, toEqual: "Claude Code", timeout: 10))
        tap(app.buttons["devices"])
        tap(app.buttons["device-computer-2"])
        XCTAssertTrue(app.descendants(matching: .any)["offline"].waitForExistence(timeout: 8))
        capture("OfficeOffline", app)
        tap(app.buttons["settings"])
        let toggle = app.buttons["filter-codex"]
        XCTAssertTrue(toggle.wait(for: \.isSelected, toEqual: true, timeout: 10))
        XCTAssertTrue(toggle.wait(for: \.isHittable, toEqual: true, timeout: 10))
        tap(toggle)
        XCTAssertTrue(toggle.wait(for: \.isSelected, toEqual: false, timeout: 8))
        capture("Filters", app)
        dismissSettings(app)
        XCTAssertTrue(app.buttons["provider-codex"].waitForNonExistence(timeout: 8))
        tap(app.buttons["settings"])
        tap(app.buttons["allProviders"])
        // Do not act on the old list while the preference commit and
        // replacement dashboard are still in flight.
        XCTAssertTrue(toggle.wait(for: \.isSelected, toEqual: true, timeout: 10))
        let remove = app.buttons["remove-computer-2"]
        XCTAssertTrue(remove.wait(for: \.isEnabled, toEqual: true, timeout: 10))
        XCTAssertGreaterThanOrEqual(remove.frame.width, 44)
        XCTAssertGreaterThanOrEqual(remove.frame.height, 44)
        tap(remove)
        tap(app.buttons["confirmRemove"].firstMatch)
        XCTAssertTrue(app.buttons["remove-computer-2"].waitForNonExistence(timeout: 8))
        capture("DeviceRemoved", app)
        dismissSettings(app)
        tap(app.buttons["devices"])
        let remaining = app.buttons["device-computer-1"]
        XCTAssertTrue(remaining.wait(for: \.isHittable, toEqual: true, timeout: 10))
        XCTAssertFalse(app.buttons["device-computer-2"].exists)
        capture("RemainingDeviceMenu", app)
        tap(remaining)
        XCTAssertTrue(app.descendants(matching: .any)["offline"].waitForNonExistence(timeout: 8))
        tap(app.buttons["settings"])
        XCTAssertTrue(app.buttons["remove-computer-1"].waitForExistence(timeout: 8))
        XCTAssertFalse(app.buttons["remove-computer-2"].exists)
        tap(app.buttons["signOut"])
        XCTAssertTrue(app.buttons["scan"].waitForExistence(timeout: 10))
    }

    func testKoreanDashboardAndAccountDeletion() {
        let app = launch(connected: true, korean: true)
        XCTAssertTrue(app.buttons["provider-codex"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["이 컴퓨터의 오늘 사용량"].exists)
        capture("DashboardKO", app)
        tap(app.buttons["settings"])
        tap(app.buttons["deleteAccount"])
        tap(app.buttons["confirmDelete"].firstMatch)
        XCTAssertTrue(app.buttons["scan"].waitForExistence(timeout: 10))
        capture("WelcomeKO", app)
    }

    func testFailedRemovalOffersRetryBeforeAnotherConnection() {
        let app = launch(connected: true, options: ["--ui-retry-removal"])
        tap(app.buttons["settings"])
        tap(app.buttons["signOut"])
        let retry = app.buttons["retryRemoval"]
        XCTAssertTrue(retry.wait(for: \.isHittable, toEqual: true, timeout: 10))
        XCTAssertFalse(app.buttons["scan"].exists)
        XCTAssertFalse(app.buttons["settings"].exists)
        capture("RetryRemoval", app)
        tap(retry)
        XCTAssertTrue(app.buttons["scan"].waitForExistence(timeout: 10))
        XCTAssertFalse(retry.exists)
    }

    func testLargeProviderDirectoryAndSearch() {
        let app = launch(connected: true, options: ["--ui-many-providers"])
        let directory = app.buttons["displayDirectory"]
        let cancel = app.buttons["cancelDirectory"]
        func openDirectory(file: StaticString = #filePath, line: UInt = #line) {
            XCTAssertTrue(directory.wait(for: \.isHittable, toEqual: true, timeout: 10), file: file, line: line)
            tap(directory, file: file, line: line)
            XCTAssertTrue(cancel.wait(for: \.isHittable, toEqual: true, timeout: 10), file: file, line: line)
        }
        func searchDirectory() {
            let prompt = app.searchFields["Search providers"].firstMatch
            XCTAssertTrue(prompt.wait(for: \.isHittable, toEqual: true, timeout: 20))
            XCTAssertTrue(prompt.wait(for: \.isEnabled, toEqual: true, timeout: 10))
            prompt.tap()
            // The navigation bar replaces the idle search field as it opens.
            // Its placeholder is no longer a stable selector once we type.
            let field = app.searchFields.firstMatch
            let keyboard = app.keyboards.firstMatch
            if keyboard.waitForExistence(timeout: 10) {
                // SwiftUI replaces the editor when search opens. The software
                // keyboard can accept taps before XCTest reports an AX focus
                // owner for typeText, so enter the query on its actual keys.
                let eight = keyboard.keys["8"]
                if !eight.exists {
                    let names = ["more", "123", "numbers", "More", "Numbers"] as NSArray
                    let numeric = keyboard.descendants(matching: .any).matching(
                        NSPredicate(format: "identifier IN %@ OR label IN %@", names, names)
                    ).firstMatch
                    tap(numeric)
                }
                tap(eight)
                tap(keyboard.keys["0"])
            } else {
                // A simulator with a connected hardware keyboard has no keys
                // on screen. Re-resolve the editor after the transition.
                XCTAssertTrue(field.wait(for: \.isHittable, toEqual: true, timeout: 10))
                field.tap()
                field.typeText("80")
            }
            let entered = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "80"),
                                                    object: field)
            XCTAssertEqual(XCTWaiter.wait(for: [entered], timeout: 10), .completed)
        }
        openDirectory()
        searchDirectory()
        let service = app.buttons["provider-service-80"]
        XCTAssertTrue(service.wait(for: \.isHittable, toEqual: true, timeout: 20))
        capture("Search", app)
        tap(service)
        XCTAssertTrue(app.searchFields.firstMatch.waitForNonExistence(timeout: 15))
        XCTAssertTrue(app.staticTexts["currentProvider"].wait(for: \.label, toEqual: "Service 80", timeout: 10))
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 10))
        XCTAssertTrue(app.buttons["settings"].wait(for: \.isHittable, toEqual: true, timeout: 10))
        openDirectory()
        tap(cancel)
        XCTAssertTrue(app.searchFields.firstMatch.waitForNonExistence(timeout: 15))
        XCTAssertTrue(app.buttons["settings"].wait(for: \.isHittable, toEqual: true, timeout: 10))
        XCTAssertEqual(app.staticTexts["currentProvider"].label, "Service 80")
        tap(app.buttons["settings"])
        tap(app.buttons["filterDirectory"])
        searchDirectory()
        let filter = app.buttons["filter-service-80"]
        XCTAssertTrue(filter.wait(for: \.isHittable, toEqual: true, timeout: 20))
        XCTAssertTrue(filter.wait(for: \.isSelected, toEqual: true, timeout: 10))
        tap(filter)
        XCTAssertTrue(filter.wait(for: \.isSelected, toEqual: false, timeout: 10))
        capture("SearchFilter", app)
    }

    func testNoProvidersDoesNotOfferAnEmptyActivity() {
        let app = launch(connected: true, options: ["--ui-no-providers"])
        let show = app.buttons["showActivity"]
        XCTAssertTrue(show.waitForExistence(timeout: 10))
        XCTAssertFalse(show.isEnabled)
        XCTAssertFalse(app.buttons["displayDirectory"].exists)
        capture("NoProviders", app)
    }

    func testLocalLiveActivityAndInteractiveIsland() {
        let app = launch(connected: true)
        tap(app.buttons["showActivity"])
        XCTAssertTrue(app.buttons["stopActivity"].waitForExistence(timeout: 10))
        XCUIDevice.shared.press(.home)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 10))
        let island = springboard.otherElements.matching(
            NSPredicate(format: "identifier CONTAINS %@", "WidgetRenderer-Activities")
        ).firstMatch
        XCTAssertTrue(island.waitForExistence(timeout: 30))
        // SpringBoard's transition to the compact island continues after AX
        // reports it as available, outside the application's idleness signal.
        let compact = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
            MainActor.assumeIsolated { island.frame.width > 140 }
        }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [compact], timeout: 75), .completed)
        capture("IslandCompact", springboard)
        func expand() {
            island.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).press(forDuration: 1.5)
        }
        func rendered(_ element: XCUIElement) -> Bool {
            // A cold WidgetRenderer may take a full refresh interval while
            // Xcode installs extensions. SpringBoard can collapse the island
            // during that time. Re-open it, never repeat the intent.
            for _ in 0..<5 {
                if element.waitForExistence(timeout: 10) { return true }
                guard springboard.state == .runningForeground, island.exists else { return false }
                if island.frame.height < 65 && island.frame.width > 140 { expand() }
            }
            return element.exists
        }
        expand()
        XCTAssertTrue(rendered(springboard.staticTexts["Codex"]))
        capture("IslandExpanded", springboard)
        // The extension uses the simulator's language, independent of the
        // app's -AppleLanguages launch argument.
        func button(_ english: String, _ korean: String) -> XCUIElement {
            springboard.buttons.matching(NSPredicate(format: "label == %@ OR label == %@", english, korean)).firstMatch
        }
        tap(button("Choose provider", "서비스 선택"))
        let claude = button("Show Claude Code", "Claude Code 보기")
        XCTAssertTrue(rendered(claude))
        capture("IslandPicker", springboard)
        tap(claude)
        // The chooser also has a Claude Code text node. Wait for Claude's
        // actual quota, then assert the picker has closed before capturing.
        XCTAssertTrue(rendered(springboard.staticTexts["51%"]))
        XCTAssertTrue(rendered(springboard.staticTexts["Claude Code"]))
        XCTAssertFalse(claude.exists)
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 3))
        capture("IslandClaude", springboard)
        app.activate()
        XCTAssertTrue(app.staticTexts["currentProvider"].wait(for: \.label, toEqual: "Claude Code", timeout: 20))
        tap(app.buttons["stopActivity"])
        XCTAssertTrue(app.buttons["showActivity"].waitForExistence(timeout: 10))
    }
}
