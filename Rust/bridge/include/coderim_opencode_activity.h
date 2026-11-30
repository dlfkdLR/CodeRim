#ifndef CODERIM_OPENCODE_ACTIVITY_H
#define CODERIM_OPENCODE_ACTIVITY_H

#include <stdint.h>

#ifdef __clang__
#pragma clang assume_nonnull begin
#endif

typedef struct {
    const char *id, *directory, *title;
    double since;
    uint8_t busy, compacting;
} CROpenCodeActivity;

typedef void (*CROpenCodeVisit)(void *context, CROpenCodeActivity row);
typedef double (*CROpenCodeNumber)(const char *text);

// Synchronously reads the seven-column activity query on the caller's read-only
// SQLite connection. Text pointers are borrowed only during the callbacks.
// An empty empty_query skips the prior-empty fast path. Returns the number of
// query rows seen, including rows hidden by the linger limit.
int32_t cr_opencode_activity_read(void *db, const char *query, const char *empty_query,
                                  const char *cutoff,
                                  double now_reference, double reference_epoch,
                                  double linger, void *context,
                                  CROpenCodeNumber parse, CROpenCodeVisit visit);

#ifdef __clang__
#pragma clang assume_nonnull end
#endif

#endif
