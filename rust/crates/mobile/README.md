# CodeRim mobile v1

The Mac and Windows engines depend on `coderim-mobile = { workspace = true, features = ["http"] }`. The iOS bridge uses the default features and supplies its own ephemeral URLSession transport. A credential is a single origin-bound secret. Save only `Credential::to_storage()` in the OS vault and restore it with `Credential::from_storage` when the local paired flag is true. Never pass a real credential, bearer, QR payload, task title or relay body to logging, diagnostics or the fixture adapter.

## Desktop integration

Hold one `Desktop` per engine. Launch a job on a worker and feed its completion back on the engine thread. Call `next` once per second, after a completion and on user actions. Keep doing so while the panel is hidden and after disconnect until revocation finishes. Starting a connection is explicit. Use `Endpoint::parse` with the user's configured HTTPS origin. The default relay constant matches the production product and must stay unused by tests.

```rust,no_run
use coderim_contracts::{Profile, Snapshot};
use coderim_mobile::{Completion, Desktop, Endpoint, Error, Event, Relay, Result, Session, Transport};
use jiff::{Timestamp, tz::TimeZone};
use std::sync::mpsc::Sender;

fn begin(name: &str, relay: &str) -> Result<Desktop> {
    let mut client = Desktop::new(Profile::native(), name);
    client.start(Endpoint::parse(relay)?)?;
    Ok(client)
}

fn tick<T: Transport + Send + 'static>(
    client: &mut Desktop, transport: T, tx: Sender<Completion>,
    current: Option<&Snapshot>, sessions: &[Session], share_titles: bool, zone: &TimeZone,
) {
    if let Some(job) = client.next(Timestamp::now(), current, sessions, share_titles, zone) {
        std::thread::spawn(move || {
            let _ = tx.send(job.run(&Relay::new(transport)));
        });
    }
}

fn settle(
    client: &mut Desktop, done: Completion,
    display_qr: impl FnOnce(String, f64), save_to_vault: impl FnOnce(String) -> Result<()>,
) -> Result<Event> {
    let event = client.complete(done, Timestamp::now());
    match event {
        Event::OfferReady => {
            let offer = client.offer().ok_or(Error::Pairing)?;
            display_qr(offer.link.payload(), offer.expires_at);
        }
        Event::Connected => {
            let saved = client.credential().ok_or(Error::Storage)?
                .to_storage().and_then(save_to_vault);
            if let Err(error) = saved {
                client.disconnect();
                return Err(error);
            }
        }
        _ => {}
    }
    Ok(event)
}
```

Use one cloneable `Https::new()?` in the desktop engine. A completed job must be delivered even after cancellation so a late grant can be revoked. Cancel the sheet with `client.cancel()` and clear any cached presentation payload. A copy or Done action leaves polling active. The offer expires within five minutes. A successful save enables the paired flag. Set the flag to false and clear the vault on `Event::Expired` or explicit `client.disconnect()`. The latter cancels publication immediately and queues DELETE /v1/session. `Event::Unconfirmed` means remote cleanup could not be verified. A transient `Event::Failed` may leave pairing or sharing active. Recheck `is_pairing` and `is_connected` for the current state.

Pass the current enabled provider snapshot and task sessions only while sharing is allowed. `share_titles` defaults to false. Feed `Session` with a provider ID, phase, opt-in display title and optional Unix seconds. Projection caps provider, window and task counts, drops disabled services, excludes messages and history, and sorts waiting tasks before working ones. The engine samples every 15 seconds and sends changes or a relay-paced heartbeat between one minute and one hour. Disabling titles schedules an immediate redaction. `set_name` schedules a separate rename. Read `last_sent_at()` and `notice()` for the settings panel.

## iPhone integration

`Command::prepare` produces only approved method, route, bearer and JSON combinations. `Command::receive` bounds and validates the reply. Native code uses `Selection` to construct revision-checked choices and `Navigation::matches` to reject stale taps. `ActivityPolicy` prevents a foreground fallback from duplicating push starts and preserves Stop until the current work finishes. Only an explicit Show now sends Resume. The desktop and iPhone DTOs use Unix seconds and their v1 ID key spellings.

## Synthetic verification

Run from `rust`.

```sh
cargo test -p coderim-mobile --features http
cargo check -p coderim-mobile --target aarch64-apple-ios
cargo check -p coderim-mobile --features http --target x86_64-pc-windows-msvc
cargo run -q -p coderim-mobile --example contract
```

The JSONL fixture adapter accepts `op=snapshot` with a v1 companion object in `source`, `profile=mac|windows`, `zone`, `now` in seconds and optional `sessions` and `shareTitles`. It also accepts `op=response` with a v1 phone response in `source`, or `op=qr` with a synthetic `relay`, `id` and `secret`. Each output line contains one JSON result or a redacted error. No network or secret-store access occurs.
