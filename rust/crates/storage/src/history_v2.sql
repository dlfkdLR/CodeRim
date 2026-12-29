-- Upgrade the original preview database atomically. A v1 writer must not
-- append to a store without checking its identity contract and clear boundary.
ALTER TABLE metadata ADD COLUMN identity_platform TEXT
    CHECK(identity_platform IN ('macos', 'windows', 'unknown'));
ALTER TABLE metadata ADD COLUMN cutoff_sub_ms_ns INTEGER NOT NULL DEFAULT 999999
    CHECK(cutoff_sub_ms_ns BETWEEN 0 AND 999999);
ALTER TABLE metadata ADD COLUMN history_revision INTEGER NOT NULL DEFAULT 0
    CHECK(history_revision >= 0);
ALTER TABLE metadata ADD COLUMN activation_id TEXT;
ALTER TABLE metadata ADD COLUMN legacy_undated INTEGER NOT NULL DEFAULT 0 CHECK(legacy_undated IN (0,1));
ALTER TABLE metadata ADD COLUMN legacy_through INTEGER;
ALTER TABLE events ADD COLUMN sub_ms_ns INTEGER NOT NULL DEFAULT 0
    CHECK(sub_ms_ns BETWEEN 0 AND 999999);
ALTER TABLE images ADD COLUMN sub_ms_ns INTEGER NOT NULL DEFAULT 0
    CHECK(sub_ms_ns BETWEEN 0 AND 999999);
ALTER TABLE evidence ADD COLUMN sub_ms_ns INTEGER NOT NULL DEFAULT 0
    CHECK(sub_ms_ns BETWEEN 0 AND 999999);

-- v1 persisted the original OS on conversion. Native v1 collections only
-- carry it in their IDs. Reject ambiguous populations, including mixed copies
-- or tombstones, while leaving their read-only projections available.
WITH ids(id) AS (
    SELECT id FROM events UNION ALL SELECT id FROM images UNION ALL SELECT id FROM excluded
), rules(rule) AS (
    SELECT CASE WHEN origin IN ('macos','windows') THEN origin ELSE 'unknown' END FROM migrations
    UNION
    SELECT CASE WHEN id = lower(id) AND id != upper(id) THEN 'macos'
                WHEN id = upper(id) AND id != lower(id) THEN 'windows'
                ELSE 'unknown' END
    FROM ids WHERE length(id)=64 AND id NOT GLOB '*[^a-fA-F0-9]*'
)
UPDATE metadata
SET history_revision=revision,
    legacy_undated=EXISTS(SELECT 1 FROM legacy_counters WHERE json_extract(state,'$.partial')=1
                         AND json_extract(state,'$.last_observed_ms') IS NULL),
    legacy_through=(SELECT max(json_extract(state,'$.last_observed_ms')) FROM legacy_counters
                    WHERE json_extract(state,'$.partial')=1),
    identity_platform=CASE
        WHEN (SELECT count(*) FROM rules)=1 THEN (SELECT rule FROM rules)
        WHEN EXISTS(SELECT 1 FROM rules) OR EXISTS(SELECT 1 FROM ids)
          OR EXISTS(SELECT 1 FROM checkpoints) OR EXISTS(SELECT 1 FROM sessions)
            THEN 'unknown'
        ELSE NULL
    END;
CREATE INDEX legacy_backfill_pending ON legacy_sources(source) WHERE backfill=1;
PRAGMA user_version = 2;
