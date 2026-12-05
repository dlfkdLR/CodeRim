import Foundation

func require(_ condition: Bool, _ reason: @autoclosure () -> String) {
    guard condition else {
        FileHandle.standardError.write(Data((reason() + "\n").utf8))
        exit(1)
    }
}

func legacySchedule(_ anchor: Date) -> some TimelineSchedule { RELEASED_SCHEDULE }
func displayed(_ last: Date?, _ tick: Date) -> String {
    guard let last else { return "Checking…" }
    RELEASED_CLOCK
    // Previously linked clients still call the C function for these same native timeline dates.
    let bucket = seconds < 5 ? 0 : seconds < 60 ? seconds : seconds - seconds % 60
    require(cr_mobile_dashboard_display_seconds(tick.timeIntervalSince(last)) == UInt64(bucket),
            "Legacy dashboard clock differs at elapsed time \(tick.timeIntervalSince(last))")
    return RELEASED_LABEL
}
var ticks = 0, schedules = 0, drawn = 0
var visible = [String:Int]()
let days: [Double] = [-900_000_000, 0, 32_768, 536_870_910, 837_562_121, 1_073_741_820]
let offsets: [Double] = [-160.75, -1.05, 0, 0.003, 3.997, 80.033]
let ages: [Double?] = [nil, -86_401.5, -180, -0.001, 0, 0.9999, 4.9999, 5, 59, 59.9999, 60, 119.995, 3601, 86_000.125]
for day in days {
    for fraction in [0.0, 0.25, 0.999_999_95] {
        let anchor = Date(timeIntervalSinceReferenceDate: day + fraction)
        for offset in offsets {
            let start = anchor.addingTimeInterval(offset)
            for age in ages {
                let last = age.map { anchor.addingTimeInterval(-$0) }
                for mode in [TimelineScheduleMode.normal, .lowFrequency] {
                    var candidate = RelayRefreshSchedule(anchor: anchor, lastRefresh: last).entries(from: start, mode: mode)
                    var next = candidate.next(), shown = ""
                    for (i, original) in legacySchedule(anchor).entries(from: start, mode: mode).prefix(362).enumerated() {
                        if i == 0 { require(next == original, "initial tick") }
                        if let d = next, d <= original {
                            require(d == original, "Off-grid tick \(anchor.timeIntervalSinceReferenceDate) offset \(offset), age \(age as Any), step \(i): \(d.timeIntervalSinceReferenceDate) / \(original.timeIntervalSinceReferenceDate)")
                            shown = displayed(last, d)
                            drawn += 1
                            next = candidate.next()
                        }
                        let expected = displayed(last, original)
                        require(shown == expected, "Label mismatch \(day), \(fraction), \(offset), \(age as Any), \(i): \(shown) / \(expected)")
                        visible[expected, default: 0] += 1
                        ticks += 1
                    }
                    schedules += 1
                }
            }
        }
    }
}
let t = Date(timeIntervalSinceReferenceDate: 841_000_000.25)
let minuteOld = t.addingTimeInterval(-60)
let schedule = RelayRefreshSchedule(anchor:t, lastRefresh:minuteOld).entries(from:t,mode:.normal)
let hour = schedule.prefix(while: { $0 < t.addingTimeInterval(3600) }).count
precondition(hour == 60)
let empty = RelayRefreshSchedule(anchor:t, lastRefresh:nil).entries(from:t,mode:.normal)
precondition(Array(empty.prefix(3)) == [t])
let summary = ["schedules": schedules, "originalTicks": ticks, "candidateTicks": drawn,
               "distinctLabels": visible.count, "baselineHour": 3600, "candidateHour": hour]
print(String(decoding: try JSONSerialization.data(withJSONObject: summary, options: [.sortedKeys]), as: UTF8.self))
