// Offline macOS test. Compile with clang -std=c23 -fobjc-arc -framework AppKit.
// The window never orders front. NSPasteboardItems are held entirely in memory.
#import "../desktop/image_drop.m"
#include <assert.h>

@interface TestWindow : NSWindow
@end
@implementation TestWindow
- (BOOL)isVisible { return YES; }
@end

@interface Original : NSObject <NSWindowDelegate>
@property(nonatomic) unsigned events;
@end
@implementation Original
- (BOOL)windowShouldClose:(NSWindow *)window { (void)window; _events++; return NO; }
- (void)windowDidResize:(NSNotification *)note { (void)note; _events++; }
- (void)windowDidChangeBackingProperties:(NSNotification *)note { (void)note; _events++; }
@end

@interface TestDrag : NSObject
@property(nonatomic, weak) NSWindow *draggingDestinationWindow;
@property(nonatomic, weak) id draggingSource;
@property(nonatomic) NSPoint draggingLocation;
@property(nonatomic) NSDragOperation draggingSourceOperationMask;
@property(nonatomic) NSInteger draggingSequenceNumber;
@property(nonatomic) NSInteger changeCount;
@property(nonatomic, copy) NSArray<NSPasteboardItem *> *pasteboardItems;
@end
@implementation TestDrag
- (id)draggingPasteboard { return self; }
@end

static NSWindow *mainWindow;
static unsigned ticks;
void *blood_mac_nswindow(uint64_t host) { return host == 42 ? (__bridge void *)mainWindow : NULL; }
uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b) {
    assert(host == 42 && kind == 1 && !mods && !a && !b);
    return ++ticks;
}

static uint64_t pollDrop(bool reset, uint64_t slots) {
    const char types[] = "png,jpg,jpeg,gif,webp";
    return amazme_drop_poll(42, reset, slots, 100, 400, 300, 80, (const uint8_t *)types, sizeof(types) - 1);
}

static NSPasteboardItem *item(NSString *raw) {
    NSPasteboardItem *it = [NSPasteboardItem new];
    assert([it setString:raw forType:NSPasteboardTypeFileURL]);
    return it;
}

