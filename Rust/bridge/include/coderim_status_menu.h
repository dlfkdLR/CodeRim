#ifndef CODERIM_STATUS_MENU_H
#define CODERIM_STATUS_MENU_H
#import <AppKit/NSMenu.h>
#include <stdbool.h>
NS_ASSUME_NONNULL_BEGIN

/// Update the caller's menu on the main thread. The target must outlive its items' weak action targets.
void cr_status_menu_update(NSMenu *menu, id target, SEL usage, SEL toggle,
                           SEL settings, SEL updates, SEL quit,
                           bool (*notch_visible)(id target),
                           bool (*updates_available)(id target));

NS_ASSUME_NONNULL_END
#endif
