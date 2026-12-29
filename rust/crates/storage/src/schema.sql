-- Per-service database. No source bodies, file names or credentials belong here.
PRAGMA application_id = 1129467213;
PRAGMA user_version = 1;

CREATE TABLE metadata (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    provider TEXT NOT NULL CHECK(provider IN ('codex','claude')),
    epoch INTEGER NOT NULL DEFAULT 0 CHECK(epoch>=0),
    revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),
    replay_before INTEGER,
    cutoff_ms INTEGER
) STRICT;
CREATE TABLE events (
    id TEXT PRIMARY KEY NOT NULL,
    at INTEGER NOT NULL,
    session_id TEXT,
    parent_id TEXT,
    model TEXT,
    project_id TEXT,
    project_name TEXT,
    input INTEGER NOT NULL CHECK(input>=0),
    cached INTEGER NOT NULL CHECK(cached BETWEEN 0 AND input),
    written INTEGER CHECK(written BETWEEN 0 AND input-cached),
    output INTEGER NOT NULL CHECK(output>=0),
    high_context INTEGER CHECK(high_context IN (0,1)),
    position INTEGER NOT NULL CHECK(position>=0)
) STRICT;
CREATE INDEX events_at ON events(at);
CREATE INDEX events_session ON events(session_id,at);
CREATE TABLE images (
    id TEXT PRIMARY KEY NOT NULL, session_id TEXT, at INTEGER NOT NULL,
    count INTEGER NOT NULL CHECK(count>0)
) STRICT, WITHOUT ROWID;
CREATE INDEX images_timeline ON images(at);
CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    parent_id TEXT, started_ms INTEGER, project_id TEXT, project_name TEXT,
    legacy_image_count INTEGER NOT NULL DEFAULT 0 CHECK(legacy_image_count>=0)
) STRICT, WITHOUT ROWID;
CREATE TABLE evidence (
    source TEXT NOT NULL, position INTEGER NOT NULL, at INTEGER NOT NULL,
    reason TEXT NOT NULL, PRIMARY KEY(source, position, at)
) STRICT, WITHOUT ROWID;
CREATE INDEX evidence_time ON evidence(at);
CREATE TABLE checkpoints (
    source TEXT PRIMARY KEY NOT NULL,
    stamp TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    state TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation>=0)
) STRICT, WITHOUT ROWID;
CREATE TABLE excluded (id TEXT PRIMARY KEY NOT NULL) STRICT, WITHOUT ROWID;
-- Compatibility fields that can have no current, visible event.
CREATE TABLE legacy_counters (
    session_id TEXT PRIMARY KEY NOT NULL, state TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE legacy_sources (
    source TEXT PRIMARY KEY NOT NULL, observed_size INTEGER NOT NULL,
    modified_ns INTEGER NOT NULL, pending INTEGER NOT NULL, backfill INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE migrations (
    origin TEXT PRIMARY KEY NOT NULL, version INTEGER NOT NULL,
    fingerprint TEXT NOT NULL, applied_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
