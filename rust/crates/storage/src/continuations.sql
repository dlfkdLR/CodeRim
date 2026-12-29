-- Optional v1 accounting projection. No changes to the stable event,
-- checkpoint or migration layouts. Clearing evidence also erases candidates.
CREATE TABLE IF NOT EXISTS codex_continuations (
    source TEXT NOT NULL,
    position INTEGER NOT NULL,
    at INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    projection TEXT NOT NULL,
    UNIQUE(source, position, at),
    FOREIGN KEY(source, position, at)
        REFERENCES evidence(source, position, at) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS codex_continuations_session ON codex_continuations(session_id);
CREATE INDEX IF NOT EXISTS codex_checkpoint_session ON checkpoints(json_extract(state, '$.session_id'));
CREATE INDEX IF NOT EXISTS codex_images_session ON images(session_id,at);

-- A normal last usage matches the full delta and needs no extra storage.
-- Only native, possibly combined deltas can be repartitioned later.
CREATE TABLE IF NOT EXISTS codex_gaps (
    event_id TEXT PRIMARY KEY NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    -- An unfinished source does not establish a separate source's baseline.
    -- Forget its identity on completion or replacement, even for a new
    -- generation at the same path.
    pending_source TEXT,
    confirmed INTEGER NOT NULL DEFAULT 0 CHECK(confirmed IN (0,1)),
    session_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    projection TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS codex_gap_session ON codex_gaps(session_id,at);
CREATE INDEX IF NOT EXISTS codex_gap_pending ON codex_gaps(pending_source)
    WHERE pending_source IS NOT NULL;

-- Once a path is replaced the new cursor cannot prove the old generation's
-- terminal counter. Keep just that point, tied to an actual retained reading.
CREATE TABLE IF NOT EXISTS codex_anchors (
    event_id TEXT NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    state TEXT NOT NULL,
    -- A temporary point for a pending rotated head is private to a single
    -- scan until that source reaches EOF. A retired source uses ''.
    pending_source TEXT NOT NULL DEFAULT '',
    -- At most one preceding event per pending head, or the retained
    -- event itself for an old generation.
    target TEXT NOT NULL,
    PRIMARY KEY(pending_source,target)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS codex_anchor_session ON codex_anchors(session_id);
CREATE INDEX IF NOT EXISTS codex_anchor_event ON codex_anchors(event_id);

-- Only the occasional missing-last rows need an index. Rich observations
-- already have an event-v2 identity including their last turn. Redirect
-- subsequent enrichments from an older checkpoint to the surviving key.
CREATE TABLE IF NOT EXISTS codex_missing_last (
    event_id TEXT PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS codex_aliases (
    missing_id TEXT PRIMARY KEY,
    event_id TEXT NOT NULL REFERENCES events(id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS codex_alias_target ON codex_aliases(event_id);

-- A deletion may leave only opaque tombstones. No former timestamps,
-- session names, token counts or projects are stored in this set.
CREATE TABLE IF NOT EXISTS codex_cutoff_proofs (
    proof TEXT PRIMARY KEY
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS codex_after_clear (
    source TEXT NOT NULL, position INTEGER NOT NULL, at INTEGER NOT NULL,
    session_id TEXT NOT NULL, projection TEXT NOT NULL,
    UNIQUE(source,position,at),
    FOREIGN KEY(source,position,at) REFERENCES evidence(source,position,at) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS codex_after_clear_session ON codex_after_clear(session_id);
