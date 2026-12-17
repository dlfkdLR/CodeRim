#ifndef CODERIM_ACCOUNTING_H
#define CODERIM_ACCOUNTING_H

#include <stdint.h>
#include <stddef.h>

typedef struct {
    int64_t input, cached, output, written, has_written;
} cr_usage;

/* Dates on Apple are binary64 seconds from the Foundation reference date.
   Windows passes signed UTC ticks (100 ns). Presence is independent of value. */
typedef struct {
    cr_usage high_water;
    double at;
    int64_t has_high_water, has_at, quality;
} cr_state;
typedef struct {
    cr_usage cumulative, last;
    double at;
    int64_t has_cumulative, has_last;
} cr_observation;
typedef struct {
    cr_state state;
    cr_usage delta;
    int64_t has_delta, diagnostic, repaired;
} cr_result;

typedef struct {
    cr_usage high_water;
    int64_t at, has_high_water, has_at, quality;
} cr_state_ticks;
typedef struct {
    cr_usage cumulative, last;
    int64_t at, has_cumulative, has_last;
} cr_observation_ticks;
typedef struct {
    cr_state_ticks state;
    cr_usage delta;
    int64_t has_delta, diagnostic, repaired;
} cr_result_ticks;

typedef struct {
    int64_t input, cached, output, written;
} cr_increment_counts;

typedef struct {
    int64_t through, today, week, month;
} cr_period_bounds_ticks;
typedef struct {
    int64_t at;
    cr_usage usage;
    int64_t repaired;
} cr_period_event_ticks;
typedef struct {
    cr_usage today, week, month, all_time;
    int64_t latest_at;
    int32_t latest_index, marked;
} cr_period_totals;

