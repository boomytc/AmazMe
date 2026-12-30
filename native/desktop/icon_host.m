// Called synchronously by the desktop pump. Copy all borrowed SVG bytes.
#import <AppKit/AppKit.h>

static NSStatusItem *statusItem;
static NSColorPanel *picker;

@interface AMIconTarget : NSObject
@end
@implementation AMIconTarget
- (void)showWorkspace:(id)sender {
    (void)sender;
    [NSApp activate];
    [NSApp.mainWindow makeKeyAndOrderFront:nil];
    [NSApp arrangeInFront:nil];
}
@end

static NSImage *image(const uint8_t *bytes, uint64_t size) {
    if (!bytes || !size || size > 65536) return nil;
    return [[NSImage alloc] initWithData:[NSData dataWithBytes:bytes length:size]];
}

int32_t amazme_icon_apply(const uint8_t *bytes, uint64_t length, const uint8_t *menu, uint64_t menuLength) {
    if (!NSThread.isMainThread || !NSApp) return 0;
    @autoreleasepool {
        NSImage *dock = image(bytes, length);
        NSImage *symbol = image(menu, menuLength);
        if (!dock.valid || (menuLength && !symbol.valid)) return 0;
        NSApp.applicationIconImage = dock;
        if (menuLength) {
            if (!statusItem) {
                static AMIconTarget *target;
                target = [AMIconTarget new];
                statusItem = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
                statusItem.button.target = target;
                statusItem.button.action = @selector(showWorkspace:);
                statusItem.button.toolTip = @"AmazMe";
            }
            symbol.template = YES;
            statusItem.button.image = symbol;
        } else if (statusItem) {
            [NSStatusBar.systemStatusBar removeStatusItem:statusItem];
            statusItem = nil;
        }
        return 1;
    }
}

// -1 closed, -2 unchanged. Keep AppKit objects inside the main-thread ABI.
int32_t amazme_icon_color(int32_t command, uint32_t rgb) {
    if (!NSThread.isMainThread) return -1;
    @autoreleasepool {
        if (command == 2) {
            [picker orderOut:nil];
            picker = nil;
            return -1;
        }
        if (command == 1) {
            picker = NSColorPanel.sharedColorPanel;
            picker.showsAlpha = NO;
            picker.continuous = YES;
            picker.color = [NSColor colorWithSRGBRed:(rgb >> 16 & 255)/255.0
                green:(rgb >> 8 & 255)/255.0 blue:(rgb & 255)/255.0 alpha:1];
            [picker orderFront:nil];
        }
        if (!picker.visible) { picker = nil; return -1; }
        NSColor *c = [picker.color colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
        if (!c) return -2;
        int32_t value = (lround(MIN(1, MAX(0, c.redComponent))*255) << 16) |
                        (lround(MIN(1, MAX(0, c.greenComponent))*255) << 8) |
                         lround(MIN(1, MAX(0, c.blueComponent))*255);
        return value == (int32_t)rgb ? -2 : value;
    }
}
