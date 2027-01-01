// AppKit drag destination for the single Blood workspace window. All state and
// callbacks stay on its main thread. No borrowed buffers survive a call.
#import <AppKit/AppKit.h>
#include <sys/stat.h>

// Public WindowHost C ABI, ui/mac/ui_abi.h and ui/ui_host_abi_gen.h.
extern void *blood_mac_nswindow(uint64_t host);
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

@interface AMImageDrop : NSObject <NSWindowDelegate, NSDraggingDestination>
@property(nonatomic, weak) NSWindow *window;
@property(nonatomic, strong) id<NSWindowDelegate> original;
@property(nonatomic) uint64_t host;
@property(nonatomic) NSRect target;
@property(nonatomic) NSUInteger capacity;
@property(nonatomic, copy) NSArray<NSString *> *extensions;
@property(nonatomic) NSInteger sequence;
@property(nonatomic) NSInteger change;
@property(nonatomic, copy) NSArray<NSString *> *paths;
@property(nonatomic, copy) NSData *ready;
@property(nonatomic) BOOL hovering;
@end

@implementation AMImageDrop
// NSWindow forwards registered drag operations to its delegate. Leave the
// content view, responder chain and all existing delegate callbacks intact.
- (BOOL)respondsToSelector:(SEL)sel {
    return [super respondsToSelector:sel] || [_original respondsToSelector:sel];
}
- (id)forwardingTargetForSelector:(SEL)sel {
    return [_original respondsToSelector:sel] ? _original : [super forwardingTargetForSelector:sel];
}

- (void)setHovering:(BOOL)value {
    if (_hovering == value) return;
    _hovering = value;
    blood_ui_post_event(_host, 1, 0, 0, 0); // EV_TICK wakes the normal Blood pump.
}

// Read each explicit file URL, never a pasteboard-wide conversion which could
// silently omit members of a mixed drag. Do not touch the disk during hover.
- (NSArray<NSString *> *)files:(NSPasteboard *)board released:(BOOL)released {
    NSArray<NSPasteboardItem *> *items = board.pasteboardItems;
    if (!items.count || items.count > _capacity) return nil;
    NSMutableArray *paths = [NSMutableArray arrayWithCapacity:items.count];
    for (NSPasteboardItem *item in items) {
        if (![item.types containsObject:NSPasteboardTypeFileURL] || [item.types containsObject:NSPasteboardTypeHTML]) return nil;
        NSString *raw = [item stringForType:NSPasteboardTypeFileURL];
        if (![raw hasPrefix:@"file:///"] || raw.length > 4096 || [raw containsString:@"%00"]) return nil;
        if ([item.types containsObject:NSPasteboardTypeURL] && ![raw isEqual:[item stringForType:NSPasteboardTypeURL]]) return nil;
        NSURLComponents *parts = [NSURLComponents componentsWithString:raw];
        NSString *path = parts.path;
        if (parts.host.length || parts.query || parts.fragment || ![path hasPrefix:@"/"] ||
            [path rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound ||
            [path hasPrefix:@"//"] || [path.pathComponents containsObject:@".."] ||
            ![_extensions containsObject:path.pathExtension.lowercaseString]) return nil;
        if (released) {
            // A cloud placeholder can live on a local volume. Do not hydrate it.
            struct stat st;
            const char *name = path.fileSystemRepresentation;
            if (!name || lstat(name, &st) || !S_ISREG(st.st_mode) || (st.st_flags & SF_DATALESS)) return nil;
            NSURL *url = [NSURL fileURLWithPath:path isDirectory:NO];
            NSDictionary *values = [url resourceValuesForKeys:@[NSURLVolumeIsLocalKey, NSURLIsAliasFileKey] error:nil];
            if (![values[NSURLVolumeIsLocalKey] boolValue] || [values[NSURLIsAliasFileKey] boolValue]) return nil;
        }
        [paths addObject:path];
    }
    return paths;
}

- (BOOL)accepts:(id<NSDraggingInfo>)sender {
    NSWindow *window = _window;
    return _capacity && !_ready && window && window.delegate == self &&
        sender.draggingDestinationWindow == window && !sender.draggingSource &&
        window.visible && !window.miniaturized && !window.inLiveResize && !window.attachedSheet && !NSApp.modalWindow &&
        (sender.draggingSourceOperationMask & NSDragOperationCopy);
}

- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    if (![self accepts:sender]) {
        [self draggingExited:sender];
        return NSDragOperationNone;
    }
    _sequence = sender.draggingSequenceNumber;
    _change = sender.draggingPasteboard.changeCount;
    _paths = [self files:sender.draggingPasteboard released:NO];
    return [self draggingUpdated:sender];
}

