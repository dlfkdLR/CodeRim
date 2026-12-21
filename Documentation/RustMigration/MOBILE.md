# Mobile provider selection and Live Activity ordering

Swift owns the ordered provider IDs displayed and edited on the iPhone provider preferences screen. It keeps connected options in relay order and appends the first saved spelling of each disconnected ID. An empty preference means all connected providers. Enabling a provider appends its ID if absent. Disabling one removes every equal ID. The resulting explicit list must contain 1 through 100 entries. Native string equality preserves canonically equivalent IDs and their existing UTF-8 spelling without building a second array for Rust. The full Cargo archive retains the earlier C function for clients built against its provider-index API.

The app and Live Activity extension also share the state replacement policy. The first difference in view revision, data version, or evaluation time wins. The evaluation comparison applies when both states include that field. Otherwise the stale deadline decides, accepting ties. Rust receives the four version fields and a presence flag. Swift owns rendering, network requests and ActivityKit updates. Source builds use the Rust encoder for eligible provider-preference request bodies. Swift encodes the remaining settings requests.

## Build the iPhone app and Live Activity

Install the three Rust targets listed in [the iPhone build instructions](../../iOS/README.md). An ordinary Xcode build compiles the mobile policy archive for the selected SDK and architectures and links it into the app and embedded extension. For example, build the unsigned device binary with:

```sh
xcodebuild -project iOS/CodeRimMobile.xcodeproj -scheme CodeRimMobile \
  -configuration Release -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

The app uses Rust to reconcile incoming snapshots with displayed Live Activities, decide when to follow tasks, and encode the ActivityKit token. The app retries ActivityKit registrations in Swift alongside its HTTP requests and Task cancellation. Swift keeps the native UI, ActivityKit calls, Keychain access and HTTP requests. Signing the app for a physical iPhone requires the existing provisioning setup.

To supply a prebuilt archive, build the shared Rust bridge from the repository root for iOS 17.2. The two simulator archives below cover Apple Silicon and Intel simulator builds.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
export IPHONEOS_DEPLOYMENT_TARGET=17.2
export CARGO_TARGET_DIR="$PWD/Rust/target"
for target in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
  cargo build --manifest-path Rust/Cargo.toml --locked --release \
    --package coderim-accounting-bridge --target "$target"
done
lipo -create \
  "$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release/libcoderim_accounting_bridge.a" \
  "$CARGO_TARGET_DIR/x86_64-apple-ios/release/libcoderim_accounting_bridge.a" \
  -output "$CARGO_TARGET_DIR/libcoderim_mobile_simulator.a"
```

Pass the SDK-specific archive to the same scheme for the app and its embedded extension. For a device build:

```sh
xcodebuild -project iOS/CodeRimMobile.xcodeproj -scheme CodeRimMobile \
  -destination 'generic/platform=iOS' -xcconfig iOS/Config/RustMobile.xcconfig \
  CODERIM_MOBILE_RUST_ARCHIVE="$CARGO_TARGET_DIR/aarch64-apple-ios/release/libcoderim_accounting_bridge.a" \
  CODE_SIGNING_ALLOWED=NO build
```

For the simulator XCTest suite, set `SIMULATOR_ID` to an installed iPhone simulator:

```sh
xcodebuild -project iOS/CodeRimMobile.xcodeproj -scheme CodeRimMobileUnitTests \
  -destination "platform=iOS Simulator,id=$SIMULATOR_ID" \
  -xcconfig iOS/Config/RustMobile.xcconfig \
  CODERIM_MOBILE_RUST_ARCHIVE="$CARGO_TARGET_DIR/libcoderim_mobile_simulator.a" \
  -parallel-testing-enabled NO test
```

The project already sets the mobile xcconfig on the app and extension. Omitting the archive override selects the source-built Rust library. Use the preserved v2.1.41 checkout for the original Swift app. The XCTest suite covers provider order, duplicate and canonically equivalent identifiers, the explicit selection limit, retained relay wire data, and stale or overlapping activity updates.

## Snapshot provider catalogs

The iPhone dashboard reads `/v1/snapshot`. The app and the Live Activity navigation intent also receive a snapshot from `/v1/view`. In source builds, Rust locates the UTF-8 ID and name of each provider in the two compact arrays emitted by the relay. Swift constructs the options in their original order and decodes the remaining envelope with Foundation. Duplicate IDs and the original spelling of each name are preserved.

The specialization requires at least 2 KiB of response data and 24–1,700 combined options. Small replies, escaped strings in either catalog, optional pin or phase fields, and external archive builds use the original decoder. The app retains the usual 512 KiB response limit. Each Rust allocation lives through one decode. [Snapshot catalog compatibility and costs](verification/2026-11-30/ios-snapshot-catalog-decode.json)

## Disconnecting a chosen computer

The phone negotiates device selection versions on snapshots and sends its confirmed ID and pairing version to `POST /v1/device-removals`. A stale pairing or a rollback to v2.1.41 refreshes the list and asks the owner to choose again. When connected to an older relay, the new phone sends a legacy command only after matching its selection to one unchanged list entry and one literal path segment. Phones running v2.1.41 retain their original behavior. [Mixed-release scenarios and limitations](verification/2026-12-01/relay-removal-rollback.json)

The 404 from v2.1.41 protects that pending request only. Even two identical lists cannot reveal a restored JSON session pointing at a different computer. A subsequent legacy disconnect can remove that other computer before cleanup. The next full cleanup can also delete a restored computer after an unrelated login expires. Keep the retention patch on both Worker entry points during [Relay recovery](../../MobileRelay/migration/README.md#relay-recovery).

## Initial optional-build comparison

Using the original v2.1.41 app model and shared state, the default Swift candidate, and the opt-in Rust candidate, the host differential compared 920 selection operations and 5,000 Live Activity update pairs. The option IDs, names, requested updates or rejections, and state ordering decisions were byte-identical. The combined result SHA-256 was `1a76014821ddd4b3d5ccdfafe7f9087fe72814238efd1da5b4aa547ce4a9c58c`. Inputs included duplicate and canonically equivalent identifiers, empty and oversized selections, absent timestamps, tied revisions, and nonfinite directly constructed timestamps.

On an iPhone 17 Pro simulator running iOS 26.5, the released source passed its 40 XCTest cases and the Rust candidate passed all 43 current cases. The combined arm64/x86_64 app and extension simulator binaries built with an iOS 17.2 minimum. Both tests ran on arm64. An unsigned arm64 iPhone Release build also succeeded. Its app contained both Rust operations and its embedded Live Activity extension contained the Rust state ordering operation. Physical installation and APNs delivery were outside this comparison.

The local development harness rejected the candidate because the new optional xcconfig is categorized as a changed verification input, and its registered test mapping was unavailable. The XCTest, Rust and source differential results above were obtained directly; the formal gate remains unapproved.

## Live Activity connection identity during refresh

The Swift model defers computing an activity connection ID until it needs to compare an activity. It reuses the saved credential’s cached digest when the request has the same UTF-8 bytes. On arm64 and on x86_64 under Rosetta, all 1,344 independent input and effect traces matched the preceding migration model. Digest calls fell from 336 to 168 per architecture. In the Apple Silicon host fixture, repeated refreshes with zero, one and seven activities were faster in all four independent timing pairs. First use with seven activities had mixed results. [Measurements, alternatives and scope](verification/2026-12-05/iphone-refresh-digest.json)
