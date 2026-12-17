#ifndef CODERIM_SOURCE_DISCOVERY_H
#define CODERIM_SOURCE_DISCOVERY_H
#include <stddef.h>
#include <stdint.h>

#ifdef __APPLE__
#include <CoreFoundation/CFURLEnumerator.h>
/* The input keys are the directory, regular file and symlink resource keys.
   The enumerator owns its current URL until the next call. On a resource error
   the caller receives a retained CFError. Status: found 1, end 0, cancelled -1,
   lookup failure -2. The callback is invoked once per enumerated entry. */
CFURLEnumeratorRef cr_create_source_directory(CFURLRef root, CFArrayRef keys) CF_RETURNS_RETAINED;
int8_t cr_next_source_url(CFURLEnumeratorRef enumerator, CFArrayRef keys, CFStringRef extension,
                          uint8_t (*cancelled)(void), CFURLRef *url, CFErrorRef *error);
/* Same ownership and statuses as cr_next_source_url. Stop on the first directory
   enumeration error and return -3 instead of skipping the inaccessible subtree. */
int8_t cr_next_rebuild_source_url(CFURLEnumeratorRef enumerator, CFArrayRef keys, CFStringRef extension,
                                  uint8_t (*cancelled)(void), CFURLRef *url, CFErrorRef *error);
/* Activity charts include package descendants, skip hidden entries, and apply inclusive
   date/size limits to every matching extension. Dates are CF absolute time. */
void cr_visit_activity_logs(CFURLRef root, CFArrayRef keys, CFStringRef extension,
                            double since, uint64_t maximum_size, void *context,
                            void (*visit)(void *context, CFURLRef url, uint64_t size, double modified));
#endif

// Packed paths end in NUL. On success indices contains a stable permutation.
// Unsupported Unicode ordering, excessive sizes, or bad framing returns zero.
uint8_t cr_order_session_paths(const uint8_t *bytes, size_t length,
                               uint32_t *indices, size_t count);
/* Compare a path with the watcher's NUL-terminated ASCII directory names.
   Returns 1 for a match, 0 for an unrelated path, or 2 for Swift comparison. */
uint8_t cr_watch_path(const uint8_t *roots, size_t roots_len, const uint8_t *path, size_t path_len);
/* Start each pass with zeroed totals/flags and cursor set to its first source.
   preferred_plus_one names the first source to resume with a fresh byte budget. */
typedef struct {
    size_t cursor, visited, preferred_plus_one;
    int64_t processed, fingerprint;
    uint8_t has_more;
} CRSourceRefreshPass;
typedef struct {
    size_t index;
    int64_t byte_limit;
} CRSourceRefreshStep;
CRSourceRefreshStep cr_source_refresh_next(CRSourceRefreshPass *pass, size_t count,
    int64_t maximum_bytes, int64_t minimum_source_bytes, uint8_t before_deadline);
void cr_source_refresh_complete(CRSourceRefreshPass *pass, size_t index,
    int64_t processed, int64_t fingerprint, uint8_t has_more);
#endif
