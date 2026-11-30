#ifndef CODERIM_MOBILE_H
#define CODERIM_MOBILE_H

#if defined(__APPLE__)
#include "coderim_glyph_points.h"
#include <CoreFoundation/CFArray.h>
#include <CoreFoundation/CFLocale.h>
#include <CoreFoundation/CFString.h>
#endif
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum { CR_MOBILE_MISSING, CR_MOBILE_ENABLE, CR_MOBILE_DISABLE };

typedef struct {
    int64_t revision;
    double data_version, evaluated_at, stale_at;
    uint8_t has_evaluation;
} cr_mobile_version;

#ifdef __cplusplus
extern "C" {
#endif
/* Writes a complete JSON preferences request for ordinary comma-separated relay IDs.
   Count is the host array count. On fallback returns zero; discard the scratch output. */
size_t cr_mobile_preferences_json(const uint8_t *input, size_t length, size_t count,
                                  uint8_t *output, size_t capacity);
/* UTF-8 byte offsets for relay, ID and secret in a CodeRim pairing payload.
   A zero relay_start means invalid. The input is borrowed for this call only. */
typedef struct { uint16_t relay_start, relay_end, id_end; } cr_mobile_pairing_ranges;
cr_mobile_pairing_ranges cr_mobile_pairing_fields(const uint8_t *data, size_t length);
#if defined(__APPLE__)
/* Alternating CFString names and IDs. A nonempty query matches in the given locale.
   Output has room for one index per pair. Returns SIZE_MAX for an invalid buffer. */
size_t cr_mobile_search_providers(CFArrayRef pairs, CFStringRef query, CFLocaleRef locale,
                                  size_t *output, size_t capacity);
#endif
/* Byte offsets refer to the borrowed compact UTF-8 response. Nonnull rows are owned
   by the returned plan. A zero content.start indicates an absent catalog. */
typedef struct { uint32_t start, end; } cr_mobile_catalog_span;
typedef struct { cr_mobile_catalog_span id, name; } cr_mobile_catalog_row;
typedef struct { cr_mobile_catalog_span content; uint32_t first, count; } cr_mobile_catalog_range;
typedef struct {
    cr_mobile_catalog_row *providers;
    size_t count;
    cr_mobile_catalog_range available, display;
} cr_mobile_catalog_result;
cr_mobile_catalog_result cr_mobile_catalog_plan(const uint8_t *input, size_t length);
void cr_mobile_catalog_free(cr_mobile_catalog_result plan);
cr_mobile_catalog_span cr_mobile_refresh_clock_span(const uint8_t *input, size_t length, double decoded);
double cr_mobile_refresh_clock(const uint8_t *previous, size_t previous_length, cr_mobile_catalog_span clock,
                               const uint8_t *current, size_t length);
/* One handle per snapshot HTTP task. Serialize all borrows. Append only borrows the given
   chunk. Take transfers ownership of the resulting bytes independently of the handle.
   Null bytes indicate an empty or unavailable body. Free nonnull bytes once with the
   returned capacity and drop the handle once, including on cancellation or rejection. */
typedef struct cr_mobile_snapshot_body cr_mobile_snapshot_body;
typedef struct { uint8_t *data; size_t length, capacity; } cr_mobile_snapshot_bytes;
enum { CR_SNAPSHOT_OK, CR_SNAPSHOT_INVALID, CR_SNAPSHOT_REJECTED, CR_SNAPSHOT_TOO_LARGE };
cr_mobile_snapshot_body *cr_mobile_snapshot_body_new(void);
uint8_t cr_mobile_snapshot_body_header(cr_mobile_snapshot_body *body, bool http, int64_t status);
uint8_t cr_mobile_snapshot_body_append(cr_mobile_snapshot_body *body, const uint8_t *chunk, size_t count);
cr_mobile_snapshot_bytes cr_mobile_snapshot_body_take(cr_mobile_snapshot_body *body);
void cr_mobile_snapshot_body_drop(cr_mobile_snapshot_body *body);
void cr_mobile_snapshot_bytes_free(uint8_t *data, size_t capacity);
/* Synchronous callback appends a label when the requested source matches. The context
   belongs to the caller and is never retained. Session ordinals preserve display order. */
enum { CR_DASH_REPEAT, CR_DASH_CATALOG, CR_DASH_FOCUS, CR_DASH_ID };
enum { CR_DASH_EMPTY, CR_DASH_ASLEEP, CR_DASH_WAITING, CR_DASH_WORKING, CR_DASH_QUIET };
typedef bool (*cr_mobile_dashboard_label)(void *context, size_t row, uint8_t source);
typedef struct { uint8_t headline; bool usage, tokens; } cr_mobile_dashboard_display;
cr_mobile_dashboard_display cr_mobile_dashboard_projection(
    size_t devices, size_t online, int64_t working, int64_t waiting,
    bool windows, bool token_count, bool readable_tokens, size_t session_count,
    void *context, cr_mobile_dashboard_label resolve);
/* Age displayed by the dashboard, in seconds. Equal values share a label. */
uint64_t cr_mobile_dashboard_display_seconds(double elapsed_seconds);
/* Reads 32 digest bytes and writes 64 lowercase ASCII bytes on success. */
bool cr_mobile_digest_hex(const uint8_t *digest, size_t length, uint8_t *output, size_t capacity);
/* Writes two lowercase ASCII digits per byte to disjoint caller storage.
   Empty input succeeds. Invalid length, missing storage or insufficient capacity writes nothing. */
bool cr_mobile_push_token_hex(const uint8_t *input, size_t length, uint8_t *output, size_t capacity);
/* The input holds ephemeral equality keys for available IDs followed by saved IDs.
   Missing returns indices into the combined list. Enable/disable return indices
   into the same list, with key_count denoting the requested new ID. Zero indices
   for a toggle means the request would select fewer than 1 or more than 100.
   SIZE_MAX requests native fallback. Buffers must be disjoint and valid for the call. */
size_t cr_mobile_provider_indices(uint8_t operation, const uint32_t *keys, size_t key_count,
                                  size_t available_count, uint32_t target,
                                  uint32_t *output, size_t capacity);
uint8_t cr_mobile_supersedes(cr_mobile_version candidate, cr_mobile_version current);
typedef struct { bool register_push, check_activities; } cr_mobile_refresh_plan;
enum { CR_REFRESH_ACCEPT, CR_REFRESH_KEEP, CR_REFRESH_RETRY, CR_REFRESH_FALLBACK };
cr_mobile_refresh_plan cr_mobile_refresh_header(cr_mobile_version incoming, cr_mobile_version displayed,
                                                bool previous_push, bool next_push);
uint8_t cr_mobile_reconcile_snapshot(cr_mobile_version incoming, const cr_mobile_version *versions,
                                     size_t count, bool may_retry);
enum { CR_REG_BEGIN, CR_REG_WAKE, CR_REG_SUCCESS, CR_REG_ERROR };
enum { CR_REG_FINISH, CR_REG_SLEEP, CR_REG_SEND, CR_REG_ADVANCE };
enum { CR_REG_QUIET, CR_REG_LIVE, CR_REG_FOREGROUND, CR_REG_RETRYING, CR_REG_EXHAUSTED };
typedef struct { uint8_t action, delay, notice; } cr_registration_step;
cr_registration_step cr_mobile_registration_step(bool activity, uint8_t attempt, uint8_t event,
                                                  bool cancelled, bool same_login, bool relay_push);
/* The follow policy first requests an OS permission or clock observation when necessary. */
enum { CR_FOLLOW_REFRESH, CR_FOLLOW_USER_STOP, CR_FOLLOW_RESUMED };
enum { CR_FOLLOW_NONE, CR_FOLLOW_PERMISSION, CR_FOLLOW_CLOCK, CR_FOLLOW_START, CR_FOLLOW_STOP };
enum { CR_FOLLOW_KEEP_TIMER, CR_FOLLOW_CLEAR_TIMER, CR_FOLLOW_REMEMBER_TIMER };
typedef struct { bool stopped, automatic; } cr_follow_state;
typedef struct { bool tasks, push, active, busy; } cr_follow_observation;
typedef struct { cr_follow_state state; uint8_t timer, action; } cr_follow_transition;
cr_follow_transition cr_mobile_follow(cr_follow_state state, cr_follow_observation observation, uint8_t event,
                                     bool supplied, bool allowed, double elapsed);
/* Only public count/status categories cross this boundary. The host owns task text and device identity. */
enum { CR_ISLAND_IDLE, CR_ISLAND_NO_DEVICE, CR_ISLAND_OFFLINE, CR_ISLAND_WAITING,
       CR_ISLAND_WORKING, CR_ISLAND_UNKNOWN, CR_ISLAND_SIGN_IN, CR_ISLAND_PERMISSIONS };
typedef struct { double primary, secondary; uint8_t status; } cr_mobile_island_reading;
/* Quota inputs and outputs use nonfinite values for unavailable readings. */
cr_mobile_island_reading cr_mobile_read_island(int64_t waiting, int64_t working, int64_t unavailable,
                                               uint8_t quota_issue, double primary, double secondary);

#ifdef __cplusplus
}
#endif
#endif