- (NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)sender {
    NSView *view = _window.contentView;
    NSPoint point = [view convertPoint:sender.draggingLocation fromView:nil];
    if (!view.flipped) point.y = NSHeight(view.bounds) - point.y;
    self.hovering = _paths.count && _paths.count <= _capacity && [self accepts:sender] &&
        sender.draggingSequenceNumber == _sequence && sender.draggingPasteboard.changeCount == _change &&
        NSPointInRect(point, _target);
    return _hovering ? NSDragOperationCopy : NSDragOperationNone;
}

- (void)draggingExited:(id<NSDraggingInfo>)sender {
    (void)sender;
    _paths = nil;
    self.hovering = NO;
}
- (void)draggingEnded:(id<NSDraggingInfo>)sender { [self draggingExited:sender]; }
- (BOOL)prepareForDragOperation:(id<NSDraggingInfo>)sender {
    return [self draggingUpdated:sender] == NSDragOperationCopy;
}
- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    BOOL ok = [self prepareForDragOperation:sender] &&
        [_paths isEqualToArray:[self files:sender.draggingPasteboard released:YES]];
    if (ok) {
        _ready = [NSJSONSerialization dataWithJSONObject:_paths options:0 error:nil];
        if (_ready.length > 65536) _ready = nil;
    }
    [self draggingExited:sender];
    return ok && _ready.length > 1;
}
@end

static AMImageDrop *destination;

void amazme_drop_close(void) {
    if (!NSThread.isMainThread) return;
    NSWindow *window = destination.window;
    if (window && window.delegate == destination) {
        [window unregisterDraggedTypes];
        window.delegate = destination.original;
    }
    destination = nil;
}

// 0 idle, 1 hover, otherwise the exact length of a single accepted JSON batch.
uint64_t amazme_drop_poll(uint64_t host, uint64_t reset, uint64_t capacity,
        float x, float y, float w, float h, const uint8_t *types, uint64_t length) {
    if (!NSThread.isMainThread) return 0;
    @autoreleasepool {
        NSWindow *window = (__bridge NSWindow *)blood_mac_nswindow(host);
        if (destination.host != host || destination.window != window) {
            amazme_drop_close();
            if (!window || !types || !length || length > 256 ||
                [window.delegate respondsToSelector:@selector(draggingEntered:)] ||
                [window.delegate respondsToSelector:@selector(performDragOperation:)]) return 0;
            destination = [AMImageDrop new];
            destination.host = host;
            destination.window = window;
            destination.original = window.delegate;
            NSString *extensions = [[NSString alloc] initWithBytes:types length:length encoding:NSUTF8StringEncoding];
            destination.extensions = [extensions componentsSeparatedByString:@","];
            window.delegate = destination;
            [window registerForDraggedTypes:@[NSPasteboardTypeFileURL]];
        }
        if (!window || window.delegate != destination) capacity = 0;
        if (reset || !capacity) {
            destination.paths = nil;
            destination.ready = nil;
            destination.hovering = NO;
        }
        destination.capacity = capacity;
        destination.target = NSMakeRect(x, y, w, h);
        return destination.ready.length ?: destination.hovering;
    }
}

uint64_t amazme_drop_take(uint64_t host, uint8_t *bytes, uint64_t length) {
    if (!NSThread.isMainThread || !host || host != destination.host || !bytes ||
        !length || length != destination.ready.length) return 0;
    [destination.ready getBytes:bytes length:length];
    destination.ready = nil;
    return length;
}
