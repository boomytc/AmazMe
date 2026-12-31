#import <AppKit/AppKit.h>

// AppKit resolves the menu equivalent with the command layout even when
// the input method emits a full-width punctuation character for typing.
@interface AMSettingsMenu : NSObject <NSMenuItemValidation>
@property(nonatomic, strong) NSMenuItem *item;
@property(nonatomic, strong) NSMenuItem *separator;
@property(nonatomic) BOOL available;
@property(nonatomic) BOOL requested;
@end

@implementation AMSettingsMenu
- (BOOL)validateMenuItem:(NSMenuItem *)item {
    return item == self.item && self.available && NSApp.keyWindow &&
           NSApp.keyWindow == NSApp.mainWindow && !NSApp.keyWindow.attachedSheet;
}
- (void)openSettings:(NSMenuItem *)sender {
    NSEvent *event = NSApp.currentEvent;
    if (event.type == NSEventTypeKeyDown && event.isARepeat) return;
    if ([self validateMenuItem:sender]) self.requested = YES;
}
@end

static AMSettingsMenu *target;

void amazme_display_close_menu(void) {
    if (!NSThread.isMainThread || !target) return;
    @autoreleasepool {
        [target.item.menu removeItem:target.item];
        [target.separator.menu removeItem:target.separator];
        target = nil;
    }
}

uint32_t amazme_display_settings(uint32_t enabled) {
    if (!NSThread.isMainThread) return 0;
    @autoreleasepool {
        NSMenu *bar = NSApp.mainMenu;
        NSMenu *menu = bar.numberOfItems ? [bar itemAtIndex:0].submenu : nil;
        if (target && target.item.menu != menu) amazme_display_close_menu();
        if (!menu) return 0;
        if (!target) {
            target = [AMSettingsMenu new];
            target.item = [menu insertItemWithTitle:@"设置…" action:@selector(openSettings:) keyEquivalent:@"," atIndex:0];
            target.item.keyEquivalentModifierMask = NSEventModifierFlagCommand;
            target.item.target = target;
            target.separator = NSMenuItem.separatorItem;
            [menu insertItem:target.separator atIndex:1];
        }
        target.available = enabled != 0;
        BOOL deliver = target.available && target.requested;
        target.requested = NO;
        return deliver ? 1u : 0u;
    }
}
