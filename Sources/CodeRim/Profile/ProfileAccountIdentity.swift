import Foundation

/// The subject distinguishes users sharing a workspace. Only its digest is used
/// for response ownership; credentials are never persisted in usage snapshots.
extension ProfileCredential {
    static func currentAccountKey(in defaults: UserDefaults = .standard) throws -> String? {
        #if CODERIM_RUST_ACCOUNTING
        defaults.string(forKey: CodeRimAccountSelection.key)
        #else
        try CodexAuthCredentialLoader().load().accountKey
        #endif
    }

    var accountKey: String? {
        let parts = accessToken.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3 else { return nil }
        var payload = String(parts[1]).replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        payload += String(repeating: "=", count: (4 - payload.count % 4) % 4)
        guard let data = Data(base64Encoded: payload),
              let claims = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let subject = claims["sub"] as? String, !subject.isEmpty else { return nil }
        return UsageStorageIdentity.digest("\(accountID.utf8.count):\(accountID)\(subject)")
    }
}
