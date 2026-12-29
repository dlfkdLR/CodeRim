# macOS 2.1.41 compatibility baseline

The original Swift collector, migrations and aggregation run against the synthetic logs in [inputs](inputs/). [Reference.swift](Reference.swift) is a test harness. Its limit windows are synthetic. Token counts, session metadata, exclusions and checkpoints come from the production collector. The harness never opens an installed CodeRim DB or discovers an account.

- Source revision `6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`. Fixed 2026-01-15 12:00 UTC, Monday week start. Price catalogue version 2026-09-14. No cost is inferred in this snapshot.
- CodexMeter.sqlite and Claude.sqlite both have user version 18. Load `schema.sql` and then the relevant `codex.sql` or `claude.sql` in an empty DB. The Claude-only exclusions table is in `claude.sql`. Commit times, source hashes, evidence source IDs, inode and mtime are normalized. Event IDs, project IDs, relationships and counts are original Swift outputs.
- The cutoff is 2025-12-20 00:00 UTC. A Claude message reappears after cutoff and still contributes zero. Repeated child rows contribute a single response using component maxima. The Codex archive contains a malformed December row, so history is incomplete while current periods are ready. The current session owns one image.
- [snapshot.json](snapshot.json) is the v1 export. [cli.json](cli.json) is the actual JSON output after it ages. The Codex limit and both token summaries become stale while the Claude limit stays `needsAuth`.

| Provider | Today | Week | Month | All time | Sessions | Events |
|---|---:|---:|---:|---:|---:|---:|
| Codex | 1,200 | 1,255 | 1,365 | 1,577 | 2 | 4 |
| Claude | 189 | 324 | 324 | 324 | 2 | 2 |

### Reproduce from the repository root

```sh
base=rust/compat/baseline/macos
# Works without Swift. Add --output <new-directory> to retain the DBs.
python3 -B "$base/verify.py"
# The reference script reads only the pinned collector from Git history.
# In shallow clones fetch the missing tag first with git fetch origin tag v2.1.41.
(cd rust && cargo build --locked -p coderim-cli)
"$base/build-reference.sh"
old=.build/rust-rewrite/mac-baseline/mac-baseline
python3 -B "$base/verify.py" --reference "$old" --cli rust/target/debug/coderim-preview
python3 -B "$base/benchmark.py" "$old"
```

Use `--capture` with the original Swift binary and CLI only to update the goldens intentionally.

### Legacy evidence, 2026-12-28

The baseline was regenerated and checked against the original macOS arm64 CLI in the Universal 2.1.41 build. The existing run in `.build/mac-check-1798421642910/` passed 116 CLI cases. Local code signing and Universal slices were checked for the app, CLI, Claude bridge, widget and Sparkle. Public notarization is separate.

The original Swift test log contains 1,388 tests including 19 skipped and 1 failed, plus 478 provider add-flow and 1,357 provider fetch cases passed separately. Four skipped tests passed on rerun (two layout captures, settled-file cache benchmark and the 10k/100k stress suite). Total **3,207 passed, 1 failed, 15 skipped**.

| Remaining class | Count | Evidence or required environment |
|---|---:|---|
| Vision recognition | 1 failed | [AnalyticsMetricLayoutTests](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/AnalyticsMetricLayoutTests.swift) line 37. Vision returned `11000ą`. The 372 pt image shows 110,000 without clipping. Fixture values are 100,000 input plus 10,000 output. Assert numbers and accessible labels directly and check clipping separately. |
| Live provider, device, profile or mode inventory | 7 skipped | Opt-in Live suites. No external probes were made. |
| Keychain | 3 skipped | One Codex and two Ollama checks require explicit test configuration. |
| Installed runtime or signed executable | 3 skipped | App-server, account runtime and executable benchmark. |
| Claude projection | 1 skipped | Needs a validation directory. |
| Live Reduce Motion | 1 skipped | Requires the actual accessibility setting. The harness does not change it. |

[Raw measurements](release-samples.json) cover five independent optimized Swift runs per size on Apple M5, macOS 27.3.1, Swift 6.4.4, Xcode 27.3. The benchmark checks totals at each step. Timing starts after setup and DB creation and covers collection and SQLite. Peak RSS is for the test process. Replaying unchanged files parses and fingerprints zero bytes. The original collector verifies the previous prefix on append.

| Events | Initial median | Replay median | One-line append median | Parsed / fingerprint bytes on append | Median peak RSS |
|---:|---:|---:|---:|---:|---:|
| 10,000 | 632.607 ms | 0.358 ms | 5.124 ms | 285 / 2,821,548 | 31,965,184 B |
| 100,000 | 8,243.048 ms | 0.448 ms | 71.603 ms | 289 / 28,611,556 | 145,637,376 B |

