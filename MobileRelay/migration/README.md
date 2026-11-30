# Rust policies in the iPhone relay

The configured Worker entry point `migration/worker.mjs` enables the Rust quick-provider policy for the version 2 picker. It honors pinned, recent and current providers followed by waiting, working and inactive providers in catalogue order. Swift and the relay continue to exchange the same JSON. The Durable Object keeps the existing `RelayObject` name and SQLite storage. The Wasm instance is created on the first eligible request. Each synchronous call receives only provider indices and activity ranks.

Wrangler imports the checked-in module so packaged bytes also work from a clean checkout without a host Rust installation. After editing the Rust sources, regenerate it with `npm --prefix MobileRelay run build`. The following checks compile with the pinned toolchain and reject any byte difference.

```sh
bash Scripts/rust_migration/relay-picker/build.sh
node Scripts/rust_migration/relay-picker/check.mjs
```

The Node 24 replay compares complete desktop states, exercises the SQLite relay over its Fetch interface, and measures prepared desktop states against the shipping and linear JavaScript implementations. The migration workflow additionally runs both Worker entry points and the SQLite Durable Object locally. Its pinned Miniflare test dependency installs into a temporary directory independently of the deployable relay.

The default binding `CODERIM_RUST_SNAPSHOT_READ=1` computes the snapshot response from the account and device rows that the request already loaded. Rust receives only the retained generation floor, clock, device ordinals, sequence numbers and heartbeat windows. It returns the content generation, focused device ordinal and online-device bit mask. The removed-device generation floor, device order and expiry comparisons match the native response. For inventories above 32 rows or stored numeric fields of unsupported types, the original calculation reads the database as before.

Build the module as above and run `node Scripts/rust_migration/relay-read/check.mjs --benchmark` from a checkout with tag `v2.1.41`. The test compares complete Fetch responses after device removal, heartbeat expiry, an older stored record and SQLite reopen. It also measures a native JavaScript projection using the same set of database rows. Query counts and complete response checksums accompany the timings. The Worker fixture exercises the migration binding both on and off.

The default binding `CODERIM_RUST_PUSH_STARTER=1` enables the push-to-start scheduler. The relay checks each phone's current session before deciding whether to read a desktop state. A phone whose Activity is already live skips that read unless a previous Stop still needs a connected, idle snapshot to clear it. The scheduler reuses the activity list captured synchronously at the beginning of the pass. Rust receives registration and activity flags, public work state, and numeric times. The relay handles authorization, durable changes, alerts, APNs replies and token rotation.

After building the module, `node Scripts/rust_migration/relay-starter/check.mjs --benchmark` compares released, default, optimized JavaScript and Rust alarm passes with local SQLite. `node Scripts/rust_migration/relay-starter/check-worker.mjs <miniflare-install-dir>` compares the published and migration entry points on workerd using a synthetic clock and APNs handler.


The default Worker's daily quota engine counts requests, SQLite reads and writes, and alarm writes. Rust calculates the UTC rollover, usage level, and durable reservation required for the next block of requests and rows. SQLite remains responsible for the durable claim. A failed write leaves the previous reservation available for retry. Numeric budget rows from older installations are accepted, including rows created before the reads counter existed. Malformed historical fields retain their JavaScript coercion during recovery. The Wasm buffer contains six numbers and is shared by synchronous calls. The bridge consumes all output before any storage operation or externally supplied clock can reenter the relay.

Run `node Scripts/rust_migration/relay-budget/check.mjs` for the published SQLite reference and `node Scripts/rust_migration/relay-budget/check-worker.mjs <miniflare-install-dir>` for the packaged Worker. The optional third argument accepts the macOS child-process counter built from `Scripts/rust_migration/mac_process_usage.c` and records native workerd CPU, elapsed time and billed rows at all three budget levels. The local measurement in `Documentation/RustMigration/verification/2026-11-27/relay-budget.json` includes the remaining accounting-loop overhead.

For a Live Activity that already has an update token, the default Worker uses Rust to decide when to send, retry or end it. The host reloads the activity after APNs returns so a delayed response observes token rotation and concurrent stop requests. Daily notices, priority, activity expiry and the next alarm deadline are compared against the v2.1.41 Worker in local workerd with SQLite.

Run `node Scripts/rust_migration/relay-activity-delivery/check-policy.mjs` to exercise numeric and restored rows. Run `node Scripts/rust_migration/relay-activity-delivery/check-worker.mjs <miniflare-install-dir> <output.json>` to compare APNs payloads, HTTP results, stored rows and cold restarts. An optional final path to the macOS process counter enables the CPU, elapsed time and idle measurements recorded in `Documentation/RustMigration/verification/2026-11-30/relay-activity-delivery.json`.

The default Worker computes the selected desktop’s connection deadline and the selected provider’s reading state in Rust. Foreground snapshot responses and activity alarms use the same calculation. Its next reading deadline accounts for both quota windows and the first whole second after a reading ages out. A restored record with unexpected field types or extra windows uses the existing JavaScript rules. The calculation has no persistent state.

The desktop expiry and quota-window boundary checks run with `node Scripts/rust_migration/relay-reading-freshness/check-policy.mjs`. The `check-worker.mjs` and `check-reopen.mjs` scripts in the same directory take a local Miniflare installation directory and an output JSON path. They exercise actual Fetch requests, alarms, mock APNs, and SQLite restore across versions. The paired workload timings and independent comparisons are recorded in `Documentation/RustMigration/verification/2026-11-30/relay-reading-freshness.json`.
