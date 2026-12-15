#ifndef CODERIM_TRANSCRIPT_H
#define CODERIM_TRANSCRIPT_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Query the size and modification date of the resolved transcript without following
   its last component. Result: regular file 1, unavailable 0, delegate other types -1. */
typedef struct { uint64_t size; double modified; bool unchanged; } CRClaudeTranscriptStamp;
int8_t cr_claude_transcript_stamp(const char *path, uint64_t previous_size, double previous_modified,
                                 CRClaudeTranscriptStamp *stamp);

/* Nonempty and empty borrowed strings use an offset into the input, absent strings use SIZE_MAX. */
enum { CR_CLAUDE_TAIL_EVENT = 1, CR_CLAUDE_TAIL_MODEL = 2, CR_CLAUDE_TAIL_QUEUE = 4 };
typedef struct { size_t offset, count; } CRClaudeNotchText;
/* Session registry projection: 0 requests the Foundation decoder, 1 rejects the
   record, 2 writes the result. Dates are Unix seconds, NaN means absent. */
typedef struct {
    CRClaudeNotchText cwd, sessionID, name, waitingFor;
    double startedAt, updatedAt;
    int32_t pid;
    uint8_t state, surface;
} CRClaudeRegistryRecord;
uint8_t cr_claude_registry_record(const uint8_t *data, size_t length, CRClaudeRegistryRecord *result);

typedef uint8_t (*CRClaudeNotchFallback)(void *context, uint8_t wanted, size_t start, size_t length);
typedef void (*CRClaudeNotchAccept)(void *context, uint8_t turn, CRClaudeNotchText timestamp,
                                   CRClaudeNotchText model, bool fast);
typedef void (*CRClaudeNotchEnqueue)(void *context, double referenceDate);
void cr_claude_notch_tail(const uint8_t *data, size_t length, uint8_t fields, void *context,
                         CRClaudeNotchFallback fallback, CRClaudeNotchAccept accept, CRClaudeNotchEnqueue enqueue);

/* Per-session child lifecycle. Begin/observe/end visit one Foundation directory listing.
   A null canonical key reuses the raw filename. Phase hooks are synchronous.
   Metadata kind 0 requests Foundation JSON (result 0 invalid, 1 finished, 2 active).
   Kind 1 delivers an active UTF-8 title. Observe returns log Unix seconds or NaN. */
typedef struct CRClaudeChildren CRClaudeChildren;
CRClaudeChildren *cr_claude_children_new(void);
void cr_claude_children_begin(CRClaudeChildren *, const uint8_t *, size_t);
double cr_claude_children_observe(CRClaudeChildren *, const uint8_t *, size_t, const uint8_t *, size_t,
                                 double, void *, void (*)(void *, uint8_t),
                                 uint8_t (*)(void *, uint8_t, const uint8_t *, size_t));
void cr_claude_children_end(CRClaudeChildren *);
void cr_claude_children_free(CRClaudeChildren *);

/* Synchronous display-title read. The resolver uses the supplied writer only
   while resolving its borrowed complete JSONL record. Neither pointer escapes.
   A NULL canonical path uses the filename itself as the cache key. */
typedef void (*CRAttachmentTitleText)(void *, const uint8_t *, size_t);
typedef void (*CRAttachmentTitleResolver)(const uint8_t *, size_t, void *, CRAttachmentTitleText);
void cr_codex_attachment_title(const char *filename, const char *canonical_path, void *context,
                               bool (*cancelled)(void), CRAttachmentTitleResolver resolve,
                               CRAttachmentTitleText output);

/* Incremental title scan. Input carry belongs to the host. Outputs borrow
   bytes synchronously: kind 0 is a Foundation-specific title record, 1 and
   2 are custom and generated UTF-8 titles, 3 replaces the partial line, and 4 appends to the existing partial line.
   Offset and partial state advance only for successfully consumed chunks. */
typedef struct { uint64_t readOffset; bool discarding; } CRClaudeTitleCursor;
typedef void (*CRClaudeTitleField)(void *, uint8_t, const uint8_t *, size_t);
void cr_claude_title_read(int32_t fd, uint64_t end, CRClaudeTitleCursor *state,
                         const uint8_t *carry, size_t count, void *context,
                         bool (*cancelled)(void), CRClaudeTitleField field);

/* Parallel tool calls share a timestamp. The original order is preserved.
   The fallback borrows one record synchronously. Read returns 1 for a replacement
   snapshot (NULL means empty), 0 to keep the old one. The offset can advance in
   either case when complete rows were consumed. */
