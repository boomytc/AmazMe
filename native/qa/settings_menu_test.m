// Exercise AppKit menu validation without displaying a window or posting keys.
// xcrun clang -std=c23 -fobjc-arc -Wall -Wextra -Werror -framework AppKit settings_menu_test.m -o "$TMPDIR/settings-menu"
#import "../desktop/app_menu.m"
#include <assert.h>

@interface AMMenuTestApp : NSApplication
@property(nonatomic, strong) NSWindow *testWindow;
@property(nonatomic) BOOL outside;
@end

@implementation AMMenuTestApp
- (NSWindow *)mainWindow { return self.testWindow; }
- (NSWindow *)keyWindow { return self.outside ? nil : self.testWindow; }
@end

int main(void) {
    @autoreleasepool {
        AMMenuTestApp *app = (AMMenuTestApp *)[AMMenuTestApp sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyProhibited];
        app.testWindow = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 300, 200)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:YES];
        NSMenu *bar = [NSMenu new];
        NSMenu *menu = [NSMenu new];
        NSMenuItem *root = [NSMenuItem new];
        [menu addItemWithTitle:@"Quit" action:@selector(terminate:) keyEquivalent:@"q"];
        root.submenu = menu;
        [bar addItem:root];
        app.mainMenu = bar;
        assert(amazme_display_settings(1) == 0);
        assert(amazme_display_settings(1) == 0 && menu.numberOfItems == 3);
        NSMenuItem *item = [menu itemAtIndex:0];
        assert([item.title isEqual:@"设置…"] && [item.keyEquivalent isEqual:@","]);
        assert(item.keyEquivalentModifierMask == NSEventModifierFlagCommand);
        assert([menu itemAtIndex:1].separatorItem);
        CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStatePrivate);
        CGEventRef press = CGEventCreateKeyboardEvent(source, 43, true);
        CGEventSetFlags(press, kCGEventFlagMaskCommand);
        NSEvent *key = [NSEvent eventWithCGEvent:press];
        CFRelease(press);
        CFRelease(source);
        assert([menu performKeyEquivalent:key]);
        assert(amazme_display_settings(1) == 1 && amazme_display_settings(1) == 0);
        [menu performActionForItemAtIndex:0];
        assert(amazme_display_settings(0) == 0);
        assert(![menu performKeyEquivalent:key]);
        assert(amazme_display_settings(1) == 0);
        app.outside = YES;
        assert(![menu performKeyEquivalent:key] && amazme_display_settings(1) == 0);
        app.outside = NO;
        [menu update];
        [menu performActionForItemAtIndex:0];
        assert(amazme_display_settings(1) == 1);
        amazme_display_close_menu();
        amazme_display_close_menu();
        assert(menu.numberOfItems == 1 && [[menu itemAtIndex:0].keyEquivalent isEqual:@"q"]);
    }
}
