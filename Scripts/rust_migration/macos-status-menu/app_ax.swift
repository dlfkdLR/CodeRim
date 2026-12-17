import AppKit
import ApplicationServices

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data((message + "\n").utf8))
  exit(1)
}
let arguments = CommandLine.arguments
guard arguments.count >= 4, let pid = Int32(arguments[1]) else {
  fail("usage: pid temporary-bundle command")
}
let bundle = URL(fileURLWithPath: arguments[2]).resolvingSymlinksInPath()
let binary = bundle.appendingPathComponent("Contents/MacOS/CodeRim").path
var path = [CChar](repeating: 0, count: 4096)
let temp = URL(fileURLWithPath: "/private/tmp").resolvingSymlinksInPath().path
let pathCount = proc_pidpath(pid, &path, UInt32(path.count))
let actual = URL(fileURLWithPath: String(cString: path)).resolvingSymlinksInPath().path
guard bundle.path.hasPrefix(temp + "/coderim-status-menu-"),
  bundle.lastPathComponent == "CodeRim.app",
  pathCount > 0, actual == binary
else {
  fail(
    "Unowned app (pidpath=\(pathCount), expected=\(binary), actual=\(actual.contains("coderim-status-menu-") ? actual : "outside"))"
  )
}
let app = AXUIElementCreateApplication(pid)
func attr(_ item: AXUIElement, _ name: String) -> CFTypeRef? {
  var value: CFTypeRef?
  guard AXUIElementCopyAttributeValue(item, name as CFString, &value) == .success else {
    return nil
  }
  return value
}
func children(_ item: AXUIElement) -> [AXUIElement] {
  attr(item, "AXChildren") as? [AXUIElement] ?? []
}
func str(_ item: AXUIElement, _ name: String) -> String { attr(item, name) as? String ?? "" }
func walk(_ item: AXUIElement, _ depth: Int = 0) -> [AXUIElement] {
  [item] + (depth < 3 ? children(item).flatMap { walk($0, depth + 1) } : [])
}
func printJSON(_ object: Any) {
  let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  print(String(decoding: data, as: UTF8.self))
}
func owned(_ element: AXUIElement) -> Bool {
  var owner: pid_t = 0
  return AXUIElementGetPid(element, &owner) == .success && owner == pid
}
func standardWindows() -> [AXUIElement] {
  // A failed AX read must never count as evidence that the window disappeared.
  guard AXIsProcessTrusted(), let windows = attr(app, "AXWindows") as? [AXUIElement] else {
    fail("Cannot enumerate owned windows")
  }
  return windows.filter { window in
    guard owned(window), str(window, "AXRole") == "AXWindow",
      let subrole = attr(window, "AXSubrole") as? String
    else { fail("Cannot verify window ownership or role") }
    return subrole == "AXStandardWindow"
  }
}
if arguments[3] == "windows" {
  printJSON(standardWindows().map { str($0, "AXTitle") })
  exit(0)
}
if arguments[3] == "close-settings" {
  let windows = standardWindows()
  guard arguments.count == 5, ["Usage", "Settings", "CodeRim Settings", "General"].contains(arguments[4]),
    windows.count == 1, let window = windows.first, str(window, "AXTitle") == arguments[4],
    let ref = attr(window, "AXCloseButton"), CFGetTypeID(ref) == AXUIElementGetTypeID()
  else { fail("Expected one owned settings window with a close button") }
  let closeButton = ref as! AXUIElement
  guard owned(closeButton), str(closeButton, "AXRole") == "AXButton",
    str(closeButton, "AXSubrole") == "AXCloseButton",
    AXUIElementPerformAction(closeButton, kAXPressAction as CFString) == .success
  else { fail("Could not close the owned settings window") }
  exit(0)
}
if arguments[3] == "popup-window" {
  let layer = CGWindowLevelForKey(.popUpMenuWindow)
  let windows =
    CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    as? [[String: Any]] ?? []
  let matching = windows.filter { window in
    window[kCGWindowOwnerPID as String] as? Int32 == pid
      && window[kCGWindowLayer as String] as? Int32 == layer
  }
  guard matching.count == 1, let number = matching[0][kCGWindowNumber as String] as? Int,
    let bounds = matching[0][kCGWindowBounds as String] as? [String: Any]
  else { fail("Owned popup window unavailable") }
  printJSON(["window": number, "bounds": bounds])
  exit(0)
}
guard AXIsProcessTrusted(), let extraRef = attr(app, "AXExtrasMenuBar"),
  CFGetTypeID(extraRef) == AXUIElementGetTypeID()
else { fail("AXExtrasMenuBar unavailable") }
let extra = extraRef as! AXUIElement
let items = children(extra)
guard
  let button = items.first(where: { e in
    [str(e, "AXTitle"), str(e, "AXDescription"), str(e, "AXHelp")].contains("CodeRim")
  })
else {
  fail(
    "Owned status button unavailable: "
      + items.map {
        [str($0, "AXRole"), str($0, "AXTitle"), str($0, "AXDescription"), str($0, "AXHelp")].joined(
          separator: "|")
      }.joined(separator: ","))
}
if arguments[3] == "ready" {
  print("ready")
  exit(0)
}
if arguments[3] == "open" {
  print(AXUIElementPerformAction(button, kAXPressAction as CFString).rawValue)
  exit(0)
}
let menus = walk(button).filter { str($0, "AXRole") == "AXMenu" }
guard let menu = menus.first else {
  fail(
    "Menu is not exposed. Nodes: " + walk(button).map { str($0, "AXRole") }.joined(separator: ","))
}
if arguments[3] == "tree" {
  let info = children(menu).map { row -> [String: Any] in
    [
      "title": str(row, "AXTitle"), "role": str(row, "AXRole"),
      "enabled": (attr(row, "AXEnabled") as? Bool) ?? false,
      "mark": str(row, "AXMenuItemMarkChar"), "key": str(row, "AXMenuItemCmdChar"),
      "modifiers": (attr(row, "AXMenuItemCmdModifiers") as? Int) ?? -1,
    ]
  }
  printJSON(info)
} else if arguments[3] == "choose", arguments.count == 5,
  ["Settings…", "Token Usage…", "Quit CodeRim", "Show Notch"].contains(arguments[4]),
  let row = children(menu).first(where: { str($0, "AXTitle") == arguments[4] })
{
  if arguments[4] == "Token Usage…", !standardWindows().isEmpty {
    fail("A settings window was already open before Token Usage")
  }
  let result = AXUIElementPerformAction(row, kAXPressAction as CFString)
  if result != .success { fail("Selection failed: \(result.rawValue)") }
} else {
  fail("Unknown action or missing target")
}
