CREATE TABLE analytics_backfill_sources (
    source_path TEXT PRIMARY KEY NOT NULL
);
CREATE TABLE app_metadata (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
CREATE TABLE parsing_state (
    source_path TEXT PRIMARY KEY NOT NULL,
    file_identity TEXT NOT NULL,
    generation INTEGER NOT NULL,
    committed_offset INTEGER NOT NULL CHECK(committed_offset >= 0),
    session_id TEXT,
    inherits_history INTEGER NOT NULL DEFAULT 0,
    model TEXT,
    project_path TEXT,
    updated_at REAL NOT NULL
, skipping_oversized_line INTEGER NOT NULL DEFAULT 0, observed_size INTEGER NOT NULL DEFAULT 0, modification_time_ns INTEGER NOT NULL DEFAULT 0, content_fingerprint TEXT NOT NULL DEFAULT '', has_pending_import INTEGER NOT NULL DEFAULT 0, session_started_at REAL, inherited_history_end_ordinal INTEGER, history_replay_complete INTEGER NOT NULL DEFAULT 1, parent_session_id TEXT, project_name TEXT, image_attachment_count INTEGER NOT NULL DEFAULT 0);
CREATE TABLE partial_evidence (
    source TEXT NOT NULL,
    position INTEGER NOT NULL,
    observed_at REAL NOT NULL,
    PRIMARY KEY (source, position)
);
CREATE TABLE session_counters (
    session_id TEXT PRIMARY KEY NOT NULL,
    input_tokens INTEGER NOT NULL,
    cached_input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    quality TEXT NOT NULL
, last_observed_at REAL, cache_write_input_tokens INTEGER);
CREATE TABLE session_metadata (
    session_id TEXT PRIMARY KEY NOT NULL,
    parent_session_id TEXT,
    project_id TEXT,
    project_name TEXT,
    started_at REAL,
    image_attachment_count INTEGER NOT NULL DEFAULT 0 CHECK(image_attachment_count >= 0),
    updated_at REAL NOT NULL
);
CREATE TABLE usage_events (
    event_key TEXT PRIMARY KEY NOT NULL,
    occurred_at REAL NOT NULL,
    session_id TEXT,
    model TEXT,
    project_path TEXT,
    input_tokens INTEGER NOT NULL CHECK(input_tokens >= 0),
    cached_input_tokens INTEGER NOT NULL CHECK(cached_input_tokens >= 0 AND cached_input_tokens <= input_tokens),
    output_tokens INTEGER NOT NULL CHECK(output_tokens >= 0),
    source_path TEXT NOT NULL,
    source_generation INTEGER NOT NULL,
    source_position INTEGER NOT NULL, cache_write_input_tokens INTEGER, high_context_pricing INTEGER CHECK(high_context_pricing IN (0, 1)),
    UNIQUE(source_path, source_generation, source_position)
);
CREATE INDEX parsing_state_session_idx ON parsing_state(session_id);
CREATE INDEX partial_evidence_time_idx ON partial_evidence(observed_at);
CREATE INDEX session_metadata_parent_idx ON session_metadata(parent_session_id);
CREATE INDEX usage_events_analytics_idx
ON usage_events(occurred_at, model, project_path, session_id);
CREATE INDEX usage_events_occurred_at_idx ON usage_events(occurred_at);
PRAGMA user_version = 18;
