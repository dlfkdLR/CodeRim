import AppKit
import ApplicationServices
import Foundation

// AX uses a top-left origin. AppKit's primary screen has a bottom-left origin.
func captureOrigin(size: CGSize, screen: CGRect, visible: CGRect) -> CGPoint? {
  guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0,
    visible.width >= size.width, visible.height >= size.height
  else { return nil }
  return CGPoint(x: visible.minX, y: screen.maxY - visible.maxY)
}

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data((message + "\n").utf8))
  exit(1)
}
guard CommandLine.arguments.count >= 4, let pid = Int32(CommandLine.arguments[1]) else {
  fail("Missing test process")
}
let expected = URL(fileURLWithPath: CommandLine.arguments[2]).resolvingSymlinksInPath()
var buffer = [CChar](repeating: 0, count: 4096)
let count = proc_pidpath(pid, &buffer, UInt32(buffer.count))
let actual = URL(fileURLWithPath: String(cString: buffer)).resolvingSymlinksInPath()
guard
  expected.path.hasPrefix(
    URL(fileURLWithPath: "/private/tmp").resolvingSymlinksInPath().path
      + "/coderim-settings-window-"), expected.lastPathComponent == "CodeRim.app",
  count > 0,
  actual.path == expected.appendingPathComponent("Contents/MacOS/CodeRim").path
