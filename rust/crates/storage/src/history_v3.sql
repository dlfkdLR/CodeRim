-- A native event normally has one source. Store that one integer with
-- the event, and create an extra link only for an actual second copy.
-- Imported and older events stay unowned unless a native link already
-- exists. Never infer provenance from timestamps, positions or filenames.
ALTER TABLE events ADD COLUMN native_source INTEGER REFERENCES native_sources(id);
CREATE INDEX events_unowned ON events(id) WHERE native_source IS NULL;
UPDATE events SET native_source=(
    SELECT min(source) FROM native_events WHERE event=events.id
) WHERE id IN (SELECT event FROM native_events);
DELETE FROM native_events WHERE (event,source) IN (
    SELECT id,native_source FROM events WHERE native_source IS NOT NULL
);
PRAGMA user_version = 3;