### First panel and ten-minute idle comparison

This experiment uses two optimized native harnesses on the same Apple M5 running macOS 27.3.1. Each renders one collapsed right-edge Codex ring at 60% usage, waits for layout and a synchronous display, then sets alpha to zero and ignores clicks. The AppKit run loop stays live. Both entry points run with isolated home, preferences and temporary directories. They omit the engine, network, credentials, menu, updater and installed application. First-frame latency here covers process creation through display submission. It excludes monitor scan-out, account loading and record collection.

The Swift entry point uses the unchanged 2.1.41 panel controller with an out-of-bounds pointer location. To avoid starting the original app and its automatic setup, [build-panel.py](build-panel.py) replaces only the launch entry point before whole-module optimization. The Rust entry point uses the real [AppKit panel](../../../platform/macos/src/native/notch.rs) through a benchmark-only Cargo feature. Neither benchmark process is distributed.

```sh
# Repository root on Apple Silicon. Reuse the original optimized objects if available.
base=rust/compat/baseline/macos
legacy="$PWD/.build/rust-rewrite/swift-reference"
git worktree add --detach "$legacy" v2.1.41
(cd "$legacy" && python3 Scripts/prepare_swift_dependencies.py --scratch-path "$legacy/.build/coderim-build" \
  --run-swift build -c release --arch arm64 --arch x86_64 --product CodeRim)
python3 -B "$base/build-panel.py" --legacy-root "$legacy"
(cd rust && CARGO_BUILD_JOBS=2 MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --locked \
  --target aarch64-apple-darwin -p coderim-macos --features panel-bench --example idle)
output=$(mktemp -d "$PWD/.build/rust-rewrite/panels.XXXXXXXX")
python3 -B "$base/panel.py" --output "$output/idle.json"
python3 -B "$base/panel.py" --seconds 0 --pairs 10 --output "$output/launch.json"
```

For each idle run [panel.py](panel.py) alternates launch order between five pairs. The ten separate processes start one at a time. After two seconds to settle, all idle windows overlap for 600 seconds. The raw records include host CPU load, memory and swap each minute. CPU is user plus system time from Darwin `proc_pid_rusage`, converted using the machine's Mach timebase and normalized to one core. Interrupt wakeups and package idle wakeups are different counters. Peak resident bytes are from `wait4` over the process lifetime. They are distinct from the physical footprint reported separately.

The [pilot run](panel-pilot.json) preceded the addition of packaged provider logos. The host was busy at launch (1.77% idle CPU, 286 MB unused memory). Swift and Rust medians were 354.137 and 143.360 ms for first display, 0.464411% and 0.005244% of a core while idle, 3,742 and 16 interrupt wakeups, and 49,266,688 and 41,533,440 peak resident bytes.

The [repeat](panel-idle.json) uses five paired, ten-minute samples. The [launch-only run](panel-launch.json) uses ten pairs and exits each process before starting another. Cells show medians followed by observed ranges.

| Measurement | Swift 2.1.41 | Rust preview |
|---|---:|---:|
| First display, repeat (ms) | 176.001 (159.426–621.756) | 191.530 (138.086–412.211) |
| First display, launch-only (ms) | 144.999 (132.800–385.627) | 111.356 (91.630–430.614) |
| Idle CPU, % of one core | 0.589166 (0.571168–0.593153) | 0.006855 (0.006618–0.006994) |
| Interrupt wakeups | 4,853 (4,724–4,894) | 15 (14–15) |
| Package idle wakeups | 20 (13–33) | 0 (0–0) |
| Peak RSS, bytes | 52,871,168 (52,035,584–52,936,704) | 42,041,344 (41,566,208–42,369,024) |

Launch timing changed direction between runs. At the start of the repeat the host reported 0.46% idle CPU and 429 MB unused memory. Rust's median was 15.529 ms slower. With 44.5% idle CPU and 188 MB unused memory at the start of the sequential test, Rust's median was 33.6435 ms faster, with a higher worst case. These runs include unrelated machine load and uncontrolled caches. They leave launch parity unresolved. A quiet machine and fully isolated application startup are needed before making a release claim.

The lower idle CPU and wakeup counts repeated. The [Swift controller](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift) polls every 300 ms, observes mouse events, and starts a 30-second clock. The Rust panel receives AppKit tracking events and only requests animation frames for a visible animated gradient. The counters include framework activity and scheduler effects. They cannot attribute every wakeup to a timer or establish whole-app energy use.
