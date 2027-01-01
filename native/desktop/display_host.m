#import <AppKit/AppKit.h>

// Both observers and the desktop pump run on the main thread.
static id observer;
static uint32_t flags;

static void readDisplayOptions(void) {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    // BloodlineUI pins its window to the selected theme. The app still
    // inherits macOS appearance, including the high-contrast variants.
    NSAppearanceName tone = [NSApp.effectiveAppearance bestMatchFromAppearancesWithNames:
        @[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
    flags = (workspace.accessibilityDisplayShouldReduceMotion ? 1u : 0u)
          | (workspace.accessibilityDisplayShouldReduceTransparency ? 2u : 0u)
          | ([tone isEqualToString:NSAppearanceNameDarkAqua] ? 4u : 0u)
          | (workspace.accessibilityDisplayShouldIncreaseContrast ? 8u : 0u);
}

@interface AMAppearanceObserver : NSObject
@end

@implementation AMAppearanceObserver
- (void)observeValueForKeyPath:(NSString *)key ofObject:(id)object
                        change:(NSDictionary *)change context:(void *)context {
    if (context == &flags) readDisplayOptions();
    else [super observeValueForKeyPath:key ofObject:object change:change context:context];
}
@end

static AMAppearanceObserver *appearanceObserver;

uint32_t amazme_display_flags(void) {
    if (!NSThread.isMainThread) return 0;
    if (!observer) {
        @autoreleasepool {
            observer = [NSWorkspace.sharedWorkspace.notificationCenter
                addObserverForName:NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification
                object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *notification) {
                    (void)notification;
                    readDisplayOptions();
                }];
            appearanceObserver = [AMAppearanceObserver new];
            [NSApplication.sharedApplication addObserver:appearanceObserver forKeyPath:@"effectiveAppearance"
                options:NSKeyValueObservingOptionInitial context:&flags];
        }
    }
    return flags;
}

void amazme_display_close(void) {
    if (!NSThread.isMainThread || !observer) return;
    @autoreleasepool {
        [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:observer];
        observer = nil;
        [NSApp removeObserver:appearanceObserver forKeyPath:@"effectiveAppearance" context:&flags];
        appearanceObserver = nil;
    }
}
