import AppKit
import SwiftUI
import Vision

@MainActor
private final class State: ObservableObject {
  @Published var expanded = false
  var toggles = 0
}

@MainActor
private struct Fixture: View {
  @ObservedObject var state: State
  let rows: [AgentSession]
  let now: Date
  let cap: Int
  var body: some View {
    SessionList(
      summary: ActivitySummary(sessions: rows)!, now: now, cap: cap,
      isExpanded: state.expanded,
      onToggleExpansion: {
        state.expanded.toggle()
        state.toggles += 1
      }, tokenTotals: ["live.0": 123_456, "live.2": 27, "live.6": 9_784]
    )
    .environment(\.colorScheme, .dark)
    .environment(\.locale, Locale(identifier: "en_US"))
    .environment(\.timeZone, TimeZone(secondsFromGMT: 0)!)
    .padding(16)
    .frame(width: 410, height: 460, alignment: .topLeading)
    .background(Color.black)
  }
}

@main
private enum Render {
  @MainActor static func main() throws {
    let args = CommandLine.arguments
    let out = URL(fileURLWithPath: args[1], isDirectory: true)
    let bench = args.count > 2 && args[2] == "bench"
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.finishLaunching()
    let now = Date(timeIntervalSinceReferenceDate: 789_123_456)
    let count = bench ? Int(args[3])! : 8
    let states: [AgentSession.State] = [.waiting, .idle, .unavailable, .idle]
    let sessions = (0..<count).map { i in
      let parent: AgentSession.ParentThread? =
        switch i % 8 {
        case 1, 3: .init(id: "t.\(i-i%8)", title: "Parent \(i-i%8)")
        case 4: .init(id: "missing.\(i)", title: "Restored parent")
        default: nil
        }
      return AgentSession(
        id: "live.\(i)", name: "Session \(i)", detail: "Workspace \(i)",
        state: states[i % 4], waitingFor: i % 4 == 0 ? "Review requested" : nil,
        since: now.addingTimeInterval(-Double(i)), codexThreadID: "t.\(i)",
        parentThread: parent, remoteHostID: i % 8 == 6 ? "remote-test" : nil)
    }
    let state = State()
    let view = Fixture(state: state, rows: sessions, now: now, cap: 2)
    let host = NSHostingView(rootView: view)
    let window = NSWindow(
      contentRect: NSRect(x: 700, y: 300, width: 410, height: 460), styleMask: [.titled],
      backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    window.backgroundColor = .black
    window.appearance = NSAppearance(named: .darkAqua)
    window.title = "CodeRim synthetic session list"
    window.setAccessibilityTitle("CodeRim synthetic session list")
    window.orderFrontRegardless()
    func settle(_ delay: TimeInterval) {
      let end = Date().addingTimeInterval(delay)
      while Date() < end {
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
      }
      host.layoutSubtreeIfNeeded()
      window.displayIfNeeded()
    }
    settle(0.3)
    if bench {
      let start = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
      for i in 0..<45 {
        host.rootView = Fixture(
          state: state, rows: sessions, now: now.addingTimeInterval(Double(i + 1)), cap: 1 + i % 3)
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
      }
      let elapsed = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - start
      print(count, Double(elapsed) / 45.0)
      return
    }
    for phase in 0..<3 {
      settle(0.3)
      guard state.toggles == phase, state.expanded == (phase == 1) else {
        throw CocoaError(.userCancelled)
      }
      let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
      host.cacheDisplay(in: host.bounds, to: rep)
      let png = rep.representation(using: .png, properties: [:])!
      try png.write(to: out.appendingPathComponent("\(phase).png"))
      let request = VNRecognizeTextRequest()
      request.recognitionLanguages = ["en-US"]
      request.usesLanguageCorrection = false
      try VNImageRequestHandler(data: png).perform([request])
      let target = phase == 1 ? "show less" : "and 4 more"
      let matches = (request.results ?? []).filter {
        $0.topCandidates(1).first?.string.lowercased().hasPrefix(target) == true
      }
      let labels = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
      try JSONEncoder().encode(labels).write(to: out.appendingPathComponent("\(phase).json"))
      guard matches.count == 1, let match = matches.first else {
        FileHandle.standardError.write(Data("Missing unique disclosure label \(target).\n".utf8))
        exit(4)
      }
      if phase == 2 { break }
      let point = NSPoint(
        x: match.boundingBox.midX * host.bounds.width,
        y: match.boundingBox.midY * host.bounds.height)
      func event(_ type: NSEvent.EventType) -> NSEvent {
        NSEvent.mouseEvent(
          with: type, location: point, modifierFlags: [],
          timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
          context: nil, eventNumber: phase + 1, clickCount: 1, pressure: 1)!
      }
      app.postEvent(event(.leftMouseUp), atStart: true)
      window.sendEvent(event(.leftMouseDown))
      if let release = app.nextEvent(
        matching: .leftMouseUp, until: Date(), inMode: .default, dequeue: true)
      {
        window.sendEvent(release)
      }
    }
    window.orderOut(nil)
  }
}
