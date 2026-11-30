import Foundation

let calendars: [Calendar.Identifier] = [.gregorian, .iso8601, .buddhist, .chinese, .coptic,
    .ethiopicAmeteMihret, .ethiopicAmeteAlem, .hebrew, .indian, .islamic, .islamicCivil,
    .japanese, .persian, .republicOfChina, .islamicTabular, .islamicUmmAlQura]
let zones = ["UTC", "America/New_York", "Europe/Dublin", "Asia/Kathmandu", "Australia/Lord_Howe",
             "Pacific/Apia", "Africa/Casablanca", "Asia/Seoul", "America/Sao_Paulo", "Pacific/Chatham"]
let base: [Double] = [-2177452800, -1.000001, 0, 286890300, 978307200, 1325239200,
                      1583650800, 1604210400, 1633188600, 1741503600, 1762063200, 4102444800]
let bench = CommandLine.arguments.count > 1
let loops = bench ? 1500 : calendars.count * zones.count * base.count
var checksum: UInt64 = 0
var data = Data()
var windows = 0
var bins = 0
func emit(_ value: Double) {
    var bits = value.bitPattern.littleEndian
    checksum &+= bits
    if !bench { withUnsafeBytes(of: &bits) { data.append(contentsOf: $0) } }
}
let start = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
for i in 0..<loops {
    var calendar = Calendar(identifier: bench ? .gregorian : calendars[i % calendars.count])
    calendar.timeZone = TimeZone(identifier: zones[bench ? 1 : i / calendars.count % zones.count])!
    let rangeIndex = bench ? Int(CommandLine.arguments[1])! : i % 4
    let ranges: [AnalyticsRange] = bench ? [AnalyticsRange.allCases[rangeIndex]] : AnalyticsRange.allCases
    let epoch = base[bench ? 9 : (i / (calendars.count * zones.count)) % base.count]
    let end = Date(timeIntervalSince1970: epoch + [-0.000001, 0, 0.000001, 12345.6789][i % 4])
    let age = [0, 1, 119, 120, 121, 540][i % 6]
    let oldest = calendar.date(byAdding: .month, value: -age, to: end)
    for range in ranges {
        #if CODERIM_RUST_ACCOUNTING
        let (interval, buckets) = range.schedule(through: end, calendar: calendar, oldestEvent: oldest)
        #else
        let interval = range.interval(through: end, calendar: calendar, oldestEvent: oldest)
        let buckets = range.bucketIntervals(through: end, calendar: calendar, oldestEvent: oldest)
        #endif
        if !bench {
            let standalone = range.interval(through: end, calendar: calendar, oldestEvent: oldest)
            precondition(standalone.start.timeIntervalSinceReferenceDate.bitPattern == interval.start.timeIntervalSinceReferenceDate.bitPattern)
            let standaloneBuckets = range.bucketIntervals(through: end, calendar: calendar, oldestEvent: oldest)
            precondition(standaloneBuckets == buckets)
        }
        windows += 1
        bins += buckets.count
        emit(interval.start.timeIntervalSinceReferenceDate)
        emit(interval.end.timeIntervalSinceReferenceDate)
        emit(Double(buckets.count))
        for bucket in buckets {
            emit(bucket.start.timeIntervalSinceReferenceDate)
            emit(bucket.end.timeIntervalSinceReferenceDate)
        }
    }
}
let cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - start
if bench {
    print(windows, bins, checksum, Double(cpu) / Double(windows))
} else {
    FileHandle.standardOutput.write(data)
    FileHandle.standardError.write(Data("\(windows) ranges, \(bins) buckets\n".utf8))
}
