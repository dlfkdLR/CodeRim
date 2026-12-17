#ifndef CODERIM_APP_SERVER_RESPONSE_H
#define CODERIM_APP_SERVER_RESPONSE_H
#include <stddef.h>
#include <stdint.h>
enum { CR_RPC_ABSENT, CR_RPC_FOUND, CR_RPC_FOUNDATION };
typedef struct { size_t offset, length; uint32_t status; } CRAppServerResponse;
// Search complete and final unterminated JSON lines. Offsets borrow the input buffer.
// Nonzero last selects the last reply. Foundation handles unusual numeric/string spellings.
CRAppServerResponse cr_app_server_response(const uint8_t *input, size_t length, uint8_t last);

typedef struct { const uint8_t *bytes; size_t count; } cr_rpc_label;
typedef struct {
    cr_rpc_label group, limit_name, model_name;
    int64_t duration;
    double used, resets_at;
} cr_rpc_window;
typedef void (*cr_rpc_receive_window)(void *, const cr_rpc_window *);
enum { CR_LIMIT_FALLBACK, CR_LIMIT_OK, CR_LIMIT_MALFORMED, CR_LIMIT_SERVER };
typedef struct {
    // Optional response plan on CR_LIMIT_OK or error message on CR_LIMIT_SERVER.
    // Borrowed from the selected line. Neither identifies the signed-in account.
    cr_rpc_label detail;
    int64_t count;
    double expires;
    uint8_t status, has_count, unlimited;
} cr_rpc_limits;
/* Pass a line found by cr_app_server_response. Strings remain valid for the life of that input. NaN
   marks an absent timestamp. On fallback discard any callback rows. */
cr_rpc_limits cr_project_account_limits(const uint8_t *line, size_t length, void *context,
                                        cr_rpc_receive_window receive);

// One writable pair per group in primary, secondary order. Missing numbers use
// NaN. A zero duration on return omits the slot. Returns 1 for a valid buffer.
typedef struct {
    int64_t duration;
    double used, remaining, reset;
} cr_codex_slot;
uint8_t cr_codex_quota_windows_v1(cr_codex_slot (*groups)[2], size_t count);

#endif
