import UIKit
import XCTest

final class MobileUITests: XCTestCase {
    @MainActor
    func testScannerRejectsLegacyPairingURLsWithoutOpeningAnEnrollment() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-scanner"] // Isolated scanner; no Keychain restore, relay or ActivityKit actions.
        UIPasteboard.general.string = "coderim://pair?r=https://relay.example.com&i=" + String(repeating: "i", count: 43) + "&s=" + String(repeating: "s", count: 43)
        app.launch()
        let paste = app.buttons["pastePairingLink"]
        XCTAssertTrue(paste.waitForExistence(timeout: 10))
        XCTAssertFalse(app.textFields.firstMatch.exists)
        paste.tap()
        XCTAssertTrue(app.staticTexts["That is not a CodeRim pairing code."].waitForExistence(timeout: 5))
        XCTAssertTrue(paste.exists)
        XCTAssertFalse(app.staticTexts["CodeRim opens and connects on its own."].exists)
        app.terminate()
    }

    @MainActor
    func testSettingsAndRealDynamicIslandPresentation() throws {
        let app = XCUIApplication()
        app.launchArguments = ["-AppleLanguages", "(ko)", "-AppleLocale", "ko_KR"]
        app.launch()
        XCTAssertTrue(app.buttons["Scan QR code"].waitForExistence(timeout: 10))
        let scan = app.buttons["Scan QR code"]
        XCTAssertTrue(scan.exists)
        XCTAssertFalse(app.staticTexts["Could not save the connection details to Keychain."].exists)
        attach("settings", app.screenshot())
        if !scan.isHittable { app.swipeUp() }
        scan.tap()
        // Simulator enrollment uses pasted pairing codes because it has no camera.
        XCTAssertFalse(app.textFields.firstMatch.exists)
        UIPasteboard.general.string = "coderim://pair?r=http://example.com"
        let paste = app.buttons["pastePairingLink"]
        XCTAssertTrue(paste.waitForExistence(timeout: 5))
        paste.tap()
        XCTAssertTrue(app.staticTexts["That is not a CodeRim pairing code."].waitForExistence(timeout: 5))
        attach("settings-scanner", app.screenshot())
        app.terminate()
        app.launchArguments += ["--ui-preview"]
        app.launch()
        XCTAssertTrue(app.staticTexts["CodeRim · UI Preview"].waitForExistence(timeout: 10))
        attach("live-and-offline-views", app.screenshot())
        app.buttons["Start sample Live Activity"].tap()
        XCTAssertTrue(app.staticTexts["Sample started · Go Home to view the Island"].waitForExistence(timeout: 10))
        XCUIDevice.shared.press(.home)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 1.2) // SpringBoard transition is outside app idleness.
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.035)).press(forDuration: 1.5)
        XCTAssertTrue(springboard.staticTexts["Codex"].waitForExistence(timeout: 10), "The system Dynamic Island must actually render the extension")
        Thread.sleep(forTimeInterval: 1.0)
        XCTAssertTrue(springboard.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Today on this device:")).firstMatch.exists)
        attach("dynamic-island-expanded", springboard.screenshot())
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)).tap()
        let collapsed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: springboard.staticTexts["Codex"])
        XCTAssertEqual(XCTWaiter.wait(for: [collapsed], timeout: 10), .completed)
        Thread.sleep(forTimeInterval: 1.5) // Allow the system collapse animation to finish before capture.
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 3))
        attach("dynamic-island-compact", springboard.screenshot())
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.035)).press(forDuration: 1.5)
        XCTAssertTrue(springboard.staticTexts["Codex"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["1 of 2"].exists)
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Show Claude"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 1.5) // Allow the detail-to-picker transition to finish.
        attach("island-provider-picker", springboard.screenshot())
        springboard.buttons["Show Claude"].tap()
        XCTAssertTrue(springboard.buttons["Choose provider"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["Claude"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 3), "Navigation must not open Settings")
        Thread.sleep(forTimeInterval: 2.2) // WidgetKit numeric/content transition can outlive AX readiness.
        XCTAssertTrue(springboard.staticTexts["2 of 2"].exists)
        attach("dynamic-island-claude", springboard.screenshot())
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Show Codex"].waitForExistence(timeout: 10))
        springboard.buttons["Show Codex"].tap()
        XCTAssertTrue(springboard.buttons["Choose provider"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["Codex"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["1 of 2"].exists)
        springboard.buttons["Next device"].tap()
        XCTAssertTrue(springboard.staticTexts["Work PC"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 2.2)
        attach("dynamic-island-windows", springboard.screenshot())
    }
    @MainActor
    func testHomeScreenOffersToPairWhenEmptyAndShowsTheRelayNotice() throws {
        let empty = XCUIApplication()
        empty.launchArguments = ["--ui-settings", "--ui-dashboard", "--ui-empty-settings"]
        empty.launch()
        XCTAssertTrue(empty.buttons["dashboard-scan"].waitForExistence(timeout: 10))
        XCTAssertFalse(empty.staticTexts["Tasks"].exists, "There is nothing to count with no computer")
        empty.buttons["dashboard-scan"].tap()
        XCTAssertTrue(empty.navigationBars["Scan QR code"].waitForExistence(timeout: 5))
        empty.terminate()

        let busy = XCUIApplication()
        busy.launchArguments = ["--ui-settings", "--ui-dashboard", "--ui-notice"]
        busy.launch()
        XCTAssertTrue(busy.otherElements["dashboard-relay-notice"].waitForExistence(timeout: 10)
                      || busy.staticTexts["The CodeRim relay is busy today, so updates arrive less often."].waitForExistence(timeout: 2))
        XCTAssertTrue(busy.staticTexts["Tasks"].exists)
    }

    @MainActor
    func testIdleDashboardKeepsUsageAndLetsThePersonChooseAComputer() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings", "--ui-dashboard", "--ui-idle-usage"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Nothing running"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["68% left"].exists, "Remaining usage must be visible with no active task")
        attach("dashboard-idle-usage", app.screenshot())
        let picker = app.buttons["dashboard-computer-picker"]
        XCTAssertTrue(picker.exists)
        picker.tap()
        XCTAssertTrue(app.navigationBars["Choose computer"].waitForExistence(timeout: 5))
        app.buttons["show-device-pc"].tap()
        XCTAssertTrue(app.buttons["dashboard-computer-picker"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Work PC"].exists)
    }

    @MainActor
    func testStaleLocalUsageWithNoQuotaExplainsHiddenTokens() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings", "--ui-dashboard", "--ui-idle-usage", "--ui-stale-local-usage"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Usage needs a refresh"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "117")).firstMatch.exists)
        XCTAssertFalse(app.staticTexts["Today on Personal Mac"].exists)
        attach("dashboard-stale-local-usage", app.screenshot())
    }

    @MainActor
    func testDashboardFreshnessChangesAndRestartsAfterDeviceSelection() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings", "--ui-dashboard", "--ui-idle-usage", "--ui-start-dashboard-on-tap"]
        app.launch()
        // The first freshness label lasts five seconds. Start the real fixture restore once XCTest can observe it.
        let start = app.buttons["start-sample-dashboard"]
        XCTAssertTrue(start.waitForExistence(timeout: 8))
        start.tap()
        let recent = app.staticTexts["Relay checked just now"]
        // The label lasts only five seconds. Probe immediately after each tap
        // and count the initial accessibility query against the same timeout.
        func showsRecentCheck() -> Bool {
            let clock = ProcessInfo.processInfo
            let deadline = clock.systemUptime + 8
            if !recent.exists {
                let remaining = deadline - clock.systemUptime
                guard remaining > 0, recent.waitForExistence(timeout: remaining) else { return false }
            }
            return clock.systemUptime <= deadline
        }

        let elapsed = app.staticTexts.containing(NSPredicate(format: "label MATCHES %@", "Relay checked [0-9]+s ago")).firstMatch
        XCTAssertTrue(showsRecentCheck())
        XCTAssertTrue(elapsed.waitForExistence(timeout: 12))
        app.buttons["dashboard-computer-picker"].tap()
        app.buttons["show-device-pc"].tap()
        XCTAssertTrue(showsRecentCheck())
        XCTAssertTrue(elapsed.waitForExistence(timeout: 12))
    }

    @MainActor
    func testAComputerCanBeDisconnectedFromAVisibleMenu() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings", "--ui-versioned-devices"]
        app.launch()
        let options = app.buttons["device-options-mac"]
        guard options.waitForExistence(timeout: 15), app.state == .runningForeground,
              options.label == "Options for Personal Mac", options.isEnabled, options.isHittable else {
            return XCTFail("Personal Mac options are not ready for a tap")
        }
        options.tap()
        let action = app.buttons["Disconnect Personal Mac"]
        guard action.waitForExistence(timeout: 5), action.isEnabled, action.isHittable else {
            attach("missing-disconnect-menu", app.screenshot())
            return XCTFail("The visible menu did not offer Disconnect Personal Mac")
        }
        action.tap()
        let title = app.staticTexts["Disconnect this device?"]
        let confirm = app.sheets["Disconnect this device?"].buttons["Disconnect"]
        guard title.waitForExistence(timeout: 5), confirm.exists, confirm.isEnabled, confirm.isHittable else {
            attach("missing-device-confirmation", app.screenshot())
            return XCTFail("Expected the device confirmation with a Disconnect button")
        }

        // SwiftUI can present a popover with a named dismissal region instead of a Cancel button.
        let cancel = app.buttons["Cancel"]
        let dismiss = app.otherElements["PopoverDismissRegion"]
        if cancel.waitForExistence(timeout: 2) {
            guard cancel.isEnabled, cancel.isHittable else { return XCTFail("Cancel is not available") }
            cancel.tap()
            XCTAssertTrue(cancel.waitForNonExistence(timeout: 5))
        } else {
            guard app.popovers.count == 1, dismiss.exists, dismiss.label == "dismiss popup",
                  dismiss.isHittable else {
                attach("missing-device-cancellation", app.screenshot())
                return XCTFail("Expected Cancel or the popover dismissal control")
            }
            dismiss.tap()
            XCTAssertTrue(dismiss.waitForNonExistence(timeout: 5))
        }
        XCTAssertTrue(title.waitForNonExistence(timeout: 5))
        XCTAssertFalse(confirm.exists)
        XCTAssertTrue(options.isHittable)
        XCTAssertTrue(app.buttons["device-options-pc"].isHittable)

        // A sheet can cover the list even while both buttons report as hittable.
        let scanner = app.navigationBars["Scan QR code"]
        let paste = app.buttons["pastePairingLink"]
        attach("device-cancelled", app.screenshot())
        guard !scanner.exists, !paste.exists else {
            return XCTFail("Cancelling the disconnect opened the pairing scanner")
        }
        options.tap()
        let reopened = action.waitForExistence(timeout: 5)
        attach("device-menu-reopened", app.screenshot())
        XCTAssertFalse(scanner.exists)
        XCTAssertFalse(paste.exists)
        XCTAssertTrue(reopened && action.isEnabled && action.isHittable,
                      "Could not reopen Disconnect Personal Mac after cancellation")

        action.tap()
        guard title.waitForExistence(timeout: 5), confirm.exists, confirm.isEnabled, confirm.isHittable else {
            return XCTFail("The reopened Mac menu did not offer confirmation")
        }
        confirm.tap()
        let pc = app.buttons["device-options-pc"]
        guard title.waitForNonExistence(timeout: 5), options.waitForNonExistence(timeout: 5),
              !app.buttons["settings-computer-picker"].exists,
              pc.exists, pc.label == "Options for Work PC", pc.isEnabled, pc.isHittable else {
            attach("unexpected-disconnect-result", app.screenshot())
            return XCTFail("Expected only Work PC after confirming the Mac disconnect")
        }
        attach("device-disconnected", app.screenshot())
        pc.tap()
        let remaining = app.buttons["Disconnect Work PC"]
        XCTAssertTrue(remaining.waitForExistence(timeout: 5) && remaining.isEnabled && remaining.isHittable,
                      "The remaining computer's menu is no longer usable")
    }

    @MainActor
    func testRestoredDuplicateIDsKeepBothNamedMenusAndPreventAnAmbiguousDisconnect() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings", "--ui-restored-device-ids"]
        app.launch()
        app.buttons["settings-computer-picker"].tap()
        let warning = app.staticTexts["Two computers share a saved ID. Update the relay to choose between them."]
        XCTAssertTrue(warning.waitForExistence(timeout: 8))
        let rows = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "show-device.restored."))
        XCTAssertEqual(rows.count, 2)
        XCTAssertFalse(rows.element(boundBy: 0).isEnabled)
        XCTAssertFalse(rows.element(boundBy: 1).isEnabled)
        app.navigationBars.buttons["Settings"].tap()
        for name in ["Personal Mac", "Work PC"] {
            let options = app.buttons.matching(NSPredicate(format: "label == %@", "Options for " + name)).firstMatch
            guard options.waitForExistence(timeout: 10), options.isHittable else {
                return XCTFail("Cannot open options for \(name)")
            }
            options.tap()
            let action = app.buttons["Disconnect " + name]
            guard action.waitForExistence(timeout: 5), action.isHittable else {
                return XCTFail("Missing or blocked disconnect action for \(name)")
            }
            if name == "Personal Mac" {
                // Anchor the outside tap to the open menu. The list beneath it can
                // expose both buttons to accessibility while still blocking touches.
                let top = action.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0))
                top.withOffset(CGVector(dx: 0, dy: -44)).tap()
                guard action.waitForNonExistence(timeout: 5) else {
                    return XCTFail("Personal Mac menu stayed open")
                }
            } else {
                action.tap()
                app.buttons["Disconnect"].tap()
            }
        }
        let notice = app.staticTexts["Two computers share a saved ID. Update the relay before disconnecting either one."]
        for _ in 0..<6 where !notice.isHittable { app.swipeUp() }
        XCTAssertTrue(notice.waitForExistence(timeout: 8))
    }

    @MainActor
    func testExpandedQuotaBoundariesOfflineAndUnknownStates() throws {
        let app = XCUIApplication()
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_GB"]
        app.launch()
        XCTAssertTrue(app.buttons["Scan QR code"].waitForExistence(timeout: 10))
        for scenario in ["low", "full", "offline", "unknown", "denied", "auth-working", "unpaired", "generic", "user-content"] {
            app.terminate()
            app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_GB", "--ui-preview", "--ui-\(scenario)"]
            app.launch()
            XCTAssertTrue(app.staticTexts["CodeRim · UI Preview"].waitForExistence(timeout: 10))
            XCTAssertTrue(app.buttons["Start sample Live Activity"].waitForExistence(timeout: 10))
            app.buttons["Start sample Live Activity"].tap()
            XCTAssertTrue(app.staticTexts["Sample started · Go Home to view the Island"].waitForExistence(timeout: 10))
            XCUIDevice.shared.press(.home)
            XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 10))
            Thread.sleep(forTimeInterval: 1.2)
            springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.035)).press(forDuration: 1.5)
            let expected = ["low": "Working", "full": "Idle", "offline": "Offline", "unknown": "Sign in required", "unpaired": "Connect a computer", "denied": "Check permissions", "auth-working": "Working", "generic": "Working", "user-content": "Needs input"][scenario]!
            XCTAssertTrue(springboard.staticTexts[expected].waitForExistence(timeout: 10))
            if scenario == "low" {
                XCTAssertTrue(springboard.staticTexts["2 other tasks"].exists)
                XCTAssertTrue(springboard.buttons["Choose provider"].isHittable)
                XCTAssertTrue(springboard.buttons["Next device"].isHittable)
            } else if scenario == "full" {
                XCTAssertTrue(springboard.otherElements.matching(NSPredicate(format: "label CONTAINS %@", "100 percent remaining")).firstMatch.exists
                    || springboard.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "100 percent remaining")).firstMatch.exists)
            } else if scenario == "generic" {
                XCTAssertTrue(springboard.staticTexts["Nova"].exists)
                XCTAssertTrue(springboard.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "tokens (partial)")).firstMatch.exists)
            } else if scenario == "user-content" {
                XCTAssertTrue(springboard.staticTexts["내 작업 Mac"].exists)
                XCTAssertTrue(springboard.staticTexts["아이폰 앱 검토 결과 확인"].exists)
            } else {
                if scenario == "auth-working" {
                    XCTAssertTrue(springboard.staticTexts["Sign in required"].exists)
                    XCTAssertTrue(springboard.staticTexts["Review the iPhone app"].exists)
                }
                let previousQuota = NSPredicate(format: "label CONTAINS %@", "68 percent remaining")
                XCTAssertFalse(springboard.staticTexts["68%"].exists
                    || springboard.staticTexts.matching(previousQuota).firstMatch.exists
                    || springboard.otherElements.matching(previousQuota).firstMatch.exists,
                    "Stale or unknown quota must not look current")
            }
            Thread.sleep(forTimeInterval: 0.6)
            attach("dynamic-island-\(scenario)", springboard.screenshot())
            app.terminate()
        }
    }
    @MainActor
    func testSetupAppearanceAndProviderDiscovery() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-dark"]
        app.launch()
        XCTAssertTrue(app.buttons["Scan QR code"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 2) // UIWindow appearance transition can outlive AX readiness.
        attach("welcome-dark", app.screenshot())
        app.terminate()
        app.launchArguments = ["--ui-large-text"]
        app.launch()
        XCTAssertTrue(app.buttons["Scan QR code"].waitForExistence(timeout: 10))
        attach("welcome-large-text", app.screenshot())
        app.swipeUp()
        XCTAssertTrue(app.buttons["Scan QR code"].isHittable)
        attach("welcome-large-text-connect", app.screenshot())
        app.terminate()
        app.launchArguments = ["--ui-settings", "--ui-empty-settings"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Bring your computer along."].waitForExistence(timeout: 10))
        attach("settings-empty", app.screenshot())
        app.buttons["Add a computer"].tap()
        XCTAssertTrue(app.navigationBars["Scan QR code"].waitForExistence(timeout: 5))
        attach("settings-pairing", app.screenshot())
        app.buttons["Cancel"].tap()
        app.swipeUp()
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Providers")).firstMatch.tap()
        XCTAssertTrue(app.staticTexts["No services yet"].waitForExistence(timeout: 5))
        attach("providers-empty", app.screenshot())
        app.terminate()
        app.launchArguments = ["--ui-settings"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
        attach("settings-connected", app.screenshot())
        app.swipeUp()
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Providers")).firstMatch.tap()
        XCTAssertTrue(app.switches["Codex"].waitForExistence(timeout: 5))
        attach("providers", app.screenshot())
        let codex = app.switches["provider-toggle-codex"].firstMatch
        let selected = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "1"), object: codex)
        XCTAssertEqual(XCTWaiter.wait(for: [selected], timeout: 5), .completed)
        codex.switches.firstMatch.tap()
        let deselected = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "0"), object: codex)
        XCTAssertEqual(XCTWaiter.wait(for: [deselected], timeout: 5), .completed)
        app.searchFields.firstMatch.tap()
        app.searchFields.firstMatch.typeText("Service 80")
        XCTAssertTrue(app.switches["provider-toggle-service-80"].firstMatch.waitForExistence(timeout: 5))
        attach("providers-search", app.screenshot())
        let search = app.searchFields.firstMatch
        search.buttons.firstMatch.tap()
        search.typeText("No matching service")
        XCTAssertTrue(app.staticTexts["No Results for “No matching service”"].waitForExistence(timeout: 5))
        attach("providers-no-results", app.screenshot())
        app.terminate()
        app.launchArguments = ["--ui-settings", "--ui-no-services"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
        app.swipeUp()
        XCTAssertFalse(app.buttons["Show now"].isEnabled)
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Providers")).firstMatch.tap()
        XCTAssertTrue(app.staticTexts["Open CodeRim on a connected computer and check its services."].waitForExistence(timeout: 5))
        attach("providers-waiting-for-computer", app.screenshot())
        app.navigationBars.buttons.firstMatch.tap()
        app.swipeUp()
        XCTAssertTrue(app.buttons["Disconnect this iPhone"].exists)
        XCTAssertFalse(app.buttons["Disconnect this iPhone"].isEnabled)
    }
    @MainActor
    func testChooseFirstProviderAndSearchLongList() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-settings"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45)))
        let showing = app.buttons["island-showing"]
        XCTAssertTrue(showing.waitForExistence(timeout: 5))
        attach("choice-settings", app.screenshot())
        showing.tap()
        XCTAssertTrue(app.navigationBars["Show in Island"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["show-provider-codex"].exists)
        attach("choice-list", app.screenshot())
        app.buttons["show-provider-claude"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        XCTAssertTrue(showing.label.contains("Claude"))
        attach("choice-claude", app.screenshot())
        showing.tap()
        app.searchFields.firstMatch.tap()
        app.searchFields.firstMatch.typeText("Service 80")
        XCTAssertTrue(app.buttons["show-provider-service-80"].waitForExistence(timeout: 5))
        attach("choice-search", app.screenshot())
        app.buttons["show-provider-service-80"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        XCTAssertTrue(showing.label.contains("Service 80"))
        showing.tap()
        app.searchFields.firstMatch.tap()
        app.searchFields.firstMatch.typeText("Service 80")
        XCTAssertTrue(app.buttons["show-provider-service-80"].waitForExistence(timeout: 5))
        app.terminate()
        app.launchArguments = ["--ui-settings", "--ui-empty-settings"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Bring your computer along."].waitForExistence(timeout: 10))
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45)))
        app.buttons["island-showing"].tap()
        XCTAssertTrue(app.staticTexts["No services to show"].waitForExistence(timeout: 5))
        attach("choice-empty", app.screenshot())
    }
    @MainActor
    func testHundredProvidersQuickAccessPinsAndRangeNavigation() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-preview", "--ui-many-providers"]
        app.launch()
        XCTAssertTrue(app.buttons["Start sample Live Activity"].waitForExistence(timeout: 10))
        app.buttons["Start sample Live Activity"].tap()
        XCTAssertTrue(app.staticTexts["Sample started · Go Home to view the Island"].waitForExistence(timeout: 10))
        XCUIDevice.shared.press(.home)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 1.2)
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.035)).press(forDuration: 1.5)
        XCTAssertTrue(springboard.buttons["Choose provider"].waitForExistence(timeout: 10))
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Pin Codex"].waitForExistence(timeout: 10))
        springboard.buttons["Pin Codex"].tap()
        XCTAssertTrue(springboard.buttons["Unpin Codex"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 1)
        attach("scale-quick-access", springboard.screenshot())
        springboard.buttons["All providers"].tap()
        XCTAssertTrue(springboard.buttons["provider-group-2"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 1)
        attach("scale-all-100", springboard.screenshot())
        for path in ["2", "2.1", "2.1.0", "2.1.0.1"] {
            XCTAssertTrue(springboard.buttons["provider-group-" + path].waitForExistence(timeout: 10))
            springboard.buttons["provider-group-" + path].tap()
        }
        XCTAssertTrue(springboard.buttons["Show Service 83"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 1)
        attach("scale-range-leaf", springboard.screenshot())
        springboard.buttons["Show Service 83"].tap()
        XCTAssertTrue(springboard.buttons["Choose provider"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["83 of 100"].exists)
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Show Codex"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.buttons["Show Service 83"].exists)
        springboard.buttons["Pin Service 83"].tap()
        XCTAssertTrue(springboard.buttons["Unpin Service 83"].waitForExistence(timeout: 10))
        springboard.buttons["Unpin Service 83"].tap()
        XCTAssertTrue(springboard.buttons["Pin Service 83"].waitForExistence(timeout: 10))
        springboard.buttons["Pin Service 83"].tap()
        XCTAssertTrue(springboard.buttons["Unpin Service 83"].waitForExistence(timeout: 10))
        Thread.sleep(forTimeInterval: 1)
        attach("scale-pinned-recent", springboard.screenshot())
        springboard.buttons["All providers"].tap()
        XCTAssertTrue(springboard.buttons["provider-group-0"].waitForExistence(timeout: 10))
        springboard.buttons["provider-group-0"].tap()
        XCTAssertTrue(springboard.buttons["provider-group-0.0"].waitForExistence(timeout: 10))
        springboard.buttons["Back to providers"].tap()
        XCTAssertTrue(springboard.buttons["provider-group-2"].waitForExistence(timeout: 10))
        springboard.buttons["Back to providers"].tap()
        XCTAssertTrue(springboard.buttons["Show Service 83"].waitForExistence(timeout: 10))
        springboard.buttons["Close provider picker"].tap()
        XCTAssertTrue(springboard.buttons["Choose provider"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.staticTexts["83 of 100"].exists)
        springboard.buttons["Next device"].tap()
        XCTAssertTrue(springboard.staticTexts["Work PC"].waitForExistence(timeout: 10))
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Pin Service 83"].waitForExistence(timeout: 10))
        springboard.buttons["Next device"].tap()
        XCTAssertTrue(springboard.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
        springboard.buttons["Choose provider"].tap()
        XCTAssertTrue(springboard.buttons["Unpin Service 83"].waitForExistence(timeout: 10))
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 3))
        XCTAssertEqual(app.state, .runningBackground)
    }
    @MainActor private func attach(_ name: String, _ screenshot: XCUIScreenshot) {
        let attachment = XCTAttachment(screenshot: screenshot); attachment.name = name; attachment.lifetime = .keepAlways; add(attachment)
    }
}
