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
  let timer = Timer(timeInterval: 0.35, repeats: false) { _ in
    MainActor.assumeIsolated {
      guard let menu = statusItem()?.menu else { return }
      let windows =
        CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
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
      emit([
        "executable": Bundle.main.executableURL?.resolvingSymlinksInPath().path ?? "",
        "appearance": app.effectiveAppearance.name.rawValue, "screens": screens,
        "locale": Locale.current.identifier, "languages": Locale.preferredLanguages,
        "pid": id, "windows": listed, "role": menu.accessibilityRole()?.rawValue ?? "",
        "visibleChildren": menu.accessibilityChildren()?.count ?? -1, "rows": describe(menu),
      ])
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
