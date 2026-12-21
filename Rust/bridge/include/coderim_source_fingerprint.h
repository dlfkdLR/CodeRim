#ifndef CODERIM_SOURCE_FINGERPRINT_H
#define CODERIM_SOURCE_FINGERPRINT_H
#include <stddef.h>
#include <stdint.h>

typedef struct {
    int64_t bytes_read;
    int32_t status;
} CRUsagePrefixRead;

/* Each nonempty chunk is preceded by a (NULL, 0) cancellation query. Bytes
   are borrowed until that callback returns. The descriptor remains the caller's.
   bytes_read counts all bytes read, including any incomplete chunk on error.
   Only complete chunks are delivered to the visitor.
   status: 0 = consumed budget or reached end, 1 = changed/unreadable, 2 = cancelled. */
typedef int32_t (*cr_usage_prefix_visitor)(void *context, const uint8_t *data, size_t length);
CRUsagePrefixRead cr_read_usage_prefix(int32_t fd, int64_t start, int64_t end, int64_t budget,
                                       void *context, cr_usage_prefix_visitor visitor);
#endif
