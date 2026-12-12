import AppKit
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import CoreText
import os
#endif

/// Reference-pixel measurements use the conversion in NotchDesign.
enum NotchLayout {
    // The notch body
    /// The depth the design frame fixes: a 44pt ring with an even margin
    /// either side of it.
    static let sideBodyDepth = NotchDesign.px(186)

    /// Horizontal labels consume depth instead of stack length; preserve the reference ring margin.
    static func bodyDepth(for edge: NotchEdge) -> CGFloat {
        edge.isVertical ? sideBodyDepth : 2 * sideRingMargin + cellExtent
    }

    /// Clear space between the ring and the bezel, from the design frame.
    private static var sideRingMargin: CGFloat { (sideBodyDepth - ringDiameter) / 2 }

    /// The same margin on every edge — on a horizontal one it is the gap above
    /// the ring rather than beside it, but it is the same distance.
    static func ringMargin(for edge: NotchEdge) -> CGFloat { sideRingMargin }

    static let curlRadius   = NotchDesign.px(103)
    /// A small inverse fillet joins a flush bar to the bezel without the full flare.
    static let bezelFillet  = NotchDesign.px(28)
    static let cornerRadius = NotchDesign.px(78.8)
    static let padTop       = NotchDesign.px(69.5)   // body top -> first ring
    static let padBottom    = NotchDesign.px(50.1)   // last label -> body bottom
    static let cellSpacing  = NotchDesign.px(83.5)   // label bottom -> next ring top

    // The resting pill. Not in the design frame — it is the notch folded away,
    // sized to read as a deliberate handle rather than a sliver of chrome.
    static let pillWidth  = NotchDesign.px(26)
    static let pillHeight = NotchDesign.px(210)
    /// The pill is small, so the region that wakes it is deliberately larger.
    static let pillHotZone = NotchDesign.px(90)
    /// Keep the wake margin shallow so nearby menu-bar work does not open the notch.
    static let pillHotMargin = NotchDesign.px(32)

    // A provider cell
    static let ringDiameter  = NotchDesign.px(117)   // 44pt, the design spec's anchor
    static let trackStroke   = NotchDesign.px(15.5)
    static let progressStroke = NotchDesign.px(8)
    static let glyphSize     = NotchDesign.px(46)
    static let ringLabelGap  = NotchDesign.px(26.9)

    // The activity indicator. Not in the design frame — sized to sit in the gap
    // between the glyph (46px across) and the inside edge of the track (86px),
    // so it never crowds either.
    static let activityDiameter = NotchDesign.px(72)
    static let activityStroke   = NotchDesign.px(5.5)

    // With the reference 70pt body, the arc and hover disc share the bottom flare centre:
    // flare radius 38.5pt, arc radius 28.5pt, disc diameter 46.5pt.
    static let orbDiameter = NotchDesign.px(124)
    static let orbStroke   = NotchDesign.px(18)
    /// Distance from the flare's curve in to the resting arc.
    static let orbGap      = NotchDesign.px(27)
    /// Radius of the resting arc: the flare's radius, less the gap.
    static var orbArcRadius: CGFloat { curlRadius - orbGap }
    /// Trace the actual convex corner, including hardware rounding, with the same gap used inside a
    /// flare.
    static func orbConvexArcRadius(corner: CGFloat) -> CGFloat { corner + orbGap }

    /// Offset diagonally by the corner, gap and orb radius so the disc stays outside a flush bar.
    static func orbCornerOffset(corner: CGFloat) -> CGFloat {
        (corner + orbGap + orbDiameter / 2) / 2.0.squareRoot()
    }
    static let orbGlyph    = NotchDesign.px(56)
    /// Grow the concentric arc a full stroke beyond the flare to bury it in the notch. Shrinking would
    /// pull it visibly away.
    static var orbMergeScale: CGFloat { (curlRadius + orbStroke) / orbArcRadius }
    /// Generous, like the pill's — it is a small target on a screen edge.
    static let orbHotZone  = NotchDesign.px(152)
    static let controlDiameter = NotchDesign.px(96)

