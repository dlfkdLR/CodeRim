#ifndef CODERIM_STATUS_MENU_H
#define CODERIM_STATUS_MENU_H
#import <AppKit/NSMenu.h>
#include <stdbool.h>
NS_ASSUME_NONNULL_BEGIN

/// These synchronous AppKit operations require the main thread. The caller
/// owns the created menu. The target outlives its items' weak action targets.
NSMenu *cr_status_menu_create(void) NS_RETURNS_RETAINED;
void cr_status_menu_update(NSMenu *menu, id target, SEL usage, SEL toggle,
                           SEL settings, SEL updates, SEL quit,
                           bool (*notch_visible)(id target),
                           bool (*updates_available)(id target));

NS_ASSUME_NONNULL_END
#endif
