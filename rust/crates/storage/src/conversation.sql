-- Optional private chart data. No transcript bodies, tool parameters, paths,
-- clear-text session IDs or file names are stored. Read-only v1/v2 and early
-- v3 stores can be opened without these tables.
CREATE TABLE IF NOT EXISTS conversation_sources (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    profile TEXT NOT NULL,
    UNIQUE(source,profile)
) STRICT;
CREATE TABLE IF NOT EXISTS conversation_events (
    source INTEGER NOT NULL REFERENCES conversation_sources(id) ON DELETE CASCADE,
    event TEXT NOT NULL,
    kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),
    at INTEGER NOT NULL,
    ns INTEGER NOT NULL CHECK(ns BETWEEN 0 AND 999999),
    label TEXT NOT NULL,
    agent INTEGER NOT NULL CHECK(agent IN (0,1)),
    -- A session can first become known when the answer arrives.
    waiting TEXT,
    resolved TEXT,
    PRIMARY KEY(source,event,kind)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS conversation_range ON conversation_events(at,ns);
CREATE INDEX IF NOT EXISTS conversation_pending
    ON conversation_events(source,waiting) WHERE waiting IS NOT NULL;
CREATE INDEX IF NOT EXISTS conversation_duplicates ON conversation_events(event);
CREATE TABLE IF NOT EXISTS conversation_tiers (
    source INTEGER NOT NULL REFERENCES conversation_sources(id) ON DELETE CASCADE,
    session TEXT NOT NULL,
    label TEXT NOT NULL,
    PRIMARY KEY(source,session)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS conversation_excluded (
    event TEXT PRIMARY KEY NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS conversation_turns (
    source INTEGER NOT NULL REFERENCES conversation_sources(id) ON DELETE CASCADE,
    event TEXT NOT NULL,
    session TEXT NOT NULL,
    at INTEGER NOT NULL,
    ns INTEGER NOT NULL CHECK(ns BETWEEN 0 AND 999999),
    agent INTEGER NOT NULL CHECK(agent IN (0,1)),
    model TEXT NOT NULL,
    effort TEXT,
    speed TEXT,
    PRIMARY KEY(source,event)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS conversation_session ON conversation_turns(session,at,ns);
CREATE INDEX IF NOT EXISTS conversation_turn_duplicates ON conversation_turns(event);
CREATE INDEX IF NOT EXISTS conversation_answer ON conversation_turns(source,session,at,ns);
CREATE INDEX IF NOT EXISTS conversation_fallback ON conversation_turns(source,at,ns);

-- A different profile can advance the common accounting checkpoint.
-- Retain this profile's chart until it can verify and reproject that file.
CREATE TABLE IF NOT EXISTS conversation_stale (
    source INTEGER PRIMARY KEY REFERENCES conversation_sources(id) ON DELETE CASCADE
) STRICT;

-- One streamed Claude answer can own multiple tool/skill observations.
-- Bind each to the same anonymous key as the accounting exclusion, even
-- if the first block that proves a deletion arrives in a later scan.
CREATE TABLE IF NOT EXISTS conversation_owners (
    source INTEGER NOT NULL REFERENCES conversation_sources(id) ON DELETE CASCADE,
    event TEXT NOT NULL,
    owner TEXT NOT NULL,
    PRIMARY KEY(source,event,owner)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS conversation_owner ON conversation_owners(owner);
