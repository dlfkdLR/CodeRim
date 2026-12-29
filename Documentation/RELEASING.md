# Building and releasing CodeRim

**English** · [한국어](RELEASING.ko.md)

## Rust preview for macOS

Run the checks in [Contributing](../CONTRIBUTING.md). The previous desktop and signing process are preserved at [v2.1.41](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Documentation/RELEASING.md). Windows and iPhone ship independently.

Set WORK to the fresh build directory printed by the first command. Only the final command uses the dedicated Keychain signing identity. See the [build guide](../rust/apple/README.md).

```sh
Scripts/build_release.sh --test-homebrew
python3 -B rust/apple/mac_appcast.py --check-only "$WORK"
Scripts/verify_license_notices.sh "$WORK/CodeRim Preview.app"
python3 -B rust/apple/mac_updates.py --test-installer
python3 -B rust/apple/mac_appcast.py "$WORK"
```

1. Update the Cargo version, lockfile, bilingual user guides and generated site. Choose a higher build number and tag the verified commit.
2. Upload the Universal ZIP, DMG, signed XML and their SHA-256 list to a GitHub prerelease draft. Verify the uploaded digests before publishing it with the latest flag disabled. Exclude local Casks and build directories.
3. Download the public files anonymously and verify signatures and digests. Update only preview/appcast.xml on the update-feed branch using the exact signed bytes. Preserve the existing appcast.xml and push a fast-forward commit.
4. Verify automatic download and installation on quit from a previous Rust build. Relaunch and compare the installed app to the public ZIP. Sparkle signing is independent of Developer ID and Apple notarization. This prerelease has neither Apple distribution credential.

## Windows releases

Windows MSI versions can advance independently of the macOS DMG. Update each platform's links from actual release assets; the overall GitHub latest-release endpoint is not a macOS-version oracle. Package/test x64 and ARM64 installers separately. MSI signatures/manifests use the pinned Ed25519 update trust; Authenticode publisher signing is a distinct condition. See [Windows packaging and recovery](WINDOWS.md#updates).

## Microsoft Store (free signing)

The Store package removes the "unknown publisher" warning and installs where Smart App Control blocks unsigned MSIs, without buying a certificate: Microsoft signs the package after certification.

1. Create a free individual developer account at [Partner Center](https://partner.microsoft.com/dashboard/registration) and finish identity verification.
2. **Apps and games → New product → MSIX or PWA app**, reserve the name **CodeRim**.
3. Open **Product management → Product identity** and copy *Package/Identity/Name*, *Package/Identity/Publisher* and *Package/Properties/PublisherDisplayName* into `Windows/Installer/Store/store-identity.json`.
4. After the Windows workflow passes, download the `CodeRim-Windows-Store` artifact and upload `CodeRim-Windows-<version>.msixbundle` to a new submission. CI installs a test-signed copy, checks aliases and attempts packaged UI activation on x64 and ARM64 before uninstalling. Runners whose license services cannot activate packages record that limitation; certification is a separate check.
5. In **Submission options → restricted capabilities**, explain: *runFullTrust* — a desktop WPF app; *unvirtualizedResources* — CodeRim reads and edits the configuration of the CLI tools it monitors (for example Claude Code's status line) and shares its data folder with its own CLI, as the MSI installation does.
6. Use `https://github.com/dlfkdLR/CodeRim/blob/main/docs/privacy.md` as the privacy policy URL. Category: Developer tools. Free.

The Store version never runs the in-app MSI updater; later versions are new submissions of the bundle.

## Rollback

Withdraw an affected release and restore the previous signed appcast as authorized, documenting database compatibility. Never rebuild an old published version or move its tag; issue a new patch. Release, push, merge, tap writes, installation, and deployment each require the user's authorized scope.