    // The hover tooltip
    static let cardWidth     = NotchDesign.px(600)
    static let cardCorner    = NotchDesign.px(49.5)
    static let cardPadding   = NotchDesign.px(32)
    static let tailLength    = NotchDesign.px(48)
    static let tailHeight    = NotchDesign.px(64)
    static let tailGap       = NotchDesign.px(28)    // tail tip -> notch body edge
    static let barHeight     = NotchDesign.px(10.5)
    static let headerGap     = NotchDesign.px(17)    // glyph -> title
    static let headerToBlock = NotchDesign.px(21)
    static let labelToBar    = NotchDesign.px(16.8)
    static let barToUsed     = NotchDesign.px(17.8)
    static let blockSpacing  = NotchDesign.px(20)
    static let sessionRowGap = NotchDesign.px(10)   // the two lines of one session
    static let accountRowHeight: CGFloat = 22
    /// The spinner beside a session's status. Sized against the body text's cap
    /// (18px) rather than picked by eye, so it reads as part of the word rather
    /// than a bullet pinned near it.
    static let statusDot       = NotchDesign.px(17)
    static let statusDotStroke = NotchDesign.px(3.4)
    static let statusDotGap    = NotchDesign.px(11)
    static let hairline      = NotchDesign.px(2.5)  // rule above the session list

    // Codex account activity
    static let codexUsageTop   = NotchDesign.px(20)
    static let codexMetricTop  = NotchDesign.px(14)
    static let codexMetricRowGap = NotchDesign.px(8)
    static let codexMetricRowHeight = NotchDesign.px(40)
    static let codexMetricHeight = 5 * codexMetricRowHeight + 4 * codexMetricRowGap
    static let codexMetricBottom = NotchDesign.px(14)
    static let codexUsageRowGap = NotchDesign.px(12)
    static let codexChartTop   = NotchDesign.px(15)
    static let codexChartHeight = NotchDesign.px(115)

    /// The percent label's line box. Fixed rather than intrinsic so the panel
    /// geometry can be worked out in AppKit before SwiftUI lays anything out.
    static let percentLineHeight: CGFloat = {
        let font = NSFont.systemFont(ofSize: NotchDesign.fontSize(capPixels: 27), weight: .semibold)
        return ceil(font.ascender - font.descender + font.leading)
    }()

    static let cardTitleLineHeight: CGFloat = lineHeight(
        NSFont.systemFont(ofSize: NotchDesign.fontSize(capPixels: 26), weight: .semibold)
    )
    /// The card's body face. Held rather than rebuilt at each use: the line
    /// height below and the wrap measurement in `bodyTextHeight` have to be
    /// measuring the same font, or the budget and the text disagree.
    nonisolated(unsafe) static let cardBodyFont = NSFont.systemFont(
        ofSize: NotchDesign.fontSize(capPixels: 18), weight: .regular
    )
    static let cardBodyLineHeight: CGFloat = lineHeight(cardBodyFont)

    /// How wide a line of body text is inside the card.
    static var cardTextWidth: CGFloat { cardWidth - 2 * cardPadding }

    /// Measure wrapping and round up to whole line boxes so multi-line error guidance is not clipped.
    static func bodyTextHeight(_ text: String) -> CGFloat {
        guard !text.isEmpty else { return cardBodyLineHeight }
        #if CODERIM_RUST_ACCOUNTING
        // Printing and offscreen drawing can supply their own graphics context.
        // Only share the context-free measurements used during ordinary layout.
        if NSGraphicsContext.current == nil,
           let height = text.utf8.withContiguousStorageIfAvailable({ bytes -> CGFloat in
               _ = observeTextEnvironment
               var generation: UInt64 = 0
               let cached = cachedTextHeight(bytes, generation: &generation)
               if cached > 0 { return cached }
               let measured = measureBodyText(text)
               if generation != 0 {
                   storeTextHeight(measured, bytes, generation: generation)
               }
               return measured
           }) {
            return height
        }
        #endif
        return measureBodyText(text)
    }

