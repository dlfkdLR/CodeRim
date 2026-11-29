import AppKit

// The test host receives the same selectors without touching the installed
// application's preferences, windows, updater, or termination responder.
@MainActor enum ProbeLog {
  static var events: [String] = []
}
enum AppPreferences { static let defaultShowEdgeNotch = true }
@MainActor final class NotchController {
  static let shared = NotchController()
  func setVisible(_ visible: Bool) { ProbeLog.events.append("notch-\(visible)") }
}
enum Category { case usage }
enum Selection { case category(Category) }
@MainActor final class SettingsWindowController {
  static let shared = SettingsWindowController()
  func present(selecting selection: Selection? = nil) {
    ProbeLog.events.append(selection == nil ? "settings" : "usage")
  }
}
@MainActor final class UpdateService {
  static let shared = UpdateService()
  var available = true
  var isAvailable: Bool { available }
  func checkForUpdates() { ProbeLog.events.append("updates") }
}
