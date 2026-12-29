import AppKit
import Foundation
import QuartzCore
import SwiftUI

@testable import CodeRim

@main @MainActor struct Probe {
  static let dir = URL(fileURLWithPath: CommandLine.arguments[1])
  // Recorded trigger-to-trigger and trigger-to-snapshot delays, in ms.
  static let clock: [String: (Double, Double)] = {
    guard CommandLine.arguments.contains("--clocked") else { return [:] }
    let text = try! String(contentsOf: dir.appendingPathComponent("times.csv"), encoding: .utf8)
    return Dictionary(uniqueKeysWithValues: text.split(separator: "\n").dropFirst().map { line in
      let row = line.split(separator: ",")
      return ("\(row[0])-\(row[1])-\(row[2])", (Double(row[3])!, Double(row[4])!))
    })
  }()
  static func sample(_ index: Int, _ used: Double) -> ProviderSnapshot {
    ProviderSnapshot(
      id: ["codex", "claude", "cursor"][index], displayName: ["Codex", "Claude", "Cursor"][index],
      glyph: [ProviderGlyph.openai, .claude, .cursor][index], fidelity: .official, status: .ok,
      windows: [
        LimitWindow(id: "5h", label: "5 hours", usedFraction: used),
        LimitWindow(id: "week", label: "Week", usedFraction: 0.2),
      ], headlineID: "5h", todaysTokens: 1200, accountPlan: "Test plan")
  }
  static func series(
    _ key: String, _ edge: NotchEdge, _ size: NotchSize, _ count: Int, _ camera: Bool,
    _ steps: [(String, [Int])]
  ) async throws {
    let m = NotchViewModel()
    m.edge = edge
    m.sizeScale = size.scale
    m.screenSize = CGSize(width: 1512, height: 982)
    m.screenUsableSize = m.screenSize
    if camera { m.hardwareNotch = HardwareNotch(width: 200, height: 32) }
    m.snapshots = (0..<count).map { sample($0, [0.6, 0.2, 0.8][$0]) }
    m.onSwitchAccount = { _ in }
    let sh = m.panelSize
    let width = ceil(sh.width)
    let height = ceil(sh.height)
    let area = NSRect(x: 0, y: 0, width: width, height: height)
    let win = NSWindow(contentRect: area, styleMask: .borderless, backing: .buffered, defer: false)
    win.isOpaque = false
    win.backgroundColor = .clear
    win.isReleasedWhenClosed = false
    win.ignoresMouseEvents = true
    let host = NSHostingView(
      rootView: NotchRootView(model: m).frame(width: width, height: height).environment(
        \.colorScheme, .dark).transformEnvironment(\.self) { env in
          precondition(!env.accessibilityReduceMotion)
        })
    host.sizingOptions = []
    let base = NSView(frame: area)
    base.addSubview(host)
    host.frame = area
    win.contentView = base
    var frames: [(String, NSBitmapImageRep)] = []
    for _ in 0..<6 {
      host.layoutSubtreeIfNeeded()
      try await Task.sleep(for: .milliseconds(16))
    }
    var last = CACurrentMediaTime()
    var advanced = 0.0
    if !clock.isEmpty && key != "K" {
      host._renderForTest(interval: 0)
      host._renderForTest(interval: 2)
    }
    for (stage, points) in steps {
      let start = CACurrentMediaTime()
      let fixed = key == "K" || !clock.isEmpty
      let timing = clock["\(key)-\(stage)-\(points[0])"]
      let interval = key == "K" ? 2000.0 : timing?.0 ?? (1000 * (start - last))
      if fixed {
        precondition(key == "K" || (points.count == 1 && timing != nil))
        host._renderForTest(interval: max(interval - advanced, 0) / 1000)
        advanced = 0
      }
      last = start
      switch stage {
      case "initial":
        host._renderForTest(interval: 0)
        host._renderForTest(interval: 2)
      case "entered": withAnimation(NotchMotion.unfold) { m.isExpanded = true }
      case "menu-pin":
        m.isPinned = true
        precondition(m.staysOpen)
      case "unpin-fold":
        m.isPinned = false
        withAnimation(NotchMotion.unfold) { m.isExpanded = false }
      case "always-outranks-peek":
        withAnimation(NotchMotion.unfold) { m.isExpanded = true }
        m.isAlwaysOn = true
        precondition(m.staysOpen && m.isExpanded)
      case "folded": break
      case "open", "reopen": withAnimation(NotchMotion.unfold) { m.isExpanded = true }
      case "close", "shut": withAnimation(NotchMotion.unfold) { m.isExpanded = false }
      case "first", "third", "second":
        let index = ["first": 0, "second": 1, "third": 2][stage]!
        withAnimation(.spring(response: 0.18, dampingFraction: 0.85)) { m.hoveredIndex = index }
      case "dismiss": withAnimation(.easeOut(duration: 0.18)) { m.hoveredIndex = nil }
      case "hot": m.updateControlHover(overSettings: true, overAccount: false, insideControls: true)
      case "cold":
        m.updateControlHover(overSettings: false, overAccount: false, insideControls: false)
      case "read": m.snapshots[0] = sample(0, 0.9)
      case "clear": m.snapshots[0] = sample(0, 0)
      case "spin": m.refreshing = ["codex"]
      case "release": m.refreshing = []
      default: fatalError()
      }
      if fixed {
        // First positive tick commits the transaction before elapsed time zero.
        host._renderForTest(interval: 0)
        host._renderForTest(interval: 0.000001)
        host._renderForTest(interval: 0)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
      }
      for ms in points {
        if fixed {
          let elapsed = timing?.1 ?? (Double(ms) * 1000 / 60)
          host._renderForTest(interval: (elapsed - advanced) / 1000)
          advanced = elapsed
        }
        let delay = Double(ms) / 1000 - (CACurrentMediaTime() - start)
        if !fixed && delay > 0 { try await Task.sleep(for: .seconds(delay), tolerance: .zero) }
        let before = 1000 * (CACurrentMediaTime() - start)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
        let capture = 1000 * (CACurrentMediaTime() - start)
        host.cacheDisplay(in: host.bounds, to: bitmap)
        let after = 1000 * (CACurrentMediaTime() - start)
        precondition(!win.isVisible)
        let name = "\(key)-\(stage)-\(ms)"
        let anchor = m.slack + m.shapeLength * m.sizeScale / 2
        let ring0 = m.slack + m.ringCenter(index: 0) * m.sizeScale
        let step = NotchLayout.cellPitch(for: edge) * m.sizeScale
        let pillW = max(m.restingLength * m.sizeScale, NotchLayout.pillHotZone)
        let pillD = m.restingDepth * m.sizeScale + NotchLayout.pillHotMargin
        print(
          key, edge.rawValue, size.rawValue, count, Int(camera ? 1 : 0), stage, ms, interval,
          before, fixed ? advanced : capture, after, width, height, anchor, ring0,
          step, pillW, pillD, bitmap.pixelsWide, bitmap.pixelsHigh, win.isVisible)
        frames.append((name, bitmap))
        if !fixed && stage == "close" {
          let hold = 0.12 - (CACurrentMediaTime() - start)
          if hold > 0 { try await Task.sleep(for: .seconds(hold), tolerance: .zero) }
        }
      }
    }
    for (name, frame) in frames {
      try frame.representation(using: .png, properties: [:])!.write(
        to: dir.appendingPathComponent("sw/\(name).png"))
    }
    win.close()
  }
  static func reversals() async throws {
    for ms in [20, 40, 80, 120, 160, 220, 336, 700] {
      try await series(
        "E-\(ms)", .right, .medium, 3, false, [("open", [700]), ("close", [0]), ("reopen", [ms])])
    }
  }

