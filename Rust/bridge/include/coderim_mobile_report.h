#ifndef CODERIM_MOBILE_REPORT_H
#define CODERIM_MOBILE_REPORT_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct { uint64_t before, after; } CRMobileReportNumberPair;
/* UINT64_MAX represents an absent optional field. Nonfinite values are sent as positive infinity.
   Return 0 for the same report, 1 for a change or 2 if the shape exceeds the supported batch. */
uint8_t cr_mobile_report_changed(const CRMobileReportNumberPair *pairs, size_t count, bool same_fields);
#endif
