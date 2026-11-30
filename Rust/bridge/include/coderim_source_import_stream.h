#ifndef CODERIM_SOURCE_IMPORT_STREAM_H
#define CODERIM_SOURCE_IMPORT_STREAM_H
#include <stddef.h>
#include <stdint.h>

typedef struct cr_source_stream cr_source_stream;
typedef struct {
    int32_t kind;
    uint8_t skipping, oversized, evidence;
    int64_t position, committed;
    const uint8_t *row;
    size_t row_length;
    const uint8_t *hash;
    size_t hash_length;
} cr_source_step;

/* The exclusive handle owns its read buffer. The caller keeps fd open and at
   the starting offset. Drain each read through END before reading again. */
cr_source_stream *cr_open_source_stream(int64_t offset, int64_t budget, size_t maximum_line,
                                        uint8_t codex, uint8_t skipping);
void cr_close_source_stream(cr_source_stream *stream);
/* Positive byte count, 0 at EOF, -1 on error, -2 at a byte or elapsed-time limit. */
int32_t cr_read_source_stream(cr_source_stream *stream, int32_t fd, uint8_t expired);
/* kind 1 = row, 2 = commit, 3 = end of chunk, 0 = invalid call.
   Borrowed row and hash bytes expire on the next call on this handle. */
cr_source_step cr_next_source_step(cr_source_stream *stream, size_t pending_events);
#if defined(__APPLE__)
#include <sys/stat.h>
/* Darwin collector. The caller borrows its original fd and stat, then owns the
   unlinked read-only result. A negative result requests strict live reading. */
int32_t cr_capture_source_snapshot(int32_t fd, const struct stat *expected, const char *temporary_directory);
uint8_t cr_source_snapshot_accepts(const struct stat *saved, const struct stat *current);
#endif
#endif
