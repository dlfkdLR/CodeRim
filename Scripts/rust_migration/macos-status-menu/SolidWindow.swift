// Diagnostic only. Record this window on a disposable hosted Mac before opening any menu.
import AppKit
import CoreGraphics

let env = ProcessInfo.processInfo.environment
guard env["GITHUB_ACTIONS"] == "true", env["RUNNER_ENVIRONMENT"] == "github-hosted",
      env["GITHUB_JOB"] == "macos", env["GITHUB_RUN_ATTEMPT"] == "1",
      env["GITHUB_EVENT_NAME"] == "push", env["GITHUB_REF"] == "refs/heads/migration/full-rust",
      CommandLine.arguments.count == 2 else { exit(2) }

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.finishLaunching()
let rect = NSRect(x: 80, y: 80, width: 64, height: 48)
let window = NSPanel(contentRect: rect, styleMask: [.borderless, .nonactivatingPanel],
                     backing: .buffered, defer: false)
window.isOpaque = true
window.hasShadow = false
window.backgroundColor = .red
let stripe = NSView(frame: NSRect(x: 32, y: 0, width: 32, height: 48))
stripe.wantsLayer = true
stripe.layer?.backgroundColor = NSColor.blue.cgColor
window.contentView?.addSubview(stripe)
window.orderFrontRegardless()
window.display()
RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.35))
let number = window.windowNumber
guard number > 0, number <= Int(UInt32.max) else { exit(3) }

@MainActor func ownsPanel() -> Bool {
  guard window.isVisible, window.windowNumber == number,
        let rows = CGWindowListCopyWindowInfo(.optionIncludingWindow, CGWindowID(number))
          as? [[String: Any]], rows.count == 1 else { return false }
  return rows[0][kCGWindowOwnerPID as String] as? Int32 == ProcessInfo.processInfo.processIdentifier
    && rows[0][kCGWindowNumber as String] as? Int == number
}

let path = CommandLine.arguments[1]
let recorder = Process()
recorder.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
recorder.arguments = ["-x", "-o", "-l\(number)", path]
guard ownsPanel(), !FileManager.default.fileExists(atPath: path) else { exit(4) }
try recorder.run()
recorder.waitUntilExit()
guard recorder.terminationStatus == 0, ownsPanel(),
      let image = NSBitmapImageRep(data: try Data(contentsOf: URL(fileURLWithPath: path))),
      image.pixelsWide == Int(rect.width * window.backingScaleFactor),
      image.pixelsHigh == Int(rect.height * window.backingScaleFactor),
      let left = image.colorAt(x: image.pixelsWide / 4, y: image.pixelsHigh / 2)?.usingColorSpace(.deviceRGB),
      let right = image.colorAt(x: image.pixelsWide * 3 / 4, y: image.pixelsHigh / 2)?.usingColorSpace(.deviceRGB),
      left.redComponent > left.blueComponent, right.blueComponent > right.redComponent else { exit(5) }
print(image.pixelsWide, image.pixelsHigh)
