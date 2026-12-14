#ifndef CODERIM_MOBILE_REPORT_H
#define CODERIM_MOBILE_REPORT_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Timestamps are seconds since the Foundation reference date. A window's absent
   reset or percentage is NaN. A returned index of SIZE_MAX means no window. */
typedef struct {
    double reset, used;
    bool matches_headline;
} CRMobileReportWindow;
typedef struct {
    double local_updated, limits_updated, limit_age;
    int64_t today;
    bool age_local, has_local_date, age_limits, partial_limits, has_limit_date;
} CRMobileProviderReading;
typedef struct {
    size_t first, second;
    double first_remaining, second_remaining;
    int64_t today;
    bool stale_local, stale_limits;
} CRMobileProviderProjection;
CRMobileProviderProjection cr_mac_mobile_provider(CRMobileProviderReading reading, double now,
    size_t window_count, const void *context, CRMobileReportWindow (*window)(const void *, size_t));
#endif
