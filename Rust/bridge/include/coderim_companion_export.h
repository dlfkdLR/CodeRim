#ifndef CODERIM_COMPANION_EXPORT_H
#define CODERIM_COMPANION_EXPORT_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Destination is a NUL-terminated file-system path. Returns zero or a Darwin errno.
int32_t cr_publish_companion_file(const char *destination, const uint8_t *bytes, size_t length);
typedef struct cr_companion_queue cr_companion_queue;
typedef struct cr_companion_encoding cr_companion_encoding;
typedef void (*CRCompanionRelease)(void *);
cr_companion_queue *cr_companion_queue_new(CRCompanionRelease release);
void cr_companion_queue_free(cr_companion_queue *queue);
/* Submit transfers one retained value. True starts the sole serial consumer.
   Pop transfers the newest submission to that consumer or ends the drain. */
bool cr_companion_queue_submit(const cr_companion_queue *queue, void *submission);
void *cr_companion_queue_pop(const cr_companion_queue *queue);
cr_companion_encoding *cr_companion_encoding_new(CRCompanionRelease release);
/* Both writers may borrow this immutable encoded result until the publication ends. */
void *cr_companion_encode_once(const cr_companion_encoding *cache, void *context, void *(*encode)(void *));
void cr_companion_encoding_free(cr_companion_encoding *cache);
#endif
