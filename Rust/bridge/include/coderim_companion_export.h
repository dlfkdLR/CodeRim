#ifndef CODERIM_COMPANION_EXPORT_H
#define CODERIM_COMPANION_EXPORT_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Destination is a NUL-terminated file-system path. Returns zero or a Darwin errno.
int32_t cr_publish_companion_file(const char *destination, const uint8_t *bytes, size_t length);
// Each row contains one JSON number and one reference-date timestamp. The host
// supplies zero for absent optional fields. Outlying dates use the platform encoder.
typedef struct { double number, reference_date; } CRCompanionPublicationValue;
enum { CR_COMPANION_CHECK_ENCODER, CR_COMPANION_ENCODABLE, CR_COMPANION_INVALID_NUMBER };
uint8_t cr_companion_publication_values(const CRCompanionPublicationValue *values, size_t count);
typedef struct cr_companion_queue cr_companion_queue;
typedef struct cr_companion_encoding cr_companion_encoding;
typedef struct { void *submission; void *last_success; } CRCompanionWork;
typedef void (*CRCompanionRelease)(void *);
cr_companion_queue *cr_companion_queue_new(CRCompanionRelease release);
void cr_companion_queue_free(cr_companion_queue *queue);
/* Submit transfers one retained value. True starts the sole serial consumer.
   Take transfers the selected submission and borrows the last successful model.
   Only the consumer commits a retained model after a successful destination write. */
bool cr_companion_queue_submit(const cr_companion_queue *queue, void *submission);
CRCompanionWork cr_companion_queue_take(const cr_companion_queue *queue);
void cr_companion_queue_commit(const cr_companion_queue *queue, void *model);
cr_companion_encoding *cr_companion_encoding_new(CRCompanionRelease release);
/* Both writers may borrow this immutable encoded result until the publication ends. */
void *cr_companion_encode_once(const cr_companion_encoding *cache, void *context, void *(*encode)(void *));
void cr_companion_encoding_free(cr_companion_encoding *cache);
#endif
