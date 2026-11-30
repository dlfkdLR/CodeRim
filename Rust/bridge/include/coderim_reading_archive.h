#ifndef CODERIM_READING_ARCHIVE_H
#define CODERIM_READING_ARCHIVE_H
#include <stddef.h>
#include <stdint.h>

// One writer per store. The caller serializes access and supplies Foundation-encoded JSON entries.
typedef struct cr_reading_archive cr_reading_archive;
cr_reading_archive *cr_reading_archive_new(void);
void cr_reading_archive_free(cr_reading_archive *archive);
// A zero-length entry removes the key. Non-ASCII keys use the host's Unicode sort.
uint8_t cr_reading_archive_edit(cr_reading_archive *archive, const uint8_t *key, size_t key_len,
                                const uint8_t *entry, size_t entry_len);
// The returned bytes are borrowed until the writer is edited, read again, or freed.
const uint8_t *cr_reading_archive_bytes(cr_reading_archive *archive, size_t *length);

/* Strings and windows are borrowed only during this synchronous callback. A null
   string means absent; non-null with length zero is an explicitly empty string.
   Optional floating values use NaN for absence (JSON numbers are finite). */
typedef struct { const uint8_t *bytes; size_t count; } cr_archive_string;
typedef struct {
    cr_archive_string id, group, label, display_value;
    double fraction, resets_at, duration;
    int64_t remaining, used;
    uint8_t has_remaining, has_used;
} cr_archive_window;
typedef struct {
    cr_archive_string id, name, glyph, fidelity, headline, owner;
    double fetched_at;
    const cr_archive_window *windows;
    size_t count;
} cr_archived_reading;
typedef uint8_t (*cr_archive_restore_row)(void *, const cr_archived_reading *);
/* The caller discards any delivered rows on failure and can use its Codable reader. */
uint8_t cr_restore_reading_archive(const uint8_t *data, size_t count, void *context,
                                   cr_archive_restore_row receive);

#endif
