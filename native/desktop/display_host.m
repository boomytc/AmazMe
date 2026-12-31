#import <AppKit/AppKit.h>

// The desktop pump and the workspace observer both run on the main thread.
static id observer;
static uint32_t flags;

static void readDisplayOptions(void) {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    flags = (workspace.accessibilityDisplayShouldReduceMotion ? 1u : 0u)
          | (workspace.accessibilityDisplayShouldReduceTransparency ? 2u : 0u);
}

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
            readDisplayOptions();
        }
    }
    return flags;
}

void amazme_display_close(void) {
    if (!NSThread.isMainThread || !observer) return;
    @autoreleasepool {
        [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:observer];
        observer = nil;
    }
}
