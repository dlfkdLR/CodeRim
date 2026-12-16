import AppKit
import CoreGraphics
import Foundation

@MainActor func statusItem() -> NSStatusItem? {
  let instance = StatusItemController.shared
  return Mirror(reflecting: instance).children.first { $0.label == "statusItem" }?.value
    as? NSStatusItem
}
@MainActor func emit(_ value: Any) {
  let data = try! JSONSerialization.data(withJSONObject: value, options: [.sortedKeys])
  print(String(decoding: data, as: UTF8.self))
  fflush(nil)
}
@MainActor func describe(_ menu: NSMenu) -> [[String: Any]] {
  menu.items.map { row in
    [
      "title": row.title, "target": row.target === StatusItemController.shared,
      "action": row.action.map(NSStringFromSelector) ?? "", "key": row.keyEquivalent,
      "modifiers": row.keyEquivalentModifierMask.rawValue, "state": row.state.rawValue,
      "enabled": row.isEnabled, "separator": row.isSeparatorItem, "hidden": row.isHidden,
      "tag": row.tag, "indent": row.indentationLevel,
      "axRole": row.accessibilityRole()?.rawValue ?? "",
      "axTitle": row.accessibilityTitle() ?? "",
    ]
  }
}
// Give AppKit a chance to place the status item before the click.
// Always click once and record the observed geometry, even on timeout.
struct ButtonPlacement {
  let bounds: NSRect
  let screen: NSRect
  let barHeight: CGFloat

  var inMenuBar: Bool {
    guard !bounds.isEmpty, !screen.isEmpty, barHeight > 0 else { return false }
    let strip = screen.divided(atDistance: barHeight, from: .maxYEdge).slice
    return strip.contains(NSPoint(x: bounds.midX, y: bounds.midY))
  }

  var report: [String: Any] {
    ["bounds": NSStringFromRect(bounds), "screen": NSStringFromRect(screen),
     "barHeight": barHeight, "inMenuBar": inMenuBar]
  }
}

func logMenuDiagnostic(_ message: [String: [String: Any]]) {
  if var data = try? JSONSerialization.data(withJSONObject: message, options: [.sortedKeys]) {
    data.append(0x0A)
    try? FileHandle.standardError.write(contentsOf: data)
  }
}

// Report only counts and timestamps for an empty owner list. A failed
// WindowServer query is different from a successful query with no matches.
func logMissingMenuWindow(windowCount: Int?, timing: [String: UInt64], visibleChildren: Int) {
  var detail: [String: Any] = [
    "windowListAvailable": windowCount != nil, "visibleChildren": visibleChildren,
  ]
  if let windowCount { detail["windowCount"] = windowCount }
  for key in ["requestNs", "observationNs", "trackingNs"] {
    if let value = timing[key] { detail[key] = value }
  }
  logMenuDiagnostic(["missingMenuWindow": detail])
}

@MainActor func buttonPlacement(_ button: NSStatusBarButton) -> ButtonPlacement {
  let window = button.window
  let rect = button.convert(button.bounds, to: nil)
  return ButtonPlacement(bounds: window?.convertToScreen(rect) ?? .zero,
                         screen: window?.screen?.frame ?? .zero,
                         barHeight: NSStatusBar.system.thickness)
}

@MainActor func observePlacement(_ button: NSStatusBarButton) -> (ButtonPlacement, ButtonPlacement) {
  let first = buttonPlacement(button)
  var current = first
  let deadline = ContinuousClock.now + .seconds(1)
  while !current.inMenuBar && ContinuousClock.now < deadline {
    RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
    current = buttonPlacement(button)
  }
  // A click without a popup may never reach the tracking timer.
  if !current.inMenuBar {
    logMenuDiagnostic(["initial": first.report, "atClick": current.report])
  }
  return (first, current)
}

// The probe starts its timer before clicking. Record when AppKit actually
// begins tracking without moving either capture or waiting for notification.
@MainActor
final class MenuTrackingClock: NSObject {
  private var request: UInt64 = 0
  private var tracking: UInt64?

  // Use the same clock as the Python parent, including across processes.
  func willOpen() {
    request = clock_gettime_nsec_np(CLOCK_MONOTONIC)
  }

  @objc func began(_ notification: Notification) {
    if request != 0 && tracking == nil { tracking = clock_gettime_nsec_np(CLOCK_MONOTONIC) }
  }

  func observation() -> [String: UInt64] {
    var result = ["requestNs": request, "observationNs": clock_gettime_nsec_np(CLOCK_MONOTONIC)]
    if let tracking { result["trackingNs"] = tracking }
    return result
  }
}