static void test(NSURL *folder) {
    mainWindow = [[TestWindow alloc] initWithContentRect:NSMakeRect(0, 0, 600, 520)
        styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:YES];
    Original *original = [Original new];
    mainWindow.delegate = original;
    NSView *content = mainWindow.contentView;
    NSResponder *first = mainWindow.firstResponder;
    assert(!pollDrop(true, 12));
    assert(mainWindow.contentView == content && first == mainWindow.firstResponder);
    unsigned n = original.events;
    assert(![mainWindow.delegate windowShouldClose:mainWindow]);
    [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidChangeBackingPropertiesNotification object:mainWindow];
    [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidResizeNotification object:mainWindow];
    assert(original.events == n + 3);

    NSURL *file = [folder URLByAppendingPathComponent:@"草 稿 #1.PNG"];
    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:2 pixelsHigh:3
        bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace
        bytesPerRow:8 bitsPerPixel:32];
    memset(bitmap.bitmapData, 255, 24);
    assert([[bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToURL:file atomically:YES]);
    NSPasteboardItem *png = item(file.absoluteString);
    TestDrag *d = [TestDrag new];
    id<NSDraggingInfo> drag = (id)d;
    id<NSDraggingDestination> target = (id)mainWindow;
    d.draggingDestinationWindow = mainWindow;
    d.draggingSourceOperationMask = NSDragOperationCopy;
    d.draggingLocation = NSMakePoint(220, 80);
    d.draggingSequenceNumber = 1;
    d.pasteboardItems = @[png];
    assert([target draggingEntered:drag] == NSDragOperationCopy && pollDrop(false, 12) == 1);
    assert([target prepareForDragOperation:drag] && [target performDragOperation:drag]);
    uint64_t length = pollDrop(false, 12);
    assert(length > 1 && length < 4096 && ticks == 2);
    uint8_t bytes[4096];
    assert(!amazme_drop_take(7, bytes, length) && !amazme_drop_take(42, bytes, length - 1));
    assert(amazme_drop_take(42, bytes, length) == length && !amazme_drop_take(42, bytes, length));
    NSArray *paths = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:length] options:0 error:nil];
    assert([paths isEqualToArray:@[file.path]] && !pollDrop(false, 12));
    assert(![target performDragOperation:drag]);

    // The window can receive a drag over its sidebar. Only the composer is a target.
    d.draggingLocation = NSMakePoint(20, 400);
    assert(![target draggingEntered:drag] && !pollDrop(false, 12));
    d.draggingLocation = NSMakePoint(120, 100);
    assert([target draggingUpdated:drag] == NSDragOperationCopy);
    [target draggingExited:drag];
    assert(!pollDrop(false, 12) && ![target performDragOperation:drag]);
    assert([target draggingEntered:drag] && !pollDrop(true, 12));
    assert(![target draggingUpdated:drag] && ![target performDragOperation:drag]);
    assert([target draggingEntered:drag] && [target performDragOperation:drag]);
    assert(!pollDrop(false, 0) && !pollDrop(false, 12));
    d.draggingSourceOperationMask = NSDragOperationMove;
    assert(![target draggingEntered:drag]);
    d.draggingSourceOperationMask = NSDragOperationCopy;
    d.draggingSource = content;
    assert(![target draggingEntered:drag]);
    d.draggingSource = nil;
    NSWindow *otherWindow = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 600, 520)
        styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:YES];
    d.draggingDestinationWindow = otherWindow;
    assert(![target draggingEntered:drag]);
    d.draggingDestinationWindow = mainWindow;
    assert([target draggingEntered:drag]);
    d.changeCount++;
    assert(![target performDragOperation:drag]);
    assert([target draggingEntered:drag]);
    d.draggingSequenceNumber++;
    assert(![target performDragOperation:drag]);

    // Never coerce a mixed pasteboard to the subset we know how to read.
    NSPasteboardItem *link = [NSPasteboardItem new];
    [link setString:@"https://example.invalid/a.png" forType:NSPasteboardTypeURL];
    NSPasteboardItem *page = item(file.absoluteString);
    [page setString:@"https://example.invalid/a.png" forType:NSPasteboardTypeURL];
    for (NSPasteboardItem *bad in @[link, page, item(@"file://example.invalid/a.png"), item(@"file:////files/a.jpg"),
            item(@"file:///sample.txt"), item(@"file:///tmp/a%00.png"), item(@"file:///tmp/a.png?query")]) {
        d.pasteboardItems = @[png, bad];
        assert(![target draggingEntered:drag] && ![target performDragOperation:drag] && !pollDrop(false, 12));
    }
    NSURL *other = [folder URLByAppendingPathComponent:@"other.png"];
    d.pasteboardItems = @[png, item(other.absoluteString)];
    assert(!pollDrop(false, 1) && ![target draggingEntered:drag]);
    assert(!pollDrop(false, 2) && [target draggingEntered:drag] && ![target performDragOperation:drag]);
    assert([NSFileManager.defaultManager createSymbolicLinkAtURL:other withDestinationURL:file error:nil]);
    assert([target draggingEntered:drag] && ![target performDragOperation:drag] && !pollDrop(false, 2));
    assert([NSFileManager.defaultManager removeItemAtURL:other error:nil]);
    assert([NSFileManager.defaultManager copyItemAtURL:file toURL:other error:nil]);
    assert([target draggingEntered:drag] && [target performDragOperation:drag]);
    length = pollDrop(false, 2);
    assert(length > 1 && length < sizeof(bytes) && amazme_drop_take(42, bytes, length) == length);
    paths = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:length] options:0 error:nil];
    assert(([paths isEqualToArray:@[file.path, other.path]]));
    amazme_drop_close();
    assert(mainWindow.delegate == original);
    assert(!pollDrop(true, 12));
    Original *replacement = [Original new];
    mainWindow.delegate = replacement;
    assert(!pollDrop(false, 12));
    amazme_drop_close();
    assert(mainWindow.delegate == replacement);
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSURL *dir = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString]];
        assert([NSFileManager.defaultManager createDirectoryAtURL:dir withIntermediateDirectories:NO attributes:nil error:nil]);
        @try { test(dir); }
        @finally { [NSFileManager.defaultManager removeItemAtURL:dir error:nil]; }
        puts("ok: AppKit workspace image drop");
    }
}
