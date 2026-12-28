# Codex chat labels and deletion boundaries

The desktop statistics worker can call `codex_names_matching` without starting the live activity observer. Use the selected Codex root and platform, the usage store's current `cutoff_ms`, and the query's upper time bound. The first result maps opaque session keys to the title and project. The second contains keys matching a nonblank source ID or storage ID search. `codex_names` provides just the labels. Only join these results to recorded sessions. Skip lookup when the monitor is paused, disconnected or in privacy mode. Discard the result if the profile, privacy state or store epoch changed during the read.

For named-project drill-down, `codex_labels_matching` returns a third map of session key to opaque `index-` project key. Two projects can share both a display name and a generic working directory. Their separate catalogue IDs preserve distinct selection targets. Keep this map in memory and exclude project names from search when project display is off. Disabling analytics or sessions hides the chat list and invalidates its open actions.

The reader uses only display metadata from `state_5.sqlite` and, if present, `sqlite/codex-dev.db`. The title preference is a valid `name`, a local desktop label, a short `title`, then an agent nickname. A saved name in `projects` overrides the working directory's final component. Generated projectless workspaces retain an empty label. Generic names such as `.codex` can fall back to a display title. Raw directories and source IDs do not enter the statistics lookup result. Keep these labels in memory.

| Case | Chat index behavior |
| --- | --- |
| A local session has recorded tokens | Use the local count. Disregard the cumulative SQLite counter. |
| A local rollout exists before token collection | Permit live title, speed and effort hints. Suppress the index-only count. |
| There is no detailed session or discovered rollout | Show the index-only count if it is in `1..=1_000_000_000_000`. Exclude it from totals. |
| A scan fails | Suppress index-only counts until absence can be established. |
| History has been cleared | Require a valid creation time strictly after the cutoff. A later rename, archive or unarchive cannot restore the old label or lifetime count. |
| A creation or update timestamp is in the future | Omit the entry through the query's upper bound. |

Rollout discovery enumerates the selected profile's `sessions` and `archived_sessions` directories. A catalogued filename is matched against that inventory and standard rollout IDs. SQLite paths cannot direct file reads outside those roots. Search covers titles, project names, IDs and local dates across the entire eligible catalogue. The desktop applies its 50-row page after matching.

Run `cargo test --locked -p coderim-runtime --lib activity` from `rust/`. Tests create isolated SQLite stores and synthetic logs, including both platform identities, a clear/archive sequence, malformed optional cells and an oldest match in 20,001 chats.
