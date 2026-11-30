#ifndef CODERIM_SQLITE_SNAPSHOT_H
#define CODERIM_SQLITE_SNAPSHOT_H
#include "coderim_accounting.h"

typedef struct {
    double today, week, month, end, since;
    double today_ref, week_ref, month_ref, now_ref;
} cr_snapshot_dates;
typedef struct {
    cr_usage today, week, month, all_time;
    double updated;
    uint8_t has_updated, partial, history_incomplete;
} cr_usage_snapshot;
typedef struct CRSnapshotReader CRSnapshotReader;
/* Current/history partial flags in bits 1/0. A negative result propagates the
   host's original SQLite error for a restored schema requiring its public query. */
typedef int32_t (*CRSnapshotQuality)(void *context);
/* The actor exclusively lends the same database and reader slot for each call.
   0 is success, 1 prepare/transaction error, 2 step error, 3 callback error. */
int32_t cr_read_usage_snapshot(void *database, CRSnapshotReader **reader, const cr_snapshot_dates *dates,
                               cr_usage_snapshot *out, void *context, CRSnapshotQuality fallback,
                               void (*error)(void *context, const char *message));
void cr_dispose_usage_reader(CRSnapshotReader **reader);
#endif