#ifdef __cplusplus
extern "C" {
#endif
#ifdef __APPLE__
/* Foundation reference seconds are used for accounting comparisons. The two
   session/task start seconds are Unix seconds for the historical floor test. */
typedef struct {
    cr_state counters;
    int64_t boundary, images;
    double started, cutoff;
    uint8_t has_boundary, has_started, has_cutoff, inherits, replay_complete;
} cr_codex_ledger;
enum { CR_LEDGER_METADATA, CR_LEDGER_TASK, CR_LEDGER_CONTEXT, CR_LEDGER_IMAGES, CR_LEDGER_TOKEN, CR_LEDGER_MALFORMED };
typedef struct {
    cr_observation sample;
    int64_t ordinal, images, high_context_threshold;
    double started;
    uint8_t kind, has_ordinal, has_started, inherits, at_source_start, has_session, loaded_session_matches;
} cr_codex_ledger_record;
enum { CR_LEDGER_NONE, CR_LEDGER_REPLACE_METADATA, CR_LEDGER_MERGE_CONTEXT, CR_LEDGER_APPEND_EVENT, CR_LEDGER_APPEND_EVIDENCE };
typedef struct { cr_usage delta; int32_t action, pricing; uint8_t reload_counters; } cr_codex_ledger_effect;
/* Types are flat by-value projections. Only the caller's exclusive in-out state
   is updated. The host materializes requested strings, evidence and DB events. */
cr_codex_ledger_effect cr_codex_ledger_consume(cr_codex_ledger *state, cr_codex_ledger_record row);
typedef struct {
    int32_t status;
    cr_usage today, week, month, all_time;
} cr_sqlite_period_totals;
/* Borrow a live, exclusive sqlite3_stmt for the whole call. The caller binds
   the SELECT parameters, finalizes it, and owns the transaction. Status 1
   delegates unusual counters to the legacy scan; 2 reports a SQLite error. */
cr_sqlite_period_totals cr_read_apple_periods(void *statement, double today, double week, double month);
#endif
/* Read count initialized, aligned rows in one immutable allocation for this call.
   Valid count is 1..256. Use latest_index=-1 initially. A returned index of
   -2 reports invalid arguments. The host retains the original timestamp offset. */
cr_period_totals cr_aggregate_windows(cr_period_totals totals, cr_period_bounds_ticks bounds,
                                     const cr_period_event_ticks *events, int32_t count, int32_t first_index);
/* Same storage and borrow rules. Start marked at 0 and carry it across batches.
   1 indicates a repair within the current week or month, 2 only earlier repairs.
   Events after through do not affect either state. */
cr_period_totals cr_aggregate_windows_v2(cr_period_totals totals, cr_period_bounds_ticks bounds,
                                        const cr_period_event_ticks *events, int32_t count, int32_t first_index);
/* For chronological observations with both cumulative snapshots present. A
   negative returned input delegates the entire observation to cr_normalize_windows.
   A successful delta has a known write count exactly when both inputs supplied one. */
cr_increment_counts cr_try_token_increment(cr_increment_counts previous,
                                           cr_increment_counts current,
                                           int32_t both_writes_known);
cr_result cr_normalize_apple(cr_state state, cr_observation sample);
cr_result_ticks cr_normalize_windows(cr_state_ticks state, cr_observation_ticks sample);

/* Borrow up to 32768 initialized, aligned daily buckets exclusively. The order
   can change. Pass one calendar scale for all days and both half-open intervals.
   A negative today means the response is invalid. Empty input may be NULL. */
typedef struct { int64_t day, tokens; } cr_profile_bucket;
typedef struct { int64_t as_of, week_start, week_end, month_start, month_end; } cr_profile_bounds;
typedef struct { int64_t today, week, month; } cr_profile_totals;
cr_profile_totals cr_profile_usage_v1(cr_profile_bucket *rows, size_t count, cr_profile_bounds bounds);

/* One zero-initialized ledger per Windows input source. Dates are .NET UTC ticks.
   Boundary kind 0 installs the first session metadata, 1 checks task-start at
   whole seconds, and 2 checks an attachment at full precision. A missing date
   is -1. The return value selects the first metadata or a non-replayed row. */
typedef struct {
    cr_state_ticks counters;
    int64_t boundary, started;
    uint32_t flags;
} cr_windows_ledger;
typedef struct {
    cr_observation_ticks sample;
    cr_usage prior_event;
    int64_t ordinal, threshold;
    int32_t has_ordinal, can_enrich;
} cr_windows_ledger_row;
typedef struct { cr_usage delta; uint32_t flags; } cr_windows_ledger_effect;
int32_t cr_windows_ledger_boundary(cr_windows_ledger *state, uint32_t kind,
    int64_t ordinal, int64_t at, int32_t has_ordinal, int32_t inherits);
/* Result bits: append, enrich prior event, partial, uncounted, repaired,
   standard pricing, high-context pricing. State and input may not alias. */
cr_windows_ledger_effect cr_windows_ledger_token(cr_windows_ledger *state,
    const cr_windows_ledger_row *row);
/* File admission returns -1 for an oversized file, -2 to resume next scan,
   zero for a full event budget, or a positive file capacity. No pointers are retained. */
int32_t cr_windows_scan_capacity(int64_t length, int64_t file_limit, int64_t bytes_read,
    int64_t scan_limit, int32_t remaining_events, int32_t file_events, int32_t deadline_reached);
int32_t cr_windows_scan_can_verify(int64_t prefix, int64_t after, int64_t bytes_read,
    int64_t scan_limit, int32_t same_creation);
/* Decode exactly 64 uppercase hex digits, from 64 UTF-8 bytes or 128 native-endian
   UTF-16 bytes. A zero result leaves the 32-byte output untouched. */
int32_t cr_windows_stored_session_key(const uint8_t *input, size_t length, uint8_t output[32]);
/* The active SQLite provider owns every statement and transaction. Both static
   SQLite identity addresses must match before its module is used. UTF-16 text
   uses aligned uint16_t units borrowed for one call. A NULL pointer with zero
   length denotes SQL NULL. Rows use the native C alignment and kind 0 (link),
   1 (metadata), 2 (attachment) or 3 (repair marker). UTC ticks are measured from 0001-01-01 and
   a negative timestamp denotes SQL NULL. A negative timeout waits indefinitely.
   Report SQLite errors on the owning connection before finalizing statements. */
typedef struct cr_windows_session_writer cr_windows_session_writer;
typedef struct { const uint16_t *units; size_t count; } cr_windows_session_text;
typedef struct {
    int32_t kind;
    cr_windows_session_text id, value;
    int64_t time_ticks, project_ticks_or_count;
} cr_windows_session_row;
cr_windows_session_writer *cr_open_windows_session_writer(const uint8_t *version, const uint8_t *source,
    cr_windows_session_text provider);
int32_t cr_write_windows_session_row(cr_windows_session_writer *writer, void *statement,
    const cr_windows_session_row *row, int64_t timeout_ms);
void cr_close_windows_session_writer(cr_windows_session_writer *writer);
/* Append an already formatted opt-in diagnostic record to the owned log directory. */
#ifdef __APPLE__
int32_t cr_append_diagnostic_line(const char *directory, const uint8_t *line, size_t length);
#endif

#ifdef __cplusplus
}
#endif
#endif
