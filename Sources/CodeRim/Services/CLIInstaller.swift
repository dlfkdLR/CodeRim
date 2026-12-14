import Darwin
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum CLIInstaller {
    static func install(appURL: URL = Bundle.main.bundleURL,
                        binDirectory: URL = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin")) throws -> URL {
        let manager = FileManager.default
        let app = appURL.standardizedFileURL.resolvingSymlinksInPath()
        let helper = app.appendingPathComponent("Contents/Helpers/CodeRimCLI")
        guard manager.isExecutableFile(atPath: helper.path) else { throw InstallError.missingHelper }
        let directory = binDirectory.standardizedFileURL.resolvingSymlinksInPath()
        #if CODERIM_RUST_ACCOUNTING
        if try rustLinks(app: app, helper: helper, directory: directory, install: true) != nil {
            return directory.appendingPathComponent("coderim")
        }
        #endif
        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        let destination = directory.appendingPathComponent("coderim")
        func isManaged(_ target: String) -> Bool {
            managedTargets(app: app, helper: helper).contains(target)
        }
        func installLink(at link: URL) throws {
            if let target = try? manager.destinationOfSymbolicLink(atPath: link.path) {
                guard isManaged(target) else { throw InstallError.destinationExists }
                if target == helper.path { return }
                let temporary = directory.appendingPathComponent(".coderim-cli-\(UUID().uuidString)")
                defer { try? manager.removeItem(at: temporary) }
                try manager.createSymbolicLink(at: temporary, withDestinationURL: helper)
                guard rename(temporary.path, link.path) == 0 else { throw POSIXError(.init(rawValue: errno) ?? .EIO) }
            } else {
                guard !manager.fileExists(atPath: link.path) else { throw InstallError.destinationExists }
                try manager.createSymbolicLink(at: link, withDestinationURL: helper)
            }
        }
        try installLink(at: destination)
        // Keep an existing app-managed legacy command working after the app moves.
        // A different tool named codexmeter is outside this installer's ownership.
        let legacy = directory.appendingPathComponent("codexmeter")
        if let target = try? manager.destinationOfSymbolicLink(atPath: legacy.path), isManaged(target) {
            try installLink(at: legacy)
        }
        return destination
    }

    /// App updates repair only existing links previously installed by this app.
    /// No CLI is installed for users who have never opted in.
    @discardableResult
    static func repairExistingInstallation(appURL: URL = Bundle.main.bundleURL,
        binDirectory: URL = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin")) throws -> Int {
        let directory = binDirectory.standardizedFileURL.resolvingSymlinksInPath()
        // A directory URL can go straight to the installer. Otherwise
        // confirm the directory is missing before skipping repair. A link
        // to an existing directory may have no trailing slash.
        if !directory.hasDirectoryPath, directory.isFileURL,
           access(directory.path, F_OK) != 0, errno == ENOENT {
            return 0
        }
        let manager = FileManager.default
        let app = appURL.standardizedFileURL.resolvingSymlinksInPath()
        let helper = app.appendingPathComponent("Contents/Helpers/CodeRimCLI")
        guard manager.isExecutableFile(atPath: helper.path) else { return 0 }
        #if CODERIM_RUST_ACCOUNTING
        if let count = try rustLinks(app: app, helper: helper, directory: directory, install: false) {
            return count
        }
        #endif
        let managed = managedTargets(app: app, helper: helper)
        var repaired = 0
        for name in ["coderim", "codexmeter"] {
            let link = directory.appendingPathComponent(name)
            guard let target = try? manager.destinationOfSymbolicLink(atPath: link.path),
                  target != helper.path, managed.contains(target) else { continue }
            let temporary = directory.appendingPathComponent(".coderim-cli-\(UUID().uuidString)")
            defer { try? manager.removeItem(at: temporary) }
            try manager.createSymbolicLink(at: temporary, withDestinationURL: helper)
            guard rename(temporary.path, link.path) == 0 else { throw POSIXError(.init(rawValue: errno) ?? .EIO) }
            repaired += 1
        }
        return repaired
    }

    #if CODERIM_RUST_ACCOUNTING
    private final class LinkOperations {
        let app: URL, helper: URL, directory: URL
        private lazy var managedTargets = CLIInstaller.managedTargets(app: app, helper: helper)
        var error: Error?

        init(app: URL, helper: URL, directory: URL) {
            self.app = app
            self.helper = helper
            self.directory = directory
        }

        func perform(_ operation: UInt32, name: UnsafePointer<CChar>) -> Int32 {
            let manager = FileManager.default
            do {
                if Int(operation) == CR_CLI_DIRECTORY {
                    try manager.createDirectory(at: directory, withIntermediateDirectories: true)
                    return 0
                }
                let link = directory.appendingPathComponent(String(cString: name))
                switch Int(operation) {
                case CR_CLI_NATIVE_TARGET:
                    guard let target = try? manager.destinationOfSymbolicLink(atPath: link.path) else {
                        return Int32(CR_CLI_NO_LINK)
                    }
                    if target == helper.path { return Int32(CR_CLI_CURRENT) }
                    return Int32(managedTargets.contains(target)
                        ? CR_CLI_MANAGED : CR_CLI_FOREIGN)
                case CR_CLI_EXISTS:
                    return manager.fileExists(atPath: link.path) ? 1 : 0
                case CR_CLI_CREATE:
                    try manager.createSymbolicLink(at: link, withDestinationURL: helper)
                    return 0
                default:
                    preconditionFailure("Unknown CLI link operation")
                }
            } catch {
                self.error = error
                return -1
            }
        }
    }

    private static func rustLinks(app: URL, helper: URL, directory: URL, install: Bool) throws -> Int? {
        // Foundation defines the behavior of non-file URLs and embedded NULs.
        guard app.isFileURL, directory.isFileURL else { return nil }
        let binPath = directory.path, helperPath = helper.path
        guard !binPath.utf8.contains(0), !helperPath.utf8.contains(0) else { return nil }
        let operations = LinkOperations(app: app, helper: helper, directory: directory)
        let result = withExtendedLifetime(operations) {
            binPath.withCString { bin in
                helperPath.withCString { target in
                    cr_install_cli_links(bin, target, install ? 1 : 0,
                        Unmanaged.passUnretained(operations).toOpaque()) { context, operation, name in
                        guard let context, let name else { return -1 }
                        return Unmanaged<LinkOperations>.fromOpaque(context).takeUnretainedValue().perform(operation, name: name)
                    }
                }
            }
        }
        if let error = operations.error { throw error }
        if result == -1 { throw InstallError.destinationExists }
        if result < 0 {
            let code = result <= -256 ? -result - 256 : EIO
            throw POSIXError(.init(rawValue: code) ?? .EIO)
        }
        return Int(result)
    }
    #endif

    private static func managedTargets(app: URL, helper: URL) -> Set<String> {
        [helper.path,
         app.appendingPathComponent("Contents/Helpers/CodexMeterCLI").path,
         app.deletingLastPathComponent().appendingPathComponent("CodexMeter.app/Contents/Helpers/CodexMeterCLI").path,
         app.deletingLastPathComponent().appendingPathComponent("CodexMeter.app/Contents/Helpers/CodeRimCLI").path]
    }

    enum InstallError: Error, LocalizedError {
        case missingHelper, destinationExists
        var errorDescription: String? {
            switch self {
            case .missingHelper: "The CLI helper is missing. Install the complete CodeRim app."
            case .destinationExists: "A different coderim command already exists. It has been left unchanged."
            }
        }
    }
}
