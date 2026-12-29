#ifndef CODERIM_APPLE_V1_H
#define CODERIM_APPLE_V1_H
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    CODERIM_OK = 0,
    CODERIM_INVALID_REQUEST = 1,
    CODERIM_UNSUPPORTED = 2,
    CODERIM_CANCELLED = 3,
    CODERIM_INVALID_HANDLE = 4,
    CODERIM_TOO_LARGE = 5,
    CODERIM_FAILED = 6,
    CODERIM_WIDGET_TIMELINE = 1,
    CODERIM_PHONE_SESSION = 2,
    CODERIM_LIVE_ACTIVITY = 3,
};

typedef struct {
    const uint8_t *data;
    size_t len;
    int32_t status;
} CodeRimAppleResultV1;

uint32_t coderim_apple_v1_version(void);
/* Zero means all request slots are in use. */
uint64_t coderim_apple_v1_begin(void);
/* One call per handle. Input is borrowed for this call only. Empty inputs
   may have NULL pointers. The returned bytes are immutable. */
CodeRimAppleResultV1 coderim_apple_v1_call(
    uint64_t id, uint32_t operation,
    const uint8_t *options, size_t options_len,
    const uint8_t *body, size_t body_len
);
/* Safe during the call. Never frees a completed result. */
int32_t coderim_apple_v1_cancel(uint64_t id);
/* Release exactly once, after the result is copied, including error paths. */
int32_t coderim_apple_v1_release(uint64_t id);

#ifdef __cplusplus
}
#endif
#endif
