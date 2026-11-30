#ifndef CODERIM_STORAGE_IDENTITY_H
#define CODERIM_STORAGE_IDENTITY_H
#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>

typedef struct { uint8_t ascii[64]; uint8_t valid; } cr_digest_text;
typedef struct { int64_t input, cached, output; } cr_identity_usage;
typedef struct {
    uint64_t timestamp_bits;
    int64_t ordinal;
    cr_identity_usage last, cumulative;
    uint8_t has_ordinal, has_last, has_cumulative;
} cr_event_identity;

/* Ordered catalog IDs are borrowed at insertion, hashed once, and joined by
   exact stored SHA-256 text. Match returns the first source row, or -1. */
typedef struct CRAnalyticsCatalog CRAnalyticsCatalog;
CRAnalyticsCatalog *cr_analytics_catalog_new(void);
void cr_analytics_catalog_free(CRAnalyticsCatalog *catalog);
/* Flags: 1 created is present, 2 updated is present, 4 indexed tokens > 0. */
int32_t cr_analytics_catalog_add(CRAnalyticsCatalog *catalog, const uint8_t *id, size_t length,
    uint8_t flags, double created, double updated);
intptr_t cr_analytics_catalog_match(CRAnalyticsCatalog *catalog, const uint8_t *id, size_t length, bool detailed);
typedef bool (*CRCatalogMissingFile)(void *context, size_t index);
typedef void (*CRCatalogEmitChat)(void *context, size_t index, cr_digest_text digest);
/* Callbacks borrow context synchronously and cannot mutate the catalog.
   1 means sorted output; 2 returns source order for exceptional Foundation dates. */
int32_t cr_analytics_catalog_indexed(const CRAnalyticsCatalog *catalog, double cutoff, bool has_cutoff,
    double through, double distant_past, void *context, CRCatalogMissingFile missing, CRCatalogEmitChat emit);

// Borrows exactly 32 digest bytes for the call. Returns all 64 lowercase digits by value.
cr_digest_text cr_digest_hex(const uint8_t *digest, size_t length);
// Borrows the session's UTF-8 spelling. An unsupported length requests the existing host formatter.
cr_digest_text cr_codex_event_identity(const uint8_t *session, size_t length, cr_event_identity fields);
// The key belongs to the CodeRim database. Both buffers are borrowed only for the call.
cr_digest_text cr_usage_project_identity(const uint8_t *path, size_t path_length, const uint8_t *key, size_t key_length);
// has_agent distinguishes an absent agent from an empty suffix. Invalid session requests the original host formatter.
typedef struct { cr_digest_text session, parent; } cr_claude_lineage;
cr_digest_text cr_claude_message_identity(const uint8_t *id, size_t length);
cr_claude_lineage cr_claude_lineage_identity(const uint8_t *id, size_t length, const uint8_t *agent, size_t agent_length, bool has_agent);
#endif
