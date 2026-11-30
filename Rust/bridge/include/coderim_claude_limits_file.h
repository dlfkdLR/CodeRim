#ifndef CODERIM_CLAUDE_LIMITS_FILE_H
#define CODERIM_CLAUDE_LIMITS_FILE_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
    double fetched, five_hour_used, five_hour_reset, seven_day_used, seven_day_reset;
} CRClaudeLimitReading;

enum { CR_CLAUDE_FILE_MISSING, CR_CLAUDE_FILE_NATIVE, CR_CLAUDE_FILE_DECODED, CR_CLAUDE_FILE_FOUNDATION_IO };
/* Times in the file use Unix seconds. NaN marks an absent window or reset. The
   fallback decoder only borrows the bytes from this open file during the call. */
uint8_t cr_read_claude_limit_file(const char *path, CRClaudeLimitReading *output,
                                  void *context, void (*decode)(void *, const uint8_t *, size_t));
/* All four dates below use Foundation reference-date seconds. NaN is an absent reset. */
bool cr_claude_limits_stale(double now, double fetched, double weekly, double session);
#endif