typedef struct { double date; size_t count; } CRClaudeToolRun;
typedef struct CRClaudeToolHistory CRClaudeToolHistory;
typedef CRClaudeToolRun (*CRClaudeToolFallback)(const uint8_t *, size_t);
typedef void (*CRClaudeToolEmit)(void *, CRClaudeToolRun);
void cr_claude_tool_runs(const uint8_t *, size_t, void *, CRClaudeToolFallback, CRClaudeToolEmit);
int32_t cr_claude_tool_history_read(int32_t fd, uint64_t *offset, uint64_t observed_size,
    const CRClaudeToolHistory *, CRClaudeToolFallback, double (*cutoff)(void), CRClaudeToolHistory **);
void cr_claude_tool_history_visit(const CRClaudeToolHistory *, void *, CRClaudeToolEmit);
size_t cr_claude_tool_history_count(const CRClaudeToolHistory *, double since);
void cr_claude_tool_history_free(CRClaudeToolHistory *);

/* Per-file Usage settings message attribution. Copies own independent state.
   Pointers and callbacks are borrowed for the duration of consume or finish. */
typedef struct CRClaudeActivityFile CRClaudeActivityFile;
typedef void (*CRClaudeActivityEmit)(void *, uint8_t, double, const uint8_t *, size_t, int64_t);
CRClaudeActivityFile *cr_claude_activity_file_new(void);
CRClaudeActivityFile *cr_claude_activity_file_copy(const CRClaudeActivityFile *);
void cr_claude_activity_file_free(CRClaudeActivityFile *);
void cr_claude_activity_file_consume(CRClaudeActivityFile *, const uint8_t *, size_t, void *,
    double (*day)(void *, const uint8_t *, size_t), void (*tools)(void *, double), CRClaudeActivityEmit,
    bool (*validModel)(const uint8_t *, size_t), bool (*equal)(const uint8_t *, size_t, const uint8_t *, size_t));
void cr_claude_activity_file_finish(CRClaudeActivityFile *, void *, CRClaudeActivityEmit);

enum { CR_TRANSCRIPT_EMIT = 0, CR_TRANSCRIPT_SKIP, CR_TRANSCRIPT_CARRY, CR_TRANSCRIPT_DISCARD };
typedef struct {
    size_t end;       /* relative, excludes a terminating LF */
    uint32_t action;
} CRTranscriptSpan;

size_t cr_transcript_plan(const uint8_t *bytes, size_t length, size_t carried,
                          bool discarding, size_t limit, CRTranscriptSpan *output, size_t capacity);
typedef bool (*CRTranscriptCancelled)(void);
typedef void (*CRTranscriptLine)(void *context, const uint8_t *bytes, size_t length);
/* The caller lends a regular file descriptor and a packed buffer of nonempty UTF-8
   markers for the synchronous call. Only complete matching records are delivered.
   A negative result declines before callbacks. 0 = finished, 1 = cancelled,
   2 = I/O error or EOF before the initial bounded range was read. */
int32_t cr_transcript_match_file(int32_t fd, uint64_t end, size_t line_limit,
                                 const uint8_t *markers, size_t bytes, const size_t *lengths, size_t count,
                                 void *context, CRTranscriptCancelled cancelled, CRTranscriptLine visit);
typedef struct {
    uint64_t completed_offset, boundary_start, boundary_end;
} CRTurnScan;
typedef struct {
    double since;
    uint8_t kind; // 0 absent, 1 running, 2 ended
} CRTurnEvent;
typedef struct {
    uint64_t device, inode, size;
    double modified;
} CRTurnMetadata;
// Zero initialize on first use. Ordinary copies have independent traversal state.
typedef struct {
    uint64_t device, inode, size, offset, boundary_start, boundary_end;
    double modified;
    CRTurnEvent event;
    uint8_t valid, prefix[256], anchor[256];
} CRTurnCursor;
typedef bool (*CRTurnEventDecoder)(void *context, const uint8_t *record, size_t length, CRTurnEvent *out);
// Borrows the open descriptor. Decoding must be deterministic for the life of
// this cursor. Failed reads leave cursor and result untouched.
bool cr_turn_cursor_read(CRTurnCursor *cursor, int32_t fd, CRTurnMetadata metadata,
                         size_t record_limit, void *context, CRTurnEventDecoder decode, CRTurnEvent *out);
/* Poll eligibility observes the link itself, separately from open. The open
   returns a new read descriptor, -1 on failure or -2 for Foundation file kinds.
   Its metadata and cursor date use seconds since 2001-01-01. */
bool cr_turn_recent_rollout(const char *path, double now);
int32_t cr_open_turn_rollout(const char *path, CRTurnMetadata *out);
bool cr_observe_turn_cursor(CRTurnCursor *cursor, int32_t fd, CRTurnMetadata metadata,
                            size_t record_limit, void *context, CRTurnEventDecoder decode,
                            bool filter_ended, double now, CRTurnEvent *out);
