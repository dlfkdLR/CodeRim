-- Membership of rows first observed by this collector. Rows without a
-- membership (imports, older databases) cannot be removed on a file replay.
-- Source is the same opaque digest as in checkpoints, never a file name.
CREATE TABLE IF NOT EXISTS native_sources (
    id INTEGER PRIMARY KEY, source TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE IF NOT EXISTS native_events (
    event TEXT NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    source INTEGER NOT NULL REFERENCES native_sources(id) ON DELETE CASCADE,
    PRIMARY KEY(event,source)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS events_by_source ON native_events(source);
CREATE TABLE IF NOT EXISTS native_images (
    image TEXT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    source INTEGER NOT NULL REFERENCES native_sources(id) ON DELETE CASCADE,
    PRIMARY KEY(image,source)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS images_by_source ON native_images(source);
CREATE TABLE IF NOT EXISTS native_sessions (
    session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS native_evidence (
    source TEXT NOT NULL, position INTEGER NOT NULL, at INTEGER NOT NULL,
    PRIMARY KEY(source,position,at),
    FOREIGN KEY(source,position,at) REFERENCES evidence(source,position,at) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