  static func main() async throws {
    _ = NSApplication.shared
    precondition(!NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    if CommandLine.arguments.contains("--reversals-only") {
      try await reversals()
      return
    }

    // Test-only clock. Keep this private SwiftUI hook out of the application.
    let grid = [0, 1, 2, 3, 4, 6, 8, 10, 12, 16, 20, 24, 30, 36, 45, 60, 90]
    try await series(
      "K", .right, .medium, 3, false,
      ["initial", "entered", "menu-pin", "unpin-fold", "always-outranks-peek"].map { ($0, grid) })
    if CommandLine.arguments.contains("--fixed-only") { return }
    for i in 1...3 {
      for ms in [80, 120, 160, 220, 336, 700] {
        try await series(
          "A-\(i)-\(ms)", .right, .medium, 3, false, [("folded", [0]), ("open", [ms])])
      }
    }
    for ms in [40, 80, 120, 160, 220, 300, 450, 700] {
      try await series("B-\(ms)", .right, .medium, 3, false, [("open", [700]), ("shut", [ms])])
    }
    for ms in [40, 80, 120, 160, 220, 300, 450, 700] {
      try await series("C-\(ms)", .right, .medium, 3, false, [("open", [700]), ("first", [ms])])
    }
    for ms in [40, 80, 120, 160, 220, 300, 450, 700] {
      try await series(
        "D-\(ms)", .right, .medium, 3, false, [("open", [700]), ("first", [640]), ("third", [ms])])
    }
    try await reversals()
    for ms in [40, 80, 120, 160, 220, 300, 450, 700] {
      try await series(
        "F-\(ms)", .right, .medium, 3, false,
        [("open", [700]), ("first", [640]), ("dismiss", [ms])])
    }
    for ms in [40, 80, 120, 160, 220, 300, 450, 700] {
      try await series("G-\(ms)", .right, .medium, 3, false, [("open", [700]), ("hot", [ms])])
    }
    for ms in [50, 125, 220, 425, 625, 800, 950, 1200] {
      try await series("H-\(ms)", .right, .medium, 1, false, [("open", [700]), ("read", [ms])])
      try await series("I-\(ms)", .right, .medium, 1, false, [("open", [700]), ("clear", [ms])])
      try await series("J-\(ms)", .right, .medium, 1, false, [("open", [700]), ("spin", [ms])])
    }
  }
}
