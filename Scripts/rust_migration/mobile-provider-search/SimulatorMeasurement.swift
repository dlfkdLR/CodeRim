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
    func capture(_ name: String, afterSettling observe: () -> Void = {}) {
      Thread.sleep(forTimeInterval: 0.75)
      observe()
      let attachment = XCTAttachment(screenshot: app.screenshot())
      attachment.name = name
      attachment.lifetime = .keepAlways
      add(attachment)
    }
    // Require the same usable, unfiltered list in both journeys before taking a frame.
    let problem = initialSelectionProblem(codex: app.buttons["show-provider-codex"],
                                          claude: app.buttons["show-provider-claude"])
    capture("settled-provider-list")
    if let problem {
      let tree = XCTAttachment(string: app.debugDescription)
      tree.name = "provider-search-unavailable-tree"
      tree.lifetime = .keepAlways
      add(tree)
      XCTFail(problem)
      return
    }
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
      let clear = field.buttons.firstMatch
      if !capturedResult {
        let ready = NSPredicate { _, _ in
          guard let button = try? clear.snapshot() else { return false }
          return button.label == "Clear text" && button.isEnabled && clear.isHittable
        }
        var clearReady = false
        capture("settled-provider-match") {
          // Try the live query immediately. Charge that query and any later
          // XCTest polling to the same three-second readiness deadline.
          let clock = ProcessInfo.processInfo
          let deadline = clock.systemUptime + 3
          if !ready.evaluate(with: nil) {
            let condition = XCTNSPredicateExpectation(predicate: ready, object: nil)
            let remaining = deadline - clock.systemUptime
            guard remaining > 0,
                  XCTWaiter.wait(for: [condition], timeout: remaining) == .completed else { return }
          }
          clearReady = clock.systemUptime <= deadline
        }
        XCTAssertTrue(clearReady, "The filtered search field did not present an enabled, hittable Clear button")
        capturedResult = true
      }
      XCTAssertTrue(clear.exists)
      clear.tap()
      XCTAssertTrue(restoredAfterClear(app.buttons["show-provider-codex"]),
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

  @MainActor private func restoredAfterClear(_ row: XCUIElement) -> Bool {
    // The Clear tap already waits for the app to idle. Check the row now,
    // charging the live query and any subsequent wait to the same deadline.
    let clock = ProcessInfo.processInfo
    let deadline = clock.systemUptime + 3
    if !row.exists {
      let remaining = deadline - clock.systemUptime
      guard remaining > 0, row.waitForExistence(timeout: remaining) else { return false }
    }
    return clock.systemUptime <= deadline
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
    if let problem = initialSelectionProblem(codex: codex, claude: claude) {
      attachState("provider-target-unavailable")
      XCTFail(problem)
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

  @MainActor private func initialSelectionProblem(codex: XCUIElement, claude: XCUIElement) -> String? {
    guard codex.waitForExistence(timeout: 5) else { return "Missing Codex row" }
    let label = codex.label
    guard label == "Codex" else { return "Expected Codex, found \(label)" }
    guard codex.isEnabled else { return "Codex is disabled" }
    guard codex.isSelected else { return "Codex is not selected initially" }
    guard claude.exists else { return "Missing Claude row" }
    guard !claude.isSelected else { return "Claude is already selected" }
    let ready = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
      claude.exists && claude.isEnabled && claude.isHittable
    }, object: nil)
    guard XCTWaiter.wait(for: [ready], timeout: 5) == .completed else {
      return "Claude did not become an enabled, hittable provider"
    }
    return nil
  }
}
