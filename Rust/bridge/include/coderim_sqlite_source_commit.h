#ifndef CODERIM_SQLITE_SOURCE_COMMIT_H
#define CODERIM_SQLITE_SOURCE_COMMIT_H
#include "coderim_accounting.h"
#ifdef __APPLE__
typedef struct { size_t offset; intptr_t length; } cr_commit_text; /* negative length is NULL */
typedef struct { cr_commit_text source; int64_t position; double observed_at; } cr_commit_evidence;
typedef struct {
    cr_commit_text source, file_id, fingerprint, session, model, project, parent, project_name;
    int64_t generation, offset, size, modified, ordinal, images;
    double started;
    uint8_t skipping, pending, inherits, replay, has_started, has_ordinal;
} cr_commit_checkpoint;
typedef struct {
    cr_commit_checkpoint checkpoint;
    /* Stored counter time is Unix seconds, expected counter time is Foundation reference seconds. */
    cr_state counter, expected;
    int64_t epoch, byte_limit;
    uint8_t has_counter, has_expected, has_epoch, has_events, merges_messages;
} cr_source_commit;
/* All buffers are borrowed through this call and disjoint from the live SQLite
   connection. write_events synchronously feeds the host's bounded event batches
   to the supplied, already prepared statement. It returns changes or -1 on a
   captured host error. Error text is valid only within the report callback. */
typedef struct cr_commit_cache cr_commit_cache;
/* Use a separate initially NULL slot per connection and dispose it before close. */
void cr_dispose_source_commit_cache(cr_commit_cache **cache);
/* Only on a private writer after BEGIN IMMEDIATE, with an empty cache slot.
   The reset and subsequent source writes remain uncommitted. Roll back on any
   failure. Dispose of the cache on completion, before closing that writer.
   Status: 0 staged, 1 SQL error, 7 invalid call. Error text is borrowed. */
int32_t cr_stage_usage_rebuild(void *db, cr_commit_cache **cache, void *context,
    void (*report)(void *, const char *));
/* Read the import cutoff and epoch in a deferred transaction on the caller's connection.
   The cutoff callback borrows the original SQLite UTF-8 bytes. Return 0 on
   success, 1 on prepare failure, 2 on step failure, or 7 for an invalid call. */
int32_t cr_read_import_policy(void *db, int64_t *epoch,
    void *context, void (*cutoff)(void *, const uint8_t *, size_t),
    void (*report)(void *, const char *));
int32_t cr_commit_usage_source(void *db, cr_commit_cache **cache, const cr_source_commit *request,
    const uint8_t *text, size_t text_size, const cr_commit_evidence *evidence, size_t evidence_count,
    const cr_commit_text *excluded, size_t excluded_count, void *context,
    int64_t (*write_events)(void *, void *), void (*report)(void *, const char *));
#endif
#endif
