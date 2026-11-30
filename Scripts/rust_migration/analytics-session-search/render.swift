import AppKit
import CodeRimUsageCore
import Foundation
import SwiftUI

@MainActor @_cdecl("search_fixture_entry")
func searchFixture() -> Int32 {
  do {
    _ = NSApplication.shared
    let args = CommandLine.arguments
    let destination = URL(fileURLWithPath: args[1])
    try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
    let defaults = UserDefaults(suiteName: "dev.coderim.offscreen.analytics-fixture")!
    defaults.set(true, forKey: "sessionsEnabled")
    defaults.set(true, forKey: "analyticsEnabled")
    defaults.set(false, forKey: "projectsEnabled")
    let database = try SQLiteDatabase(url: destination.appendingPathComponent("owned.sqlite"))
    let collector = CodexUsageCollector(database: database, roots: [], provider: .codex)
    let now = Date(timeIntervalSinceReferenceDate: 800_000_000)
    let use = TokenUsage(inputTokens: 80, cachedInputTokens: 12, outputTokens: 19)
    let source = (0..<12).map { i in
      SessionUsageSummary(
        id: "ses-\(i)", projectID: "p", projectName: "Study Café \(i)", startedAt: nil,
        lastActivityAt: now.addingTimeInterval(Double(i)), usage: use, models: [],
        directSubagentCount: 0, imageAttachmentCount: 0, parentSessionID: nil)
    }
    var snapshot = AnalyticsSnapshot(
      range: .allTime, interval: DateInterval(start: now.addingTimeInterval(-86400), end: now),
      through: now, usage: use, quality: .exact, buckets: [], models: [], projects: [],
      sessions: source)
    snapshot.indexedChats = (0..<6).map { i in
      IndexedChatUsage(
        id: "indexed-\(i)", title: "Indexed Résumé \(i)", totalTokens: Int64(i + 19), updatedAt: now
      )
    }
    let store = UsageStore(
      provider: .codex, analyticsSnapshots: [.allTime: snapshot],
      initialSnapshot: UsageSnapshot(
        today: use, week: use, month: use, allTime: use, quality: .exact, updatedAt: now),
      automaticallyRefresh: false, collector: collector, defaults: defaults)
    let nav = MenuNavigation()
    nav.usageRange = .allTime
    nav.sessionsRange = .allTime
    for style in [ColorScheme.light, .dark] {
      for screen in ["sessions", "ranked"] {
        for (i, q) in ["", "cafe 1", "resume 4", "missing chat", "2026-05"].enumerated() {
          let state = SettingsUsageAnalyticsState()
          state.sessionSearch = q
          let root =
            screen == "sessions"
            ? AnyView(SessionsAnalyticsView(fixtureQuery: q)) : AnyView(UsageSettingsAnalytics())
          let host = NSHostingView(
            rootView: root.environmentObject(nav).environmentObject(store).environmentObject(state)
              .defaultAppStorage(defaults).environment(\.colorScheme, style))
          host.sizingOptions = []
          let rect = NSRect(
            x: 0, y: 0, width: screen == "sessions" ? 450 : 820,
            height: screen == "sessions" ? 630 : 1250)
          let window = NSWindow(
            contentRect: rect, styleMask: [.borderless], backing: .buffered, defer: false)
          window.isReleasedWhenClosed = false
          window.appearance = NSAppearance(named: style == .light ? .aqua : .darkAqua)
          window.contentView = host
          host.frame = rect
          for _ in 0..<4 { host.layoutSubtreeIfNeeded() }
          let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
          host.cacheDisplay(in: host.bounds, to: rep)
          let raw = rep.representation(using: .png, properties: [:])!
          try raw.write(
            to: destination.appendingPathComponent(
              "\(screen)-\(style == .light ? "light":"dark")-\(i).png"))
          if style == .light && (i == 0 || i == 2) {
            func descendants(_ view: NSView) -> [NSView] {
              [view] + view.subviews.flatMap(descendants)
            }
            if i == 0,
              let field = descendants(host).compactMap({ $0 as? NSTextField }).first(where: {
                $0.isEditable
              })
            {
              field.stringValue = "cafe 1"
              let change = Notification(name: NSControl.textDidChangeNotification, object: field)
              field.delegate?.controlTextDidChange?(change)
              for _ in 0..<4 { host.layoutSubtreeIfNeeded() }
              let after = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
              host.cacheDisplay(in: host.bounds, to: after)
              try after.representation(using: .png, properties: [:])!.write(
                to: destination.appendingPathComponent("event-\(screen).png"))
              try "\(field.stringValue)|\(state.sessionSearch)".write(
                to: destination.appendingPathComponent("field-\(screen).txt"), atomically: false,
                encoding: .utf8)
            }
          }
          window.contentView = nil
          window.close()
        }
      }
    }
    return 0
  } catch {
    FileHandle.standardError.write(Data("\(error)\n".utf8))
    return 1
  }
}
