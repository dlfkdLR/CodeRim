#ifndef CODERIM_ANALYTICS_CALENDAR_H
#define CODERIM_ANALYTICS_CALENDAR_H
#include <stdbool.h>
#include <stdint.h>

typedef enum { CR_START_DAY, CR_START_MONTH, CR_START_YEAR, CR_MONTH_COUNT,
               CR_ADD_HOUR, CR_ADD_DAY, CR_ADD_MONTH, CR_ADD_YEAR } cr_calendar_operation;
typedef bool (*cr_calendar_step)(void *, cr_calendar_operation, double, double, double *);
typedef void (*cr_calendar_bucket)(void *, double, double);
/* Range 0=today, 1=seven days, 2=thirty days, 3=all time. Dates are Foundation
   reference-date seconds. Callbacks are synchronous. A null emitter only computes the start. */
double cr_analytics_calendar(uint8_t range, double through, double oldest, void *context,
                             cr_calendar_step step, cr_calendar_bucket emit);
#endif
