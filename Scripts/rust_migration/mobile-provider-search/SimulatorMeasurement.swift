import XCTest

/// App-process CPU for typing into the real provider picker on the iOS Simulator.
final class ProviderSearchMeasurement: XCTestCase {
  @MainActor func testSearch() {
    // Every timing sample starts with the search field cleared by the previous sample.
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = ["--ui-settings", "-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
    app.launch()
    XCTAssertTrue(app.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)).press(
      forDuration: 0.05,
      thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45)))
    app.buttons["island-showing"].tap()
    func capture(_ name: String) {
      Thread.sleep(forTimeInterval: 0.75)
      let attachment = XCTAttachment(screenshot: app.screenshot())
      attachment.name = name
      attachment.lifetime = .keepAlways
      add(attachment)
    }
    capture("settled-provider-list")
    let field = app.searchFields.firstMatch
    field.tap()
    let opts = XCTMeasureOptions()
    opts.iterationCount = 7
    opts.invocationOptions = [.manuallyStart, .manuallyStop]
    var capturedResult = false
    measure(metrics: [XCTCPUMetric(application: app), XCTClockMetric()], options: opts) {
      startMeasuring()
      field.typeText("Service 80")
      let result = app.buttons["show-provider-service-80"]
      XCTAssertTrue(result.waitForExistence(timeout: 3))
      stopMeasuring()
      XCTAssertEqual(result.label, "Service 80")
      if !capturedResult {
        capture("settled-provider-match")
        capturedResult = true
      }
      let clear = field.buttons.firstMatch
      XCTAssertTrue(clear.exists)
      clear.tap()
      XCTAssertTrue(app.buttons["show-provider-codex"].waitForExistence(timeout: 3),
                    "Tapping Clear did not restore the unfiltered Codex row. See the XCTest accessibility hierarchy.")
    }
    let missingQuery = "no-such-provider"
    field.typeText(missingQuery)
    let emptyHeading = app.staticTexts["No Results for “\(missingQuery)”"]
    XCTAssertTrue(emptyHeading.waitForExistence(timeout: 3))
    XCTAssertEqual(app.searchFields["Find a service"].value as? String, missingQuery)
    let providerRows = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "show-provider-"))
    XCTAssertFalse(providerRows.firstMatch.exists)
    capture("settled-no-provider")
  }

  @MainActor func testSelectionTraits() {
    let app = XCUIApplication()
    app.launchArguments = ["--ui-settings", "-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
    app.launch()
    XCTAssertTrue(app.staticTexts["Personal Mac"].waitForExistence(timeout: 10))
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)).press(
      forDuration: 0.05,
      thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45)))
    let showing = app.buttons["island-showing"]
    showing.tap()
    let codex = app.buttons["show-provider-codex"]
    let claude = app.buttons["show-provider-claude"]
    XCTAssertTrue(codex.waitForExistence(timeout: 5))
    XCTAssertEqual(codex.label, "Codex")
    XCTAssertTrue(codex.isEnabled)
    XCTAssertTrue(codex.isSelected)
    XCTAssertFalse(claude.isSelected)
    let ready = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
      claude.exists && claude.isEnabled && claude.isHittable
    }, object: nil)
    func attachState(_ name: String) {
      let tree = XCTAttachment(string: app.debugDescription)
      tree.name = name + "-tree"
      tree.lifetime = .keepAlways
      add(tree)
      let screen = XCTAttachment(screenshot: app.screenshot())
      screen.name = name + "-screen"
      screen.lifetime = .keepAlways
      add(screen)
    }
    guard XCTWaiter.wait(for: [ready], timeout: 5) == .completed else {
      attachState("provider-target-unavailable")
      XCTFail("Claude did not become an enabled, hittable provider")
      return
    }
    attachState("before-provider-selection")
    claude.tap()
    guard showing.waitForExistence(timeout: 5) else {
      attachState("provider-selection-did-not-dismiss")
      XCTFail("The picker did not return to Settings after one tap on Claude")
      return
    }
    showing.tap()
    XCTAssertTrue(claude.waitForExistence(timeout: 5))
    XCTAssertTrue(claude.isSelected)
    XCTAssertFalse(codex.isSelected)
    let attachment = XCTAttachment(string: claude.debugDescription + "\n" + codex.debugDescription)
    attachment.name = "accessible-provider-selection"
    attachment.lifetime = .keepAlways
    add(attachment)
  }
}
