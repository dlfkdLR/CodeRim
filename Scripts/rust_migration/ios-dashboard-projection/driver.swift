struct Fixture: Decodable {
    var devices: [MobileDevice]
    var providers: [MobileProviderOption]
    var state: MobileActivityState
}
struct Row {
    let online: Int
    let headline, subtitle: String
    let names: [String]
    let usage, tokens, quota: Bool
    // The order and original UTF-8 spelling are observable in the text and accessibility label.
    var encoded: [String:Any] {
        ["online":online, "headline":Array(headline.utf8), "subtitle":Array(subtitle.utf8),
         "names":names.map{ Array($0.utf8) }, "usage":usage, "tokens":tokens, "quota":quota]
    }
}

let f = try JSONDecoder().decode([Fixture].self, from: FileHandle.standardInput.readDataToEndOfFile())
let model = HostModel()
var output = [[String:Any]]()
if CommandLine.arguments.contains("--measure") {
    for item in f {
        var matrix = [[String:Any]]()
        for reads in [1, 3, 12] {
            let start = DispatchTime.now().uptimeNanoseconds
            var checksum = 0
            for _ in 0..<12000 {
                model.devices = item.devices; model.providers = item.providers; model.state = item.state
                for _ in 0..<reads {
                    let row = model.read()
                    checksum &+= row.headline.utf8.count + row.subtitle.utf8.count + row.online
                    for name in row.names { checksum &+= name.utf8.count }
                }
            }
            matrix.append(["readsPerSnapshot":reads,"nanosecondsPerSnapshot":Double(DispatchTime.now().uptimeNanoseconds-start)/12000,"checksum":checksum])
        }
        output.append(["devices":item.devices.count,"options":item.providers.count,"sessions":item.state.sessions.count,"timings":matrix])
    }
} else {
    for item in f {
        model.devices=item.devices; output.append(model.read().encoded)
        model.providers=item.providers; output.append(model.read().encoded)
        model.state=item.state; output.append(model.read().encoded);output.append(model.read().encoded)
    }
}
let data=try JSONSerialization.data(withJSONObject:output,options:[.sortedKeys])
FileHandle.standardOutput.write(data)
