# macOS status menu

The ordinary macOS app bundle builds the static accounting bridge and enables `CODERIM_RUST_ACCOUNTING`. Swift creates the AppKit `NSMenu` at status-item installation. The Rust menu module clears and rebuilds its seven native items when the delegate receives `menuNeedsUpdate` and sets the targets, selectors, keyboard equivalents, check mark and updater availability. State is read synchronously at the same points as in v2.1.41. The non-Rust Swift build retains its original controller implementation.

`StatusItemController` remains the main-actor owner of the `NSStatusItem`. It creates the menu and icon and manages installation. The status item retains the menu, whose delegate is the shared controller. The menu retains its items, and each item has the same weak target as the published application. Quit leaves the target empty so AppKit resolves `NSApplication.terminate(_:)` through the responder chain. Open Usage, Settings, notch toggling and update checks still dispatch to the existing Objective-C selectors. AppKit handles menu tracking, keyboard navigation, accessibility and appearance for both implementations.

The macOS static bridge uses the `objc2` bindings for the AppKit and Foundation SDK interfaces. The bindings provide the receiver type, method signatures and reference-count ownership rules. Calling raw Objective-C messaging functions directly would require maintaining those signatures and return conventions manually. A replacement renderer would also need its own keyboard navigation, accessibility representation and appearance handling. The Rust CLI and WidgetKit extension link their own crates. The dedicated Clang module imports AppKit only for the macOS status menu. The iPhone bridge continues to use the existing C-only interface.

Run the controller comparison on a Mac with the matching macOS bridge archive and an interactive login. Start with a fresh output directory. `--capture` measures each popup's own WindowServer surface. The probe has its own bundle identifier and action recipients. Its startup measurement includes creation of `NSApplication` and status item installation, and each timing sample executes 400 native delegate refreshes.

```sh
python3 Scripts/rust_migration/macos-status-menu/check.py \
  --arch arm64 --archive /path/to/libcoderim_accounting_bridge.a \
  --output /tmp/coderim-menu-comparison --capture --samples 13
```

Use `--arch x86_64` with the matching archive for the Intel binary. To drive the actual packaged applications, run `app_check.py` in the same directory with `--reference /path/to/published/CodeRim.app --candidate /path/to/built/CodeRim.app --output /tmp/coderim-app-menu.json`. The script runs the two signed copies in separate offline profiles, reads the accessibility attributes of their own status items, selects Settings and Token Usage, and terminates each temporary instance using its Quit item.

Use `--capture-dir /tmp/coderim-package-pixels` on the package check to save each application's own open menu. The retained 464 × 304 captures have identical decoded RGBA values. The initial comparison had eight outer-edge pixels differing by one color or alpha level. The same eight changes occurred within a single open menu in the published application. [Published application](verification/2026-11-30/macos-status-menu-published.png) · [Rust candidate](verification/2026-11-30/macos-status-menu-candidate.png)

Hardware and release-package observations, paired timings, dependency costs and verification bounds are recorded in [the native comparison](verification/2026-11-30/macos-status-menu.json). Its raw evidence hashes are relative to the local `macos-status-menu-evidence` collection.

The [menu ownership comparison](verification/2026-12-04/macos-status-menu-ownership.json) measured creation separately from refreshing the seven items. On Apple Silicon, constructing an empty menu in Swift took 983 ns of CPU versus 1,106 ns through the previous bridge. Rebuilding the items took 64.20 µs with Rust and 71.19 µs with the fully Swift control. The first creation and refresh had mixed results. The removed constructor had a single shipping caller. Both builds released all 128 temporary menus on each tested architecture. The native hosted comparison requests four interleaved samples per executable and retains the popup images, properties and action traces.

### First open on a fresh Apple Silicon desktop

When the ARM64 menu check fails on its first attempt, a separate Mac runs the release control. If the original job saved a complete signed probe set, both the control and a separate reverse-order replay use that same run’s artifact. A download or validation failure stops the affected check.

If the failed step returns no artifact ID, the control builds and signs one probe from the pinned v2.1.41 sources. It can compare two opens of that binary. Replay and cross-runner position comparisons remain unavailable. This can happen when the first popup is missing or the reference set could not be saved. The original failure stands. If there is an ID, a download or validation error never selects this build path.

The release control runs only the v2.1.41 probe. Two preliminary processes check the menu actions and report discrepancies. Two more processes each open the actual status button. The artifact retains the first and held frames alongside placement and accessibility observations. A missing popup or a difference between the two first frames fails the control. Keep all three results separate. A change in the release-only comparison can help explain an ordering effect but cannot clear a failed candidate comparison.

### Separate display and recording observations

On a migration push that changes the menu probes, two existing Apple Silicon workers collect additional evidence after their regular fixture checks. Both build the v2.1.41 probe and run its action checks twice. On the usage worker an unrecorded status button click opens and closes the real release menu. On the storage worker the recorder first captures only an opaque two-color panel in its own process. The panel and temporary recording are discarded after checking the owner and contents.

Each worker then opens the release menu in a new process and saves the first and held frames using the original recorder. The artifacts `macos-menu-order-usage` and `macos-menu-order-storage` contain those full PNGs, the comparison count, process identity, timing and placement. A failed path lookup is reported at the end of the ARM64 fixtures so it cannot suppress unrelated desktop or iPhone checks. Missing captures or inconsistent identities fail collection. The button positions are retained for inspection and may vary between observations. A pixel change is reported with its exact count. These measurements alone cannot establish parity or isolate an operating system component. Differences between the two hosts, including their earlier workloads, may affect the result.

The original release-first, candidate-first and release-only jobs use separate sessions. They still compare the untouched first captures, retain their own positions and fail on any changed pixel.
