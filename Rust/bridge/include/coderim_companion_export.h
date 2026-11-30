#ifndef CODERIM_COMPANION_EXPORT_H
#define CODERIM_COMPANION_EXPORT_H
#include <stddef.h>
#include <stdint.h>

// Destination is a NUL-terminated file-system path. Returns zero or a Darwin errno.
int32_t cr_publish_companion_file(const char *destination, const uint8_t *bytes, size_t length);
// Each row contains one JSON number and one reference-date timestamp. The host
// supplies zero for absent optional fields. Outlying dates use the platform encoder.
typedef struct { double number, reference_date; } CRCompanionPublicationValue;
enum { CR_COMPANION_CHECK_ENCODER, CR_COMPANION_ENCODABLE, CR_COMPANION_INVALID_NUMBER };
uint8_t cr_companion_publication_values(const CRCompanionPublicationValue *values, size_t count);
#endif