let start = DispatchTime.now().uptimeNanoseconds
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.finishLaunching()
let controller = StatusItemController.shared
controller.install()
guard let item = statusItem(), let menu = item.menu, let button = item.button else {
  fatalError("status menu unavailable")
}
controller.install()
precondition(statusItem() === item)
let ready = DispatchTime.now().uptimeNanoseconds
if CommandLine.arguments.contains("--bench") {
  var samples = [UInt64]()
  for _ in 0..<400 {
    let t = DispatchTime.now().uptimeNanoseconds
    autoreleasepool { controller.menuNeedsUpdate(menu) }
    samples.append(DispatchTime.now().uptimeNanoseconds - t)
  }
  let warm = samples.dropFirst().sorted()
  emit([
    "installationReadyNs": ready - start, "firstRefreshNs": samples[0],
    "medianRefreshNs": warm[warm.count / 2],
  ])
} else if CommandLine.arguments.contains("--open") {
  controller.menuNeedsUpdate(menu)
  let id = ProcessInfo.processInfo.processIdentifier
  let mode = RunLoop.Mode.eventTracking
  let fromButton = CommandLine.arguments.contains("--button")
  let recording = CommandLine.arguments.contains("--close-after-capture")
  let placement = fromButton ? observePlacement(button) : nil
  let clock = MenuTrackingClock()
  NotificationCenter.default.addObserver(clock, selector: #selector(MenuTrackingClock.began(_:)),
                                         name: NSMenu.didBeginTrackingNotification, object: menu)
  defer { NotificationCenter.default.removeObserver(clock) }
  let timer = Timer(timeInterval: 0.35, repeats: false) { _ in
    MainActor.assumeIsolated {
      guard let menu = statusItem()?.menu else { return }
      let timing = clock.observation()
      let windowList =
        CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]]
      let windows = windowList ?? []
      let own = windows.filter { ($0[kCGWindowOwnerPID as String] as? Int32) == id }
      let listed = own.map { w in
        [
          "id": w[kCGWindowNumber as String] ?? 0, "bounds": w[kCGWindowBounds as String] ?? [:],
          "layer": w[kCGWindowLayer as String] ?? 0, "ownerPID": w[kCGWindowOwnerPID as String] ?? 0,
        ] as [String: Any]
      }
      let screens = NSScreen.screens.map { screen in
        [
          "frame": NSStringFromRect(screen.frame), "scale": screen.backingScaleFactor,
          "colorSpace": screen.colorSpace?.localizedName ?? "",
        ] as [String: Any]
      }
      var event: [String: Any] = [
        "executable": Bundle.main.executableURL?.resolvingSymlinksInPath().path ?? "",
        "appearance": app.effectiveAppearance.name.rawValue, "screens": screens,
        "locale": Locale.current.identifier, "languages": Locale.preferredLanguages,
        "menuTiming": timing,
        "pid": id, "windows": listed, "role": menu.accessibilityRole()?.rawValue ?? "",
        "visibleChildren": menu.accessibilityChildren()?.count ?? -1, "rows": describe(menu),
      ]
      if let (initial, atClick) = placement {
        // A button in the menu bar can still move after the click. Sample it
        // alongside the popup without waiting for a particular position.
        let snapshots = [
          "initial": initial.report, "atClick": atClick.report,
          "atObservation": buttonPlacement(button).report,
        ]
        event["buttonPlacement"] = snapshots
        // The recorder rejects observations without an owned popup.
        if own.isEmpty { logMenuDiagnostic(snapshots) }
      }
      if own.isEmpty {
        logMissingMenuWindow(windowCount: windowList?.count, timing: timing,
                             visibleChildren: event["visibleChildren"] as? Int ?? -1)
      }
      emit(event)
      if fromButton && !recording { menu.cancelTracking() }
    }
  }
  if recording {
    // The capture pipe closes when the recorder finishes or exits. The timer still bounds the wait.
    DispatchQueue.global().async {
      guard FileHandle.standardInput.readData(ofLength: 1).isEmpty else { return }
      RunLoop.main.perform(inModes: [.eventTracking]) {
        MainActor.assumeIsolated { statusItem()?.menu?.cancelTracking() }
      }
    }
  }
  let close = Timer(timeInterval: 4, repeats: false) { _ in
    MainActor.assumeIsolated { statusItem()?.menu?.cancelTracking() }
  }
  RunLoop.main.add(timer, forMode: mode)
  RunLoop.main.add(close, forMode: mode)
  clock.willOpen()
  if fromButton {
    button.performClick(nil)
  } else {
    menu.popUp(positioning: nil, at: NSPoint(x: 200, y: 400), in: nil)
  }
} else {
  var combinations = [[[String: Any]]]()
  for notch in [true, false] {
    for available in [false, true] {
      UserDefaults.standard.set(notch, forKey: "showEdgeNotch")
      UpdateService.shared.available = available
      menu.addItem(withTitle: "stale", action: nil, keyEquivalent: "")
      controller.menuNeedsUpdate(menu)
      precondition(menu.items.count == 7 && !menu.autoenablesItems)
      combinations.append(describe(menu))
    }
  }
  // Deliver the menu's real targets and selectors using AppKit's action dispatch.
  for index in [0, 2, 3, 4] { menu.performActionForItem(at: index) }
  emit([
    "combinations": combinations, "events": ProbeLog.events,
    "buttonLabel": button.accessibilityLabel() ?? "",
    "image": button.image != nil, "tooltip": button.toolTip ?? "",
    "delegate": menu.delegate === controller,
    "quitUsesResponder": menu.items[6].target == nil
      && menu.items[6].action == #selector(NSApplication.terminate(_:)),
  ])
}
