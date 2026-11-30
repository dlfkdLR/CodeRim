import Darwin
import Foundation

struct Input: Decodable {
    let base: String
    let app: String
    let bin: String
    let mode: String
    let form: String
    let iterations: Int
}

func url(_ path: String, form: String, root: URL) -> URL {
    switch form {
    case "relative": return URL(fileURLWithPath: path, relativeTo: root)
    case "literal": return URL(string: path)!
    default: return URL(fileURLWithPath: path)
    }
}

func describe(_ error: NSError) -> [String: Any] {
    var fields: [String: Any] = [:]
    for (key, item) in error.userInfo {
        if let underlying = item as? NSError {
            fields[key] = describe(underlying)
        } else if let link = item as? URL {
            fields[key] = link.absoluteString
        } else {
            fields[key] = String(describing: item)
        }
    }
    return ["domain": error.domain, "code": error.code, "description": error.localizedDescription, "info": fields]
}

func run(_ input: Input) -> [String: Any] {
    let root = URL(fileURLWithPath: input.base, isDirectory: true)
    let app = url(input.app, form: input.form, root: root)
    let bin = url(input.bin, form: input.form, root: root)
    var output: [String: Any] = [:]
    var changed = 0
    let start = DispatchTime.now().uptimeNanoseconds
    for _ in 0..<input.iterations {
        do {
            if input.mode == "install" {
                let result = try CLIInstaller.install(appURL: app, binDirectory: bin)
                output = ["url": result.absoluteString, "path": result.path]
            } else {
                changed += try CLIInstaller.repairExistingInstallation(appURL: app, binDirectory: bin)
                output = ["repairs": changed]
            }
        } catch {
            output = ["error": describe(error as NSError)]
            break
        }
    }
    output["nanos"] = DispatchTime.now().uptimeNanoseconds - start
    return output
}

let encoder = JSONSerialization.WritingOptions.sortedKeys
while let raw = readLine() {
    let input = try JSONDecoder().decode(Input.self, from: Data(raw.utf8))
    let value = try JSONSerialization.data(withJSONObject: run(input), options: encoder)
    FileHandle.standardOutput.write(value)
    FileHandle.standardOutput.write(Data([10]))
}
