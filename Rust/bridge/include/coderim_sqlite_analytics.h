#ifndef CODERIM_SQLITE_ANALYTICS_H
#define CODERIM_SQLITE_ANALYTICS_H
#include "coderim_accounting.h"
#include <stddef.h>
#include <stdbool.h>
typedef struct {
    int32_t bucket;
    /* Across all visitors in one read, equal nonempty model names have the
       same starting address and distinct names have distinct starting addresses.
       Read bytes only during a callback. Copy any text needed after return. */
    const uint8_t *model;
    size_t length;
    cr_usage usage, high;
    int32_t unknown;
} cr_analytics_summary;
typedef void (*cr_visit_analytics)(void *, cr_analytics_summary);
/* A single, exclusive read-only statement on the host's existing transaction.
   0 = complete, 1 = use released queries, 2 = SQLite step error. */
int32_t cr_read_apple_analytics(void *statement, const double *ends, size_t count, int64_t threshold,
                                void *context, cr_visit_analytics visit);
typedef struct {
    const uint8_t *id;
    size_t id_len;
    const uint8_t *name;
    size_t name_len, sessions;
    cr_analytics_summary model;
} cr_project_summary;
typedef void (*cr_visit_project)(void *, cr_project_summary);
/* Columns 7 and 8 are project ID and session ID. The second statement selects
   project_name from session_metadata by the bound session ID. Status 3
   delivers complete model/bucket rows and delegates only projects to the host. */
int32_t cr_read_apple_project_analytics(void *statement, void *metadata, const double *ends, size_t count, int64_t threshold,
                                        void *context, cr_visit_analytics visit, cr_visit_project projects);
typedef struct {
    const uint8_t *bytes;
    size_t length;
} cr_analytics_text;
typedef struct {
    cr_analytics_text id, project, name, parent;
    double start, activity;
    int32_t has_start;
    int64_t images;
    size_t children;
    const cr_analytics_summary *models;
    size_t model_count;
} cr_session_summary;
typedef void (*cr_visit_session)(void *, cr_session_summary);
/* Metadata returns project_name, started_at, parent_session_id and image_attachment_count.
   A session visitor requires a writable sessions_complete flag. It becomes 1 after all
   session rows are delivered, including for the empty result. When 0, use the released
   session query. The model and project status codes are the same as above. */
int32_t cr_read_apple_session_analytics(void *statement, void *metadata, const double *ends, size_t count,
                                        int64_t threshold, void *context, cr_visit_analytics visit,
                                        cr_visit_project projects, cr_visit_session sessions, int32_t *sessions_complete);
/* The host lends count raw session IDs as packed bytes and per-ID lengths (1..256).
   The opener transfers ownership of its SQLite connection or returns NULL.
   On success output contains a nonnegative total or -1 per original ID; returns
   0 for invalid spans without opening a connection or writing output. */
int32_t cr_read_session_family_totals(const uint8_t *bytes, size_t length,
    const uint16_t *lengths, size_t count, uint8_t claude, void *context,
    void *(*open_reader)(void *), int64_t *output);
/* Pointers borrow the current SQLite row only. A null name denotes no
   display title. When ready is zero Swift applies its Unicode title rules. */
typedef struct { const uint8_t *bytes; size_t length; uint8_t ready; } CRLocalThreadName;
typedef struct {
    const char *id, *rollout, *cwd, *prompt, *project, *source, *model, *effort, *daybreak_fallback;
    CRLocalThreadName name, nickname;
    int64_t tokens, created, updated;
    bool daybreak;
} CRLocalThreadRow;
enum { CR_THREAD_ROLLOUT = 1, CR_THREAD_NAME = 2, CR_THREAD_NICKNAME = 4, CR_THREAD_SOURCE = 8 };
uint8_t cr_read_local_thread_rows(void *db, bool archived, bool limited, int64_t limit, void *context,
                                  void (*visit)(void *, const CRLocalThreadRow *));
/* Borrow ordinary unescaped spawn metadata directly from the supplied source.
   A null parent requests the host JSON reader for other input representations. */
typedef struct { const uint8_t *parent; size_t parent_len; const uint8_t *nickname; size_t nickname_len; } CRLocalThreadSpawn;
CRLocalThreadSpawn cr_local_thread_spawn(const uint8_t *bytes, size_t length);
/* One breadth-first level of sorted, NUL-terminated SQLite binding strings.
   All six C strings are borrowed only for the visit, after each SELECT has finalized. */
typedef struct { const char *id, *name, *prompt, *nickname, *source, *rollout; } CRLocalThreadParent;
void cr_read_local_thread_ancestors(void *db, uint8_t fields, const uint8_t *keys, size_t length,
                                   void *context, void (*visit)(void *, const CRLocalThreadParent *));
/* Stream project labels (desktop = 0) or recent desktop titles (desktop = 1).
   The ID is NUL-terminated. The title has the supplied byte count. A zero
   ready flag asks Swift to apply Foundation title rules. Both expire on return. */
void cr_read_codex_catalog_labels(void *db, uint8_t desktop, void *context,
    void (*visit)(void *, const char *id, const uint8_t *title, size_t length, uint8_t ready));
/* Read a bound project, session query through SQLITE_DONE or its SQLite error.
   Select DISTINCT pairs unless count is zero. With zero keys the query may
   return duplicates. The reader still steps the statement but never calls visit.
   keys contains count fixed 64-byte lowercase project digests (at most 4096).
   Return -1 before stepping for unsupported inputs. Borrow both row spans only
   during the callback. Non-ASCII project IDs require Swift membership checking. */
int32_t cr_read_matching_project_sessions(void *statement, const uint8_t *keys, size_t count,
    void *context, void (*visit)(void *, const uint8_t *, size_t, const uint8_t *, size_t, bool));

typedef struct { const uint8_t *bytes; size_t count; } CRRemoteCatalogText;
typedef struct {
    const char *host, *thread, *timestamp;
    CRRemoteCatalogText title, project;
    uint8_t formatted;
} CRRemoteCatalogRow;
/* The callback consumes all borrowed fields before the next SQLite step.
   For formatted rows, an empty title requests the ordinary thread-ID title.
   Raw rows retain the original title and current working directory for Foundation. */
void cr_read_remote_session_catalog(void *db, const char *lower, const char *upper,
                                    void *context, void (*visit)(void *, CRRemoteCatalogRow));
#endif