    #if CODERIM_RUST_ACCOUNTING
    // Match UTF-8 exactly. Swift String equality also accepts canonical equivalents.
    // Never hold the lock while measuring with AppKit, which can reenter layout.
    private struct HeightCache {
        var generation: UInt64 = 1
        var next = 0
        var entries: [([UInt8], CGFloat)] = []

        func height(for bytes: UnsafeBufferPointer<UInt8>) -> CGFloat {
            guard let text = bytes.baseAddress else { return 0 }
            for (key, height) in entries where key.count == bytes.count {
                let matches = key.withUnsafeBufferPointer { stored in
                    guard let start = stored.baseAddress else { return false }
                    return memcmp(start, text, bytes.count) == 0
                }
                if matches { return height }
            }
            return 0
        }

        mutating func insert(_ value: CGFloat, for bytes: UnsafeBufferPointer<UInt8>, at epoch: UInt64) {
            guard epoch == generation, value.isFinite, value > 0, height(for: bytes) == 0 else { return }
            if entries.count < 16 {
                entries.append((Array(bytes), value))
            } else {
                entries[next].0.removeAll(keepingCapacity: true)
                entries[next].0.append(contentsOf: bytes)
                entries[next].1 = value
                next = (next + 1) % 16
            }
        }
    }

    private static let heights = OSAllocatedUnfairLock(initialState: HeightCache())

    // A missed lookup returns the epoch for publication after measurement.
    static func cachedTextHeight(_ bytes: UnsafeBufferPointer<UInt8>, generation: inout UInt64) -> CGFloat {
        guard (1...1024).contains(bytes.count) else {
            generation = 0
            return 0
        }
        return heights.withLockUnchecked {
            generation = $0.generation
            return $0.height(for: bytes)
        }
    }

    static func storeTextHeight(_ value: CGFloat, _ bytes: UnsafeBufferPointer<UInt8>, generation: UInt64) {
        guard (1...1024).contains(bytes.count) else { return }
        heights.withLockUnchecked { $0.insert(value, for: bytes, at: generation) }
    }

    private static func invalidateTextHeights() {
        heights.withLock {
            $0.entries.removeAll(keepingCapacity: true)
            $0.next = 0
            $0.generation &+= 1
        }
    }

    private static let observeTextEnvironment: Void = {
        // The observers live for the lifetime of this process-wide, fixed-font cache.
        let registered = Notification.Name(kCTFontManagerRegisteredFontsChangedNotification as String)
        for name in [NSFont.fontSetChangedNotification, registered, NSLocale.currentLocaleDidChangeNotification,
                     NSApplication.didChangeScreenParametersNotification] {
            _ = NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { _ in
                invalidateTextHeights()
            }
        }
        _ = DistributedNotificationCenter.default().addObserver(forName: registered, object: nil, queue: nil) { _ in
            invalidateTextHeights()
        }
    }()
    #endif