typedef bool (*CRTurnDecoder)(void *context, const uint8_t *record, size_t length);
// Returns false on a short read or I/O error. UINT64_MAX marks absent offsets.
bool cr_turn_scan(int32_t fd, uint64_t lower, uint64_t end, bool include_first,
                  size_t record_limit, void *context, CRTurnDecoder decode, CRTurnScan *output);
// Negative starts mean absent (-1) or delegate to Foundation (-2). Otherwise
// both offsets are within the caller's immutable Data bytes and end is exclusive.
typedef struct { intptr_t start; size_t end; } CRActivityField;
CRActivityField cr_activity_field(const uint8_t *data, size_t length, const uint8_t *marker,
                                  size_t marker_length, size_t from, bool quoted);
/* Kinds, in decreasing precedence: 5 session metadata, 4 settings, 3 turn,
   2 tool, 1 user message, 0 ignored. Offsets borrow the input for this call. */
typedef struct { uint8_t kind; CRActivityField stamp, primary, secondary; } CRCodexActivityRecord;
CRCodexActivityRecord cr_codex_activity_record(const uint8_t *data, size_t length);
/* UTF-8 text is borrowed only until the synchronous callback returns. On false
   no callbacks occurred and the caller can decode the complete row with Foundation. */
typedef struct { const uint8_t *data; size_t count; } CRActivityToolText;
typedef struct CRCodexActivitySession CRCodexActivitySession;
CRCodexActivitySession *cr_codex_activity_session_new(void);
CRCodexActivitySession *cr_codex_activity_session_copy(const CRCodexActivitySession *session);
void cr_codex_activity_session_free(CRCodexActivitySession *session);
enum { CR_ACTIVITY_RAW, CR_ACTIVITY_TOOL_NAME, CR_ACTIVITY_EFFORT_NAME, CR_ACTIVITY_SPEED_NAME };
enum { CR_ACTIVITY_MESSAGE_PREFIX, CR_ACTIVITY_BACKSLASH };
/* Within the name callback only, copy an alternate canonical spelling to the
   reducer. The reducer drops spellings as soon as counting no longer needs them. */
void cr_codex_activity_label_spelling(void *slot, const uint8_t *bytes, size_t length);
typedef double (*CRActivityDay)(void *context, const uint8_t *stamp, size_t length);
typedef size_t (*CRActivityName)(void *context, uint8_t transform, const uint8_t *raw, size_t length, void *slot);
typedef bool (*CRActivityTextTest)(uint8_t test, const uint8_t *raw, size_t length);
/* Callbacks see borrowed bytes only during the call. The day uses the caller's
   calendar. Names supply Swift canonical equality and the spelling to display. */
void cr_codex_activity_session_consume(CRCodexActivitySession *session, const uint8_t *bytes, size_t length,
                                      void *context, CRActivityDay day, CRActivityName name, CRActivityTextTest test);
/* Borrow the open file and exclusive session synchronously. Required callbacks
   cannot access the session. Same results as cr_transcript_match_file. Only a
   negative result allows restarting with the per-line reader. */
int32_t cr_codex_activity_session_read(CRCodexActivitySession *session, int32_t fd, uint64_t end, size_t line_limit,
                                      void *context, CRTranscriptCancelled cancelled, CRActivityDay day,
                                      CRActivityName name, CRActivityTextTest test);
/* ID borrows from the immutable session until its next mutation or release. */
CRActivityToolText cr_codex_activity_session_id(const CRCodexActivitySession *session);
enum { CR_ACTIVITY_MESSAGES, CR_ACTIVITY_TOOLS, CR_ACTIVITY_SKILLS,
       CR_ACTIVITY_MODELS, CR_ACTIVITY_EFFORTS, CR_ACTIVITY_SPEEDS };
typedef void (*CRActivityCount)(void *context, uint8_t kind, double day, size_t identity, CRActivityToolText spelling, int64_t count);
void cr_codex_activity_session_counts(const CRCodexActivitySession *session, void *context, CRActivityCount visit);
typedef void (*CRActivityTool)(void *context, CRActivityToolText name, CRActivityToolText id, CRActivityToolText skill);
bool cr_claude_activity_tools(const uint8_t *input, size_t length, void *context, CRActivityTool accept);
/* True when a bounded local Codex log row contains the accounting, metadata or image
   markers considered by the released importer. The decoder still validates the row. */
bool cr_codex_import_candidate(const uint8_t *data, size_t length);
/* A nonempty candidate is always the last completed row in this run. Consumed
   includes its terminating LF. A partial final row never advances the ledger. */
typedef struct { size_t consumed, lines, candidate_length; } CRCodexImportRun;
CRCodexImportRun cr_codex_import_run(const uint8_t *bytes, size_t length,
                                     size_t carried, size_t max_lines);
// Returns seconds since 2001 or NaN to delegate to the original Foundation parser.
// The formatter used by macOS transcript display has millisecond precision.
double cr_log_reference_date(const char *text, size_t length, bool milliseconds);
#endif
