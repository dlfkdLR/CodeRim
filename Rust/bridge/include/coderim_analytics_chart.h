#ifndef CODERIM_ANALYTICS_CHART_H
#define CODERIM_ANALYTICS_CHART_H
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#ifdef __APPLE__
#include <CoreFoundation/CFString.h>
#endif

typedef struct {
    int64_t input, cached, output;
    uint8_t model_slots; /* Bit positions of canonically equal leading model IDs. */
} cr_chart_row;

typedef struct {
    int64_t values[6]; /* Up to five models followed by Other, or input/cached/output. */
    uint8_t valid;
} cr_chart_stack;

#ifdef __cplusplus
extern "C" {
#endif
/* Borrow count initialized rows for this call. mode 0 = input/output,
   1 = uncached/cached/output, 2 = named models and Other. */
cr_chart_stack cr_project_chart_stack(const cr_chart_row *rows, size_t count, uint8_t mode);

/* Order the visible prefix by descending total, then the host's string order, then input order. */
typedef int32_t (*CRCompareSessionIDs)(const void *context, uint32_t left, uint32_t right);
void cr_rank_settings_sessions(const int64_t *totals, uint32_t count, uint32_t *indices, uint32_t limit,
                              const void *context, CRCompareSessionIDs compare);
#ifdef __APPLE__
typedef struct cr_analytics_search cr_analytics_search;
typedef struct { const size_t *indices; size_t visible, total; } cr_analytics_search_result;
typedef void *(*CRFormatSearchDate)(const void *context, double reference_seconds, uint8_t iso,
                                    double *day_start, double *day_end);
cr_analytics_search *cr_analytics_search_new(void);
void cr_analytics_search_free(cr_analytics_search *handle);
void cr_analytics_search_begin(cr_analytics_search *handle, size_t limit);
void cr_analytics_search_row(cr_analytics_search *handle, size_t ordinal, CFStringRef title, CFStringRef id,
                             CFStringRef query, bool has_date, double reference_seconds,
                             const void *context, CRFormatSearchDate format);
cr_analytics_search_result cr_analytics_search_finish(cr_analytics_search *handle);
#endif
#ifdef __cplusplus
}
#endif
#endif