    private static func measureBodyText(_ text: String) -> CGFloat {
        let bounds = (text as NSString).boundingRect(
            with: CGSize(width: cardTextWidth, height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: [.font: cardBodyFont]
        )
        let lines = max(1, Int((bounds.height / cardBodyLineHeight).rounded(.up)))
        return CGFloat(lines) * cardBodyLineHeight
    }

    private static func lineHeight(_ font: NSFont) -> CGFloat {
        ceil(font.ascender - font.descender + font.leading)
    }

    /// Ring plus its percent label.
    static var cellExtent: CGFloat { ringDiameter + ringLabelGap + percentLineHeight }

    /// Vertical cells include the label; horizontal labels consume depth, so only the ring occupies
    /// this axis.
    static func cellAlong(for edge: NotchEdge) -> CGFloat {
        edge.isVertical ? cellExtent : ringDiameter
    }

    /// Ring centre to ring centre.
    static func cellPitch(for edge: NotchEdge) -> CGFloat {
        cellAlong(for: edge) + cellSpacing
    }

    /// Vertical padding measures different endpoints: first ring versus last label. Horizontal ends
    /// both pad a ring, so use their mean to keep the stack centred.
    static func padStart(for edge: NotchEdge) -> CGFloat {
        edge.isVertical ? padTop : (padTop + padBottom) / 2
    }

    static func padEnd(for edge: NotchEdge) -> CGFloat {
        edge.isVertical ? padBottom : (padTop + padBottom) / 2
    }

    /// The ring leads each cell; labels follow along vertical stacks only.
    static func ringCenter(index: Int, edge: NotchEdge = .right,
                           flare: CGFloat = curlRadius) -> CGFloat {
        flare + padStart(for: edge) + ringDiameter / 2
            + CGFloat(index) * cellPitch(for: edge)
    }

    /// Height of the notch body for a given number of provider cells.
    static func bodyLength(cellCount: Int, edge: NotchEdge = .right) -> CGFloat {
        let start = padStart(for: edge), end = padEnd(for: edge)
        guard cellCount > 0 else { return start + end }
        return start
            + CGFloat(cellCount) * cellAlong(for: edge)
            + CGFloat(cellCount - 1) * cellSpacing
            + end
    }

    /// Centre of the settings orb: the same point the notch's bottom flare
    /// curves around, which is what makes the arc parallel that curve.
    static func orbCenterAlong(cellCount: Int, edge: NotchEdge = .right) -> CGFloat {
        shapeLength(cellCount: cellCount, edge: edge)
    }

    /// Distance in from the screen edge, matching the flare's centre.
    static var orbInsetFromEdge: CGFloat { curlRadius }

    /// Reserve the actual end flare; hardware-flush bars use the smaller bezel fillet.
    static func shapeLength(cellCount: Int, edge: NotchEdge = .right,
                            flare: CGFloat = curlRadius) -> CGFloat {
        bodyLength(cellCount: cellCount, edge: edge) + 2 * flare
    }

#if CODERIM_RUST_ACCOUNTING
    // The same AppKit font and design measurements feed drawing, placement and hit testing.
    private static let cardMetrics = cr_card_metrics(
        header: 2 * cardPadding + max(glyphSize, cardTitleLineHeight), header_gap: headerToBlock,
        account_block: headerToBlock + accountRowHeight, today_block: headerToBlock + cardBodyLineHeight,
        full_row: 2 * cardBodyLineHeight + labelToBar + barHeight + barToUsed,
        body_line: cardBodyLineHeight, spacing: blockSpacing,
        group_extra: cardBodyLineHeight + NotchDesign.px(12) + 2 * NotchDesign.px(16),
        group_gap: NotchDesign.px(28) - blockSpacing, group_bottom: NotchDesign.px(8),
        token_block: codexUsageTop + hairline + blockSpacing + codexMetricTop + codexMetricHeight
            + codexMetricBottom + hairline + 2 * cardBodyLineHeight + codexUsageRowGap + codexChartTop + codexChartHeight,
        session_section: blockSpacing + hairline + blockSpacing,
        session_row: 2 * cardBodyLineHeight + sessionRowGap, hidden_line: blockSpacing + cardBodyLineHeight
    )

    private static func cardFlags(hasAccount: Bool, hasToday: Bool, hasBlock: Bool, hasTokens: Bool) -> UInt32 {
        UInt32((hasAccount ? CR_CARD_ACCOUNT : 0) | (hasToday ? CR_CARD_TODAY : 0)
            | (hasBlock ? CR_CARD_BLOCK : 0) | (hasTokens ? CR_CARD_TOKENS : 0))
    }
#endif

    /// The tooltip's height for a given number of limit windows and live
    /// sessions. Worked out here rather than left to SwiftUI so the hover region
    /// can be computed before the card is ever laid out.
    static func cardHeight(windowCount: Int, groupCount: Int = 0, sessionCount: Int = 0,
                           sessionCap: Int = defaultSessionCap,
                           statusMessage: String? = nil,
                           blockMessage: String? = nil,
                           hasTokenUsage: Bool = false,
                           hasTodaysTokens: Bool = false,
                           hasAccountRow: Bool = false,
                           compactRowCount: Int = 0) -> CGFloat {
#if CODERIM_RUST_ACCOUNTING
        let content = cr_card_content(windows: Int64(windowCount), compact: Int64(compactRowCount),
            groups: Int64(groupCount), sessions: Int64(sessionCount), cap: Int64(sessionCap),
            flags: cardFlags(hasAccount: hasAccountRow, hasToday: hasTodaysTokens,
                             hasBlock: blockMessage != nil, hasTokens: hasTokenUsage),
            status_height: windowCount > 0 ? 0 : bodyTextHeight(statusMessage ?? ""),
            block_height: blockMessage.map { Double(bodyTextHeight($0)) } ?? 0)
        return cr_notch_card_height(cardMetrics, content)
#else
        let header = max(glyphSize, cardTitleLineHeight)
        var height = 2 * cardPadding + header
        if hasAccountRow { height += headerToBlock + accountRowHeight }
        if hasTodaysTokens {
            height += headerToBlock + cardBodyLineHeight
        }

        // The blocked line sits under the header, above everything else — it
        // is the reading that stops you working, so it leads.
        if let blockMessage {
            height += headerToBlock + bodyTextHeight(blockMessage)
        }

        if windowCount > 0 {
            let fullCount = windowCount - compactRowCount
            // A full window row: label + bar + summary.
            let fullBlock = 2 * cardBodyLineHeight + labelToBar + barHeight + barToUsed
            // A compact (count-only) row: a single SplitRow line.
            let compactBlock = cardBodyLineHeight
            height += headerToBlock
                + CGFloat(fullCount) * fullBlock
                + CGFloat(compactRowCount) * compactBlock
                + CGFloat(windowCount - 1) * blockSpacing
            if groupCount > 0 {
                // Each group adds a title line, spacing (12), and 16px vertical padding inside the box
                let groupExtra = cardBodyLineHeight + NotchDesign.px(12) + 2 * NotchDesign.px(16)
                height += CGFloat(groupCount) * groupExtra
                
                if groupCount > 1 {
                    // We use 28px between groups instead of the default 20px (blockSpacing)
                    height += CGFloat(groupCount - 1) * (NotchDesign.px(28) - blockSpacing)
                }
                
                // Extra padding at the very bottom
                height += NotchDesign.px(8)
            }
        } else {
            // The status message, at whatever height it actually wraps to.
            height += headerToBlock + bodyTextHeight(statusMessage ?? "")
        }

        if hasTokenUsage {
            height += codexUsageTop + hairline + blockSpacing
                + codexMetricTop + codexMetricHeight + codexMetricBottom
                + hairline
                + 2 * cardBodyLineHeight
                + codexUsageRowGap
                + codexChartTop + codexChartHeight
        }

        if sessionCount > 0 {
            let shown = min(sessionCount, max(0, sessionCap))
            let row = 2 * cardBodyLineHeight + sessionRowGap
            height += blockSpacing + hairline + blockSpacing
                + CGFloat(shown) * row
                + CGFloat(max(0, shown - 1)) * blockSpacing
            // The "and N more" line, which only exists when something is hidden.
            if sessionCount > shown {
                height += blockSpacing + cardBodyLineHeight
            }
        }
        return height
#endif
    }

    /// Drawing, tooltip placement and mouse hit testing share every row flag.
    static func cardHeight(for snapshot: ProviderSnapshot, sessionCount: Int = 0,
                           sessionCap: Int = defaultSessionCap, now: Date,
                           showsAccountAction: Bool = false) -> CGFloat {
        cardHeight(windowCount: snapshot.windows.count, groupCount: snapshot.namedWindowGroupCount,
            sessionCount: sessionCount, sessionCap: sessionCap,
            statusMessage: snapshot.statusMessage, blockMessage: snapshot.block?.summary(now: now),
            hasTodaysTokens: snapshot.showsLocalTokens,
            hasAccountRow: snapshot.accountPlanLabel != nil || showsAccountAction,
            compactRowCount: snapshot.compactRowCount)
    }


    /// Reserve half a tooltip beyond the first/last ring: height on vertical edges, width on horizontal
    /// edges. Scale notch margins only; tooltip text keeps its screen-point size.
    static func slack(for edge: NotchEdge,
                      maxCardHeight: @autoclosure () -> CGFloat = defaultMaxCardHeight,
                      notchScale: CGFloat = 1) -> CGFloat {
        edge.isVertical
            ? max(endSlack * notchScale, maxCardHeight() / 2 + cardCorner)
            : max(endSlack * notchScale, cardWidth / 2 + cardCorner)
    }

    private static let endSlack = NotchDesign.px(300)

    /// The busiest provider that occurs — Claude, with four limit windows.
    /// The tallest card is sized for it, since the panel is sized once for the
    /// whole stack and has to hold whichever card is worst.
    static let maxWindowCount = 4

    /// Fit as many rows as the screen budget allows, then summarize the rest. Search using cardHeight
    /// rather than maintaining an inverse of its layout formula.
    static func sessionsFitting(cardBudget: CGFloat, windowCount: Int,
                                groupCount: Int = 2,
                                hasTokenUsage: Bool = false,
                                hasTodaysTokens: Bool = false,
                                hasAccountRow: Bool = false) -> Int {
#if CODERIM_RUST_ACCOUNTING
        let content = cr_card_content(windows: Int64(windowCount), compact: 0, groups: Int64(groupCount),
            sessions: 0, cap: 0, flags: cardFlags(hasAccount: hasAccountRow, hasToday: hasTodaysTokens,
                                                hasBlock: false, hasTokens: hasTokenUsage),
            status_height: cardBodyLineHeight, block_height: 0)
        return Int(cr_notch_sessions_fitting(cardMetrics, content, cardBudget, Int32(sessionCeiling)))
#else
        var fits = 0
        for n in 1...sessionCeiling {
            // Costed as though something were still hidden, so that admitting
            // the nth row can never be what pushes the summary line off the
            // bottom of the card.
            let height = cardHeight(windowCount: windowCount, groupCount: groupCount,
                                    sessionCount: n + 1, sessionCap: n,
                                    hasTokenUsage: hasTokenUsage,
                                    hasTodaysTokens: hasTodaysTokens,
                                    hasAccountRow: hasAccountRow)
            guard height <= cardBudget else { break }
            fits = n
        }
        return fits
#endif
    }

    /// Past this many rows the list has stopped being glanceable, and counting
    /// the rest is the kinder answer however much room the screen has.
    static let sessionCeiling = 12

    /// What to assume before the panel knows which screen it is on. The figure
    /// that shipped, so nothing about the default placement moves.
    static let defaultSessionCap = 4

    /// Budget the tallest card without extending the transparent panel beyond its screen.
    static func maxCardHeight(sessionCap: Int, hasTokenUsage: Bool = false,
                              hasTodaysTokens: Bool = false,
                              hasAccountRow: Bool = false) -> CGFloat {
        cardHeight(windowCount: maxWindowCount, groupCount: 2,
                   sessionCount: sessionCap + 1, sessionCap: sessionCap,
                   hasTokenUsage: hasTokenUsage,
                   hasTodaysTokens: hasTodaysTokens,
                   hasAccountRow: hasAccountRow)
    }

    static let defaultMaxCardHeight = maxCardHeight(sessionCap: defaultSessionCap)

    /// How far the panel reaches inward from the bezel, past the notch itself,
    /// so the tooltip has somewhere to live. Beside the stack on a side edge,
    /// below or above it on a horizontal one.
    static func tooltipDepth(for edge: NotchEdge,
                             maxCardHeight: CGFloat = defaultMaxCardHeight) -> CGFloat {
        (edge.isVertical ? cardWidth : maxCardHeight) + tailLength + tailGap
    }
}
