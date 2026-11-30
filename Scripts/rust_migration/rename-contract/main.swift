import Foundation

let bundle = Bundle.main
let folder = bundle.bundleURL.deletingLastPathComponent()
func record(_ name: String, _ data: [String: String]) throws {
    try JSONEncoder().encode(data).write(to: folder.appendingPathComponent(name), options: .atomic)
}
let opened = CommandLine.arguments.count == 1 || bundle.bundleURL.lastPathComponent == "CodeRim.app"
if opened {
    try record("opened", ["path": bundle.bundlePath, "id": bundle.bundleIdentifier ?? ""])
} else if CommandLine.arguments[1] == "normal" {
    MainActor.assumeIsolated { AppIdentityMigration.prepareForLaunch() }
    try record("returned", ["path": bundle.bundlePath])
} else {
    // Exercise the same helper around a controlled parent lifetime.
    let destination = folder.appendingPathComponent("CodeRim.app", isDirectory: true)
    let gate = Pipe()
    #if RENAME_TEST_CANDIDATE
    let child = AppIdentityMigration.relaunchHelper(for: bundle.bundleURL, destination: destination)
    #else
    let child = Process()
    child.executableURL = URL(fileURLWithPath: "/bin/sh")
    child.arguments = ["-c", AppIdentityMigration.relaunchScript, "coderim-rename",
                       String(ProcessInfo.processInfo.processIdentifier), destination.path, "/usr/bin/open"]
    #endif
    child.standardInput = gate
    child.standardOutput = FileHandle.nullDevice
    child.standardError = FileHandle.nullDevice
    try child.run()
    try AppIdentityMigration.moveWithoutReplacing(from: bundle.bundleURL, to: destination)
    let action = CommandLine.arguments[1]
    let message = ["delay": "relaunch\n", "deadline": "relaunch\n", "short": "rel", "wrong": "reject!!\n"][action] ?? ""
    try gate.fileHandleForWriting.write(contentsOf: Data(message.utf8))
    try gate.fileHandleForWriting.close()
    try record("helper", ["pid": String(child.processIdentifier), "name": child.executableURL!.lastPathComponent])
    if action == "delay" {
        let until = Date().addingTimeInterval(10)
        while !FileManager.default.fileExists(atPath: folder.appendingPathComponent("release").path) {
            if Date() >= until { exit(71) }
            Thread.sleep(forTimeInterval: 0.01)
        }
    } else if action == "deadline" {
        Thread.sleep(forTimeInterval: 58)
        let waitingBeforeDeadline = child.isRunning
        Thread.sleep(forTimeInterval: 4)
        try record("deadline", ["waitingAt58": String(waitingBeforeDeadline),
                                "status": child.isRunning ? "running" : String(child.terminationStatus)])
    } else {
        child.waitUntilExit()
        try record("cancelled", ["status": String(child.terminationStatus)])
    }
}
