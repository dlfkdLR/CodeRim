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
    var clearAttempt = 0
    measure(metrics: [XCTCPUMetric(application: app), XCTClockMetric()], options: opts) {
      startMeasuring()
      field.typeText("Service 80")
      let result = app.buttons["show-provider-service-80"]
      XCTAssertTrue(result.waitForExistence(timeout: 3))
      stopMeasuring()
      XCTAssertEqual(result.label, "Service 80")
      let clear = field.buttons.firstMatch
      if !capturedResult {
        // The native toolbar contains the search field in all three builds.
        // Limit the readiness traversal without changing the measured typing.
        let search = app.toolbars.firstMatch.searchFields["Find a service"]
        let enabledClear = search.buttons.matching(
          NSPredicate(format: "label == %@ AND enabled == YES", "Clear text")
        ).firstMatch
        let ready = NSPredicate { _, _ in enabledClear.isHittable }
        var clearReady = false
        var failureTiming = ""
        capture("settled-provider-match") {
          // Include the first live hit test and any polling in the same deadline.
          let clock = ProcessInfo.processInfo
          let start = clock.systemUptime
          let deadline = start + 3
          let firstHit = ready.evaluate(with: nil)
          let queried = clock.systemUptime
          var found = firstHit
          if !firstHit && queried < deadline {
            let condition = XCTNSPredicateExpectation(predicate: ready, object: nil)
            let remaining = deadline - clock.systemUptime
            found = remaining > 0 && XCTWaiter.wait(for: [condition], timeout: remaining) == .completed
          }
          let finished = clock.systemUptime
          clearReady = found && finished <= deadline
          if !clearReady {
            failureTiming = "firstHit=\(firstHit) querySeconds=\(queried - start) "
              + "found=\(found) totalSeconds=\(finished - start)"
          }
        }
        XCTAssertTrue(clearReady, "The filtered search field did not present an enabled, hittable Clear button. \(failureTiming)")
        // The scoped readiness query and the original tap must identify the same field.
        XCTAssertEqual(app.searchFields.count, 1, "Expected a single provider search field")
        // A second button must not let the filtered query validate a different tap target.
        XCTAssertEqual(field.buttons.count, 1, "Expected Clear to be the only search field button")
        XCTAssertTrue(enabledClear.exists, "Clear disappeared or became disabled during capture")
        capturedResult = true
      }
      XCTAssertTrue(clear.exists)
      clearAttempt += 1
      clear.tap()
      XCTAssertTrue(appears(app.buttons["show-provider-codex"], within: 3, trace: ("Clear", clearAttempt)),
                    "Tapping Clear did not restore the unfiltered Codex row. See the XCTest accessibility hierarchy.")
    }
    let missingQuery = "no-such-provider"
    field.typeText(missingQuery)
    let emptyHeading = app.staticTexts["No Results for “\(missingQuery)”"]
    XCTAssertTrue(appears(emptyHeading, within: 3, trace: ("Empty results", 1)))
    XCTAssertEqual(app.searchFields["Find a service"].value as? String, missingQuery)
    let providerRows = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "show-provider-"))
    XCTAssertFalse(providerRows.firstMatch.exists)
    capture("settled-no-provider")
  }

  // Outside the timed search, query immediately and charge both the query
  // and any remaining XCTest wait to the same deadline.
  @MainActor private func appears(_ element: XCUIElement, within timeout: TimeInterval,
                                  trace: (phase: String, attempt: Int)? = nil) -> Bool {
    let clock = ProcessInfo.processInfo
    let start = clock.systemUptime
    let deadline = start + timeout
    let present = element.exists
    let queried = clock.systemUptime
    let remaining = deadline - queried
    let waited = !present && remaining > 0
    let found = present || (waited && element.waitForExistence(timeout: remaining))
    let finished = waited ? clock.systemUptime : queried
    if found && finished <= deadline { return true }

    // Report only after the failed verdict. Another accessibility query could
    // hide whether the initial lookup alone exhausted the deadline.
    if let trace {
      print("\(trace.phase) attempt \(trace.attempt) lookup failed with budget \(timeout)s. "
        + "exists=\(present) querySeconds=\(queried - start) remainingSeconds=\(remaining) "
        + "waited=\(waited) found=\(found) totalSeconds=\(finished - start)")
    }
    return false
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
    guard appears(showing, within: 5) else {
      attachState("provider-selection-did-not-dismiss")
      XCTFail("The picker did not return to Settings after one tap on Claude")
      return
    }
    showing.tap()
    XCTAssertTrue(appears(claude, within: 5))
    XCTAssertTrue(claude.isSelected)
    XCTAssertFalse(codex.isSelected)
    let attachment = XCTAttachment(string: claude.debugDescription + "\n" + codex.debugDescription)
    attachment.name = "accessible-provider-selection"
    attachment.lifetime = .keepAlways
    add(attachment)
  }

  @MainActor private func initialSelectionProblem(codex: XCUIElement, claude: XCUIElement) -> String? {
    guard appears(codex, within: 5) else { return "Missing Codex row" }
    guard let initial = try? codex.snapshot() else { return "Missing Codex row" }
    let label = initial.label
    guard label == "Codex" else { return "Expected Codex, found \(label)" }
    guard initial.isEnabled else { return "Codex is disabled" }
    guard initial.isSelected else { return "Codex is not selected initially" }
    guard let alternative = try? claude.snapshot() else { return "Missing Claude row" }
    guard !alternative.isSelected else { return "Claude is already selected" }
    let ready = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
      guard let row = try? claude.snapshot() else { return false }
      return row.isEnabled && claude.isHittable
    }, object: nil)
    guard XCTWaiter.wait(for: [ready], timeout: 5) == .completed else {
      return "Claude did not become an enabled, hittable provider"
    }
    return nil
  }
}
