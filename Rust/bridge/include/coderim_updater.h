#ifndef CODERIM_UPDATER_H
#define CODERIM_UPDATER_H
#include <stdint.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The bundle / dictionary and its contents are borrowed for this synchronous
   call. The visitor receives an NSString and applies Foundation URL semantics. */
bool cr_updater_allows_bundle(const void *bundle, bool (*validate_feed)(const void *));
bool cr_updater_allows_dictionary(const void *info, bool (*validate_feed)(const void *));

#ifdef __cplusplus
}
#endif
#endif
