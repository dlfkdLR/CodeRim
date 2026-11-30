import Foundation

struct Inputs {
    private var seed: UInt64
    init(_ seed: Int) { self.seed = UInt64(seed) }
    mutating func pick(_ bound: Int) -> Int {
        seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        return Int((seed >> 32) % UInt64(bound))
    }
}

func makeSessions(_ seed: Int, _ count: Int, _ shape: Int) -> [AgentSession] {
    var random = Inputs(seed)
    let accents = ["é", "e\u{301}", "가", "가", "0", "1", "\u{0}", "K", "K"]
    let states: [AgentSession.State] = [.waiting,.busy,.idle,.unavailable]
    let times: [Double] = [-.infinity,-100,-Double.leastNonzeroMagnitude,-0.0,0,.leastNonzeroMagnitude,0.5,1,1.0.nextUp,.infinity]
    let ids = (0..<count).map { i in shape == 4 ? "session.\(accents[i%accents.count])" : "s.\(i)" }
    var result: [AgentSession] = []
    for i in 0..<count {
        let parentIndex: Int? = switch shape {
        case 0: nil
        case 1: i == 0 ? nil : i-1
        case 2: i == 0 ? nil : 0
        case 3: (i+1)%count
        default: random.pick(5) == 0 ? nil : random.pick(count+3)
        }
        let parent: AgentSession.ParentThread? = parentIndex.map {
            .init(id: $0<count ? "thread.\($0)" : "missing.\($0)",title:"제목.\(i)")
        }
        let remote = shape < 4 ? nil : [nil,"remote-e\u{301}","remote-é","local","remote","  other  "][random.pick(6)]
        let stamp = seed%89 == 0 && i==2 ? Double.nan : times[random.pick(times.count)]
        let key = shape == 5 && i%6 == 0 ? "claude.sub.\(i)" : ids[i]
        result.append(AgentSession(id:key,name:"agent \(i)",detail:"detail\(i)",state:states[random.pick(4)],
            waitingFor:i%3==0 ? "입력":nil,since:Date(timeIntervalSinceReferenceDate:stamp),
            codexThreadID:shape==5 && i%2==0 ? nil : "thread.\(i)",
            parentThread:parent,remoteHostID:remote,transcriptID:shape==5 ? "thread.\(i)" : nil))
    }
    if shape>=4 && result.count>1 {
        for i in (1..<result.count).reversed() { result.swapAt(i,random.pick(i+1)) }
    }
    return result
}

func string(_ text: String?) -> String { text.map { Data($0.utf8).base64EncodedString() } ?? "-" }
func rowText(_ row: ActivitySummary.Row) -> String {
    let x=row.session
    return [string(x.id),string(x.name),string(x.detail),String(describing:x.state),
            String(x.since.timeIntervalSinceReferenceDate.bitPattern),string(x.remoteHostID),
            string(x.parentThread?.id),string(x.parentThread?.title),String(row.depth),String(row.isContextOnly),
            String(row.isParent),string(row.inlineParent?.id),string(row.inlineParent?.title)].joined(separator:"|")
}
if CommandLine.arguments.count > 1 {
    for (count,shape,repeats) in [(1,0,4000),(3,0,850),(9,0,320),(40,2,120),(90,4,90),(230,0,35),(250,1,8),(360,3,5)] {
        let sessions=makeSessions(431,count,shape)
        let summary=ActivitySummary(sessions:sessions)!
        var check=0
        let start=DispatchTime.now().uptimeNanoseconds
        for _ in 0..<repeats {
            let rows=summary.displayRows
            for row in rows { check += row.depth + row.id.utf8.count + (row.isParent ? 1 : 0) }
        }
        print("\(count)-\(shape)",check,Double(DispatchTime.now().uptimeNanoseconds-start)/Double(repeats))
    }
} else {
    for i in 0..<924 {
        guard let summary=ActivitySummary(sessions:makeSessions(i,1+i%21,i%6)) else { fatalError("missing summary") }
        print("tree",i,summary.label,summary.displayRows.map(rowText).joined(separator:";"))
        let cap = [-1,0,1,2,4,10,Int.max][i%7]
        let visible=summary.presentation(cap:cap)
        print("cap",i,visible.hidden,visible.rows.map(rowText).joined(separator:";"))
        let groups=SessionPresentation(summary:summary,cap:cap,expanded:i%5==0)
        print("groups",i,groups.hidden,groups.showsDisclosure,groups.groups.map {
            rowText($0.parent)+"["+($0.children.map(rowText).joined(separator:";"))+"]"
        }.joined(separator:";"))
    }
}
