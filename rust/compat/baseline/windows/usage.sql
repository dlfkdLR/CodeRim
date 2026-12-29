-- Isolated Windows 2.1.41 UsageRepository database, synthetic inputs only.
-- All event times are UTC milliseconds. Input excludes cache reads and writes.
BEGIN TRANSACTION;
PRAGMA user_version = 2;
CREATE TABLE attachments(provider TEXT NOT NULL, id TEXT NOT NULL, session TEXT NOT NULL,
    time INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(provider,id));
INSERT INTO "attachments" VALUES('codex','image.a','session-a',1768478340000,2);
INSERT INTO "attachments" VALUES('claude','image.s','session-s',1768477500000,3);
CREATE TABLE cutoffs (provider TEXT PRIMARY KEY, time INTEGER NOT NULL);
INSERT INTO "cutoffs" VALUES('codex',1766966400000);
CREATE TABLE events (
    provider TEXT NOT NULL, id TEXT NOT NULL, time INTEGER NOT NULL,
    input INTEGER NOT NULL, cached INTEGER NOT NULL, output INTEGER NOT NULL, written INTEGER,
    model TEXT NOT NULL, project TEXT NOT NULL, session TEXT NOT NULL, projectId TEXT NOT NULL,
    highContext INTEGER CHECK(highContext IN (0,1)),
    PRIMARY KEY(provider,id));
INSERT INTO "events" VALUES('codex','turn.d',1767225599000,13,3,4,NULL,'unknown','Delta','session-d','project-d',NULL);
INSERT INTO "events" VALUES('codex','turn.c',1768175999000,220,80,110,NULL,'gpt-5.4','Alpha','session-a','project-a',1);
INSERT INTO "events" VALUES('codex','turn.b',1768435199000,100,0,50,NULL,'gpt-5.3-codex','Alpha','session-a','project-a',0);
INSERT INTO "events" VALUES('codex','turn.a',1768478340000,600,400,200,NULL,'gpt-5.3-codex','Alpha','session-a','project-a',0);
INSERT INTO "events" VALUES('claude','msg.p',1768476600000,35,5,20,10,'claude-sonnet-4-5','Alpha','session-p','project-a',NULL);
INSERT INTO "events" VALUES('claude','msg.s',1768477500000,80,6,46,4,'claude-sonnet-4-5','프로젝트','session-s','project-s',NULL);
CREATE TABLE exclusions(provider TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY(provider,id));
INSERT INTO "exclusions" VALUES('codex','cleared.codex');
INSERT INTO "exclusions" VALUES('codex','cleared.image');
CREATE TABLE repaired_events(provider TEXT NOT NULL, id TEXT NOT NULL, time INTEGER NOT NULL,
    PRIMARY KEY(provider,id));
INSERT INTO "repaired_events" VALUES('claude','msg.s',1768477500000);
CREATE TABLE session_links(provider TEXT NOT NULL, id TEXT NOT NULL, parentId TEXT, PRIMARY KEY(provider,id));
INSERT INTO "session_links" VALUES('codex','session-a',NULL);
INSERT INTO "session_links" VALUES('codex','session-d',NULL);
INSERT INTO "session_links" VALUES('claude','session-s','session-p');
INSERT INTO "session_links" VALUES('claude','session-p',NULL);
CREATE TABLE session_metadata(provider TEXT NOT NULL, id TEXT NOT NULL,
    started INTEGER, project TEXT, projectTime INTEGER, PRIMARY KEY(provider,id));
INSERT INTO "session_metadata" VALUES('codex','session-a',1768172400000,'Alpha',1768478340000);
INSERT INTO "session_metadata" VALUES('codex','session-d',NULL,NULL,NULL);
INSERT INTO "session_metadata" VALUES('claude','session-s',1768477500000,'프로젝트',1768477500000);
INSERT INTO "session_metadata" VALUES('claude','session-p',1768476600000,'Alpha',1768476600000);
CREATE INDEX events_date ON events(provider,time);
CREATE INDEX events_session ON events(provider,session,time);
COMMIT;