else {
  fail(
    "Fixture ownership check failed (pidpath=\(count), executable=\(actual.lastPathComponent), expected=\(expected.path), actual=\(actual.path.contains("coderim-settings-window-") ? actual.path : "outside"))"
  )
}
let running = NSRunningApplication(processIdentifier: pid)
let app = AXUIElementCreateApplication(pid)
func attr(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
  var result: CFTypeRef?
  guard AXUIElementCopyAttributeValue(element, key as CFString, &result) == .success else {
    return nil
  }
  return result
}
func text(_ element: AXUIElement, _ key: String) -> String { attr(element, key) as? String ?? "" }
func children(_ element: AXUIElement) -> [AXUIElement] {
  attr(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}
func walk(_ element: AXUIElement, maxDepth: Int, visit: (AXUIElement, Int) -> Void) {
  func step(_ node: AXUIElement, _ depth: Int) {
    visit(node, depth)
    if depth < maxDepth { for child in children(node) { step(child, depth + 1) } }
  }
  step(element, 0)
}
func windows() -> [AXUIElement] { attr(app, kAXWindowsAttribute) as? [AXUIElement] ?? [] }
func typeComma() {
  running?.activate(options: [])
  for down in [true, false] {
    guard let key = CGEvent(keyboardEventSource: nil, virtualKey: 43, keyDown: down) else {
      fail("Cannot create keyboard event")
    }
    key.flags = .maskCommand
    key.postToPid(pid)
  }
}
func settingsWindow() -> AXUIElement? {
  windows().first {
    [
      "General", "Usage", "Providers", "Notch", "Diagnostics", "Information", "CodeRim Settings",
      "Settings",
    ].contains(text($0, kAXTitleAttribute))
  }
}
func ownedLayerZeroWindows() -> [[String: Any]] {
  let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
  let rows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
  return rows.filter {
    $0[kCGWindowOwnerPID as String] as? Int32 == pid && $0[kCGWindowLayer as String] as? Int == 0
  }
}
func ownedWindowID(_ title: String) -> Int? {
  let matches = ownedLayerZeroWindows().filter { $0[kCGWindowName as String] as? String == title }
  guard matches.count == 1 else { return nil }
  return matches[0][kCGWindowNumber as String] as? Int
}
guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else {
  fail("Per-window recording and accessibility permission required")
}
let command = CommandLine.arguments[3]
func selectionPhase(_ name: String) {
  FileHandle.standardError.write(Data(("Settings selection: " + name + "\n").utf8))
}
if let session = CGSessionCopyCurrentDictionary() as? [String: Any],
  (session["CGSSessionScreenIsLocked"] as? Bool) == true
{
  fail("Unlock the console session before capturing a visible Settings window.")
}
if command == "open" {
  for attempt in 0..<100 {
    if let window = settingsWindow() {
      print(text(window, kAXTitleAttribute))
      exit(0)
    }
    // Import can finish before the app has installed its keyboard commands.
    if attempt.isMultiple(of: 20) { typeComma() }
    Thread.sleep(forTimeInterval: 0.1)
  }
  fail("Command-comma did not expose a Settings window")
}
if command == "select" { selectionPhase("locating owned Settings window") }
guard let window = settingsWindow() else { fail("Owned settings window not found") }
func settingsHasFocus() -> Bool {
  guard running?.isActive == true, let focused = attr(app, kAXFocusedWindowAttribute) else {
    return false
  }
  return CFEqual(window, focused)
}
func requestedFrame() -> CGRect {
  guard CommandLine.arguments.count == (command == "usage-stream" ? 7 : 6),
    let width = Double(CommandLine.arguments[4]),
    let height = Double(CommandLine.arguments[5]), let screen = NSScreen.screens.first
  else { fail("Missing requested size or primary display") }
  let size = CGSize(width: width, height: height)
  guard let origin = captureOrigin(size: size, screen: screen.frame, visible: screen.visibleFrame)
  else { fail("Requested size \(size) does not fit the primary visible screen \(screen.visibleFrame).") }
  return CGRect(origin: origin, size: size)
}
func ownedFrame() -> CGRect {
  var size = CGSize.zero
  var origin = CGPoint.zero
  guard let bounds = attr(window, kAXSizeAttribute), CFGetTypeID(bounds) == AXValueGetTypeID(),
    AXValueGetValue(bounds as! AXValue, .cgSize, &size),
    let point = attr(window, kAXPositionAttribute), CFGetTypeID(point) == AXValueGetTypeID(),
    AXValueGetValue(point as! AXValue, .cgPoint, &origin)
  else { fail("Cannot recover the owned window frame") }
  return CGRect(origin: origin, size: size)
}
func requireFrame(_ requested: CGRect) {
  let actual = ownedFrame()
  guard actual == requested else { fail("Requested frame \(requested), observed \(actual) at capture.") }
}

// Missing optional attributes are common on native controls. An IPC error must
// never turn an unreadable subtree into an apparently identical empty one.
func treeAttribute(_ node: AXUIElement, _ key: String) -> CFTypeRef? {
  var result: CFTypeRef?
  let error = AXUIElementCopyAttributeValue(node, key as CFString, &result)
  switch error {
  case .success: return result
  case .attributeUnsupported, .noValue: return nil
  default: fail("Unable to read \(key) while observing Usage (\(error.rawValue))")
  }
}

func checkedTreeValue(_ value: AnyObject, key: String, node: AXUIElement) -> CFTypeRef? {
  if CFGetTypeID(value) == CFNullGetTypeID() { return nil }
  if CFGetTypeID(value) == AXValueGetTypeID() {
    let ax = value as! AXValue
    if AXValueGetType(ax) == .axError {
      var error = AXError.failure
      if AXValueGetValue(ax, .axError, &error), error == .attributeUnsupported || error == .noValue {
        return nil
      }
      return treeAttribute(node, key)
    }
  }
  return value
}

// Read the same tree fields in preorder, in a single Accessibility request per node.
func usageTree() -> String {
  let keys = [kAXRoleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXChildrenAttribute]
  let attributes = keys as CFArray
  var rows: [String] = []
  func step(_ node: AXUIElement, _ depth: Int) {
    var result: CFArray?
    let values: [CFTypeRef?]
    if AXUIElementCopyMultipleAttributeValues(node, attributes, [], &result) == .success,
       let batch = result as? [AnyObject], batch.count == keys.count {
      values = zip(keys, batch).map { checkedTreeValue($1, key: $0, node: node) }
    } else {
      values = keys.map { treeAttribute(node, $0) }
    }
    let fields = values.prefix(4).map { $0 as? String ?? "" }
    guard !fields[0].isEmpty else { fail("Missing Usage control role") }
    rows.append(([String(depth)] + fields).joined(separator: "|"))
    if depth < 15, let children = values[4] {
      guard let descendants = children as? [AXUIElement] else { fail("Invalid Usage children") }
      for child in descendants { step(child, depth + 1) }
    }
  }
  step(window, 0)
  return rows.joined(separator: "\n")
}

if command == "usage-stream" {
  guard CommandLine.arguments.count == 7 else { fail("Missing Usage observation arguments") }
  guard let id = Int(CommandLine.arguments[6]), id > 0 else { fail("Missing Usage window ID") }
  let encoder = JSONEncoder()
  while let action = readLine() {
    let matches = windows().filter { text($0, kAXTitleAttribute) == "Usage" }
    guard let session = CGSessionCopyCurrentDictionary() as? [String: Any],
          session["CGSSessionScreenIsLocked"] as? Bool != true,
          running?.isTerminated == false, matches.count == 1, let current = matches.first,
          CFEqual(current, window), ownedWindowID("Usage") == id
    else { fail("Owned Usage window or console session changed") }
    requireFrame(requestedFrame())
    let focused = (attr(app, kAXFrontmostAttribute) as? Bool) == true
      && attr(app, kAXFocusedWindowAttribute).map { CFEqual(window, $0) } == true
    let response: String
    switch action {
    case "tree":
      guard focused else { fail("Owned Usage window lost focus during observation") }
      response = usageTree()
    case "capture-state": response = focused ? "focused" : "unfocused"
    default: fail("Unknown Usage observation")
    }
    var record = try encoder.encode(response)
    record.append(10)
    FileHandle.standardOutput.write(record)
  }
} else if command == "focus-state" || command == "capture-state" {
  if command == "capture-state" { requireFrame(requestedFrame()) }
  print(settingsHasFocus() ? "focused" : "unfocused")
} else if command == "focus" {
  if settingsHasFocus() {
    print("retained")
    exit(0)
  }
  running?.activate(options: [])
  AXUIElementPerformAction(window, kAXRaiseAction as CFString)
  for _ in 0..<30 {
    if settingsHasFocus() {
      print("restored")
      exit(0)
    }
    RunLoop.current.run(until: Date().addingTimeInterval(0.05))
  }
  fail("Owned Settings window could not acquire focus for capture")
} else if command == "tree" || command == "general-tree" || command == "connection-tree" {
  var loginSwitches = 0
  walk(window, maxDepth: 15) { node, depth in
    let role = text(node, kAXRoleAttribute)
    let title = text(node, kAXTitleAttribute)
    let detail = text(node, kAXDescriptionAttribute)
    if command == "connection-tree", role == "AXTextField" {
      print([String(depth), role, title, detail, text(node, kAXIdentifierAttribute),
             text(node, kAXPlaceholderValueAttribute)].joined(separator: "|"))
    } else if command == "general-tree", role == "AXCheckBox",
              title == "Launch at Login" || detail == "Launch at Login" {
      // The status label can still show the previous result during a ServiceManagement refresh.
      let keys = [kAXValueAttribute, kAXEnabledAttribute] as CFArray
      var raw: CFArray?
      guard AXUIElementCopyMultipleAttributeValues(node, keys, [], &raw) == .success,
            let values = raw as? [AnyObject], values.count == 2,
            CFGetTypeID(values[1]) == CFBooleanGetTypeID(),
            let enabled = values[1] as? Bool else { fail("Could not read the Launch at Login switch state") }
      // SwiftUI binds this switch to a Bool. Reject mixed, missing or otherwise unexpected states.
      let state = values[0]
      if let number = state as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
         CFNumberIsFloatType(number) { fail("Unexpected floating-point Launch at Login switch value") }
      guard let value = (state as? NSNumber)?.stringValue ?? (state as? String),
            value == "0" || value == "1" else { fail("Unexpected Launch at Login switch value") }
      loginSwitches += 1
      print([String(depth), role, title, detail, value, "enabled=\(enabled)"].joined(separator: "|"))
    } else {
      let value = text(node, kAXValueAttribute)
      print([String(depth), role, title, detail, value].joined(separator: "|"))
    }
  }
  if command == "general-tree" && loginSwitches != 1 { fail("Expected one Launch at Login switch") }
} else if command == "connection" {
  guard CommandLine.arguments.count == 5 else { fail("Missing connection row") }
  let name = CommandLine.arguments[4]
  guard ["Codex", "Claude Code", "Ollama Cloud", "DeepSeek", "Cursor", "OpenAI", "Azure OpenAI", "AWS Bedrock",
         "Doubao", "Wayfinder", "Augment", "Alibaba Token Plan", "All Providers"].contains(name)
  else { fail("Unexpected connection action") }
  // These row actions stay inside the owned Settings window. Official sign-in and key mutations
  // have their own isolated transport/store tests.
  var buttons: [AXUIElement] = []
  walk(window, maxDepth: 22) { node, _ in
    guard text(node, kAXRoleAttribute) == "AXButton" else { return }
    if [text(node, kAXDescriptionAttribute), text(node, kAXTitleAttribute)].contains(where: {
      $0 == name || $0.hasPrefix(name + ",")
    }) { buttons.append(node) }
  }
  guard buttons.count == 1,
        AXUIElementPerformAction(buttons[0], kAXPressAction as CFString) == .success
  else { fail("Expected one actionable connection row named " + name) }
} else if command == "resize" {
  let target = requestedFrame()
  var origin = target.origin
  var size = target.size
  // A centered window can be clipped by the right or bottom edge on a small desktop.
  guard let position = AXValueCreate(.cgPoint, &origin),
    AXUIElementSetAttributeValue(window, kAXPositionAttribute as CFString, position) == .success,
    let requested = AXValueCreate(.cgSize, &size),
    AXUIElementSetAttributeValue(window, kAXSizeAttribute as CFString, requested) == .success
  else { fail("Cannot position and size the owned window") }

  let deadline = ProcessInfo.processInfo.systemUptime + 3
  var matchedSince: TimeInterval?
  while true {
    let actual = ownedFrame()
    let now = ProcessInfo.processInfo.systemUptime
    if actual == target {
      let start = matchedSince ?? now
      if now - start >= 0.2 { break }
      matchedSince = start
    } else {
      matchedSince = nil
    }
    guard now < deadline else { fail("Requested frame \(target), observed \(actual) while resizing.") }
    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
  }
} else if command == "select" {
  guard CommandLine.arguments.count == 5 else { fail("Missing sidebar selection") }
  let target = CommandLine.arguments[4]
  var sidebars: [AXUIElement] = []
  selectionPhase("locating sidebar")
  walk(window, maxDepth: 12) { node, _ in
    if text(node, kAXRoleAttribute) == kAXOutlineRole && text(node, kAXDescriptionAttribute) == "Settings sections" {
      sidebars.append(node)
    }
  }
  guard sidebars.count == 1, let sidebar = sidebars.first else {
    fail("Expected one Settings sections outline, found " + String(sidebars.count))
  }
  selectionPhase("locating target row")
  let rows = attr(sidebar, kAXRowsAttribute) as? [AXUIElement] ?? []
  let matches = (rows.isEmpty ? children(sidebar) : rows).filter { row in
    guard text(row, kAXRoleAttribute) == kAXRowRole else { return false }
    var found = false
    walk(row, maxDepth: 4) { child, _ in
      if [text(child, kAXValueAttribute), text(child, kAXTitleAttribute), text(child, kAXDescriptionAttribute)].contains(target) {
        found = true
      }
    }
    return found
  }
  guard matches.count == 1, let row = matches.first else {
    fail("Expected one sidebar row for " + target + ", found " + String(matches.count))
  }
  selectionPhase("selecting target row")
  let error = AXUIElementSetAttributeValue(row, kAXSelectedAttribute as CFString, kCFBooleanTrue)
  if error != .success { fail("Cannot select " + target + " (" + String(error.rawValue) + ")") }
  selectionPhase("matching selected AX and WindowServer windows")
  for _ in 0..<60 {
    if let current = settingsWindow(), text(current, kAXTitleAttribute) == target,
      windows().filter({ text($0, kAXTitleAttribute) == target }).count == 1,
      let id = ownedWindowID(target)
    {
      print(id)
      exit(0)
    }
    Thread.sleep(forTimeInterval: 0.075)
  }
  selectionPhase("reading final selection state")
  let selected = (attr(row, kAXSelectedAttribute) as? NSNumber)?.stringValue ?? "unavailable"
  let ax = windows().map { text($0, kAXTitleAttribute) }
  let visible = ownedLayerZeroWindows().map { $0[kCGWindowName as String] as? String ?? "<untitled>" }
  fail("Window did not change to \(target); selected=\(selected), focused=\(settingsHasFocus()), AX=\(ax), WindowServer=\(visible)")
} else {
  fail("Unknown action")
}
