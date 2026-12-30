# CodeRim Rust Preview

The macOS desktop, CLI and Claude bridge build from this Rust workspace. Apple-specific SDK adapters, the widget and iPhone UI still use Swift. The previous Swift desktop is archived at [v2.1.41](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41). See the [rewrite records](../Documentation/RustRewrite/README.md) and [acceptance checklist](../Documentation/RustRewrite/acceptance.md).

See the [user guide](../docs/rust-preview.md), [한국어 안내](../docs/ko/rust-preview.md), [macOS and iOS](apple/README.md), [Windows builds](platform/windows/packaging/README.md), [relay](apps/relay/README.md), [static website](apps/site/README.md), [sign-in setup](crates/runtime/SIGNIN.md), [candidate verification](compat/PACKAGES.md) and [automated checks](xtask/README.md). A preview is isolated from production data. It cannot substitute for an installed, signed release.

## CI

Pull requests and pushes to `main` run the [Apple and shared checks](../.github/workflows/ci.yml) and [Windows checks](../.github/workflows/windows.yml) for the affected platforms. Desktop changes exercise the native Rust tests, debug builds and CLI contracts. Phone changes compile and link the app, Live Activity and both XCTest bundles. A Swift-only phone edit does not start Windows or Mac desktop builds. A missing comparison base selects all fast checks.

Run both workflows on the release commit before distribution. A `v*` tag also runs the full suites. They include the optimized Mac app, AppKit interactions, widgets, update archive, iPhone device build, simulator unit and UI tests, Windows release candidates and native installer lifecycles. They do not publish a release. For the separate signed MSI handoff, see the [Windows instructions](platform/windows/packaging/README.md).

```sh
gh workflow run ci.yml --ref main
gh workflow run windows.yml --ref main
```

For a targeted Apple check, add `-f suite=macos` or `-f suite=iphone` to the first command. Both platforms run by default.

## Build and verify

Install rustup and the platform build tools. Run these commands from this directory. The toolchain and dependency versions are pinned. SQLite is built from the bundled library.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
cargo build --locked --release --workspace
python3 -B compat/desktop.py target/release
```

Run `python3 -B ../Scripts/verify_rust.py` from this directory for the full workspace, native flow, CLI, catalog and dependency checks. It uses the Cargo target directory reported by metadata. Run the platform checks described above separately.

On Windows use Python and the corresponding .exe files. The desktop needs macOS or Windows. On macOS the self-test uses a logged-in graphical session. The example below uses only the checked-in synthetic inputs and a new output directory.

```sh
export CODERIM_PREVIEW_DATA_DIR="$(mktemp -d)"
target/release/coderim-desktop --self-test
target/release/coderim-desktop --scan compat/baseline/macos/inputs --zone UTC --as-of 2026-01-15T12:00:00Z
target/release/coderim-preview tokens --provider codex --period today
target/release/coderim-preview usage --format json
target/release/coderim-preview doctor
```

The fixture has 1,200 Codex tokens today including 400 cached input tokens. A stale label is expected for historical data. A second scan of the same directory must report zero changed events. The fixture folder has no prior deletion state. Its raw Claude input includes an older response intentionally excluded by the v18 migration example.

## Test migration

Use a separate, empty preview directory for migration. Stop the preview writer first. Source databases are read using SQLite backup over a read-only connection. At activation, quit the original app. The final SQLite writer reservation requires write access and issues no data changes or commits. A pending writer, changed source, changed settings or missing lock access aborts activation. Both CodexMeter.sqlite and Claude.sqlite are supported on macOS, usage.sqlite on Windows. Never use the original data directory for the destination.

```sh
export CODERIM_PREVIEW_DATA_DIR="$(mktemp -d)"
python3 -B compat/baseline/macos/verify.py --output "$CODERIM_PREVIEW_DATA_DIR/legacy"
target/release/coderim-desktop --preview-migration "$CODERIM_PREVIEW_DATA_DIR/legacy"
```

Inspect the JSON totals, ambiguity counts and unsupported items. To activate this same source into the preview, run the following with the confirmation digest printed by the preview. A source change requires another preview. The scan and migration commands also accept `--profile windows` or `--profile macos` for compatibility tests.

```sh
target/release/coderim-desktop --migrate "$CODERIM_PREVIEW_DATA_DIR/legacy" --confirm "$DIGEST"
target/release/coderim-desktop --recover
target/release/coderim-desktop --rollback
```

When preferences exist, the snapshot after migration or a manual scan lists only the selected providers in the saved order. Unselected histories remain local. The explicit `--recover` command reports **all local histories**, regardless of the public selection, without replacing the snapshot. The scan and recovery commands use the saved start of week. Pass `--sunday` or `--monday` to override it for that invocation. Recovery can still read the histories if preferences are missing or damaged and defaults to Monday in that case.

Rollback deactivates an unchanged migration and retains its records in a separate recovery folder. If new records or deletions exist, rollback stops. Preserve the preview directory and use read-only recovery. The converter does not transfer logins or edit the original installation.

### Interrupted deletion

Before queuing a clear, the desktop records the selected service, store identifier, epoch and cutoff in the preview data folder. The CLI and Mac widgets can read only the published snapshot. If the snapshot cannot be updated, previous totals may still be visible and deletion remains pending. Check folder access and free space, then use **Retry interrupted deletion** in Diagnostics or reopen the preview. The app resumes before scanning. The read-only report is unavailable until the request is resolved.

If the preview data was moved or replaced, keep the complete folder with its original records and pending requests. Automatic cleanup stops when store identity, epoch or recovery contents no longer match. Keep these files together and avoid restoring a backup over an active database.

## Interrupted rollback

Quit the preview with **Quit CodeRim** in the menu or tray. Use the data directory and profile that were active when the operation was interrupted.

For the Mac application installed in Applications, use Terminal and adjust the app path if needed.

```sh
"/Applications/CodeRim Preview.app/Contents/MacOS/coderim-desktop" --recovery-copies
"/Applications/CodeRim Preview.app/Contents/MacOS/coderim-desktop" --recover
```

For the Windows ZIP, use PowerShell in the extracted folder. The GUI executable is named `CodeRim.exe`. Piping to `Out-Host` waits for the process and displays its output.

```powershell
.\CodeRim.exe --recovery-copies | Out-Host
.\CodeRim.exe --recover | Out-Host
```

For an unbundled Cargo build, the desktop is `target/release/coderim-desktop` or `target\release\coderim-desktop.exe`. Use the same flags.

Reopening the app or rerunning `--rollback` completes a pending move automatically if the recorded display settings are intact. Before moving a database, a malformed preference delta blocks the move and leaves the last published snapshot intact. After a move, `--recover` can inspect one pending copy when there is no active database. It verifies the recorded files and reads a temporary copy without changing the retained files. It cannot read completed or expired copies.

If the saved display delta is unreadable after a move, preserve the preview folder, review the entry with `pending: true`, and use its exact `id` in place of `$ID`. This explicit choice retains current display settings, disables all monitoring and clears the CLI snapshot. It never restores older usage over later records. It cannot proceed if the database was changed.

```sh
"/Applications/CodeRim Preview.app/Contents/MacOS/coderim-desktop" --finish-rollback --confirm "$ID"
```

```powershell
.\CodeRim.exe --finish-rollback --confirm "$ID" | Out-Host
```

Inactive copies are cleaned up after seven days on launch or during use. Changed files and user additions are preserved. An interrupted move stays pending until reconciliation. Diagnostics allows early removal of completed copies. Clearing local totals discards inactive copies before removing active history.
