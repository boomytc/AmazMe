// Start on the original mouse gesture. The destination requests bytes only after accepting a promise.
// Neither the destination path nor a native window handle crosses into the renderer.
#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <node_api.h>

typedef void (^Completion)(NSError *);
typedef void (^Delivery)(napi_env, napi_value);

static void deliver(napi_env env, napi_value callback, void *context, void *data) {
    Delivery block = CFBridgingRelease(data);
    block(env, callback);
}

static napi_value stringValue(napi_env env, NSString *text) {
    napi_value result;
    napi_create_string_utf8(env, text.UTF8String, NAPI_AUTO_LENGTH, &result);
    return result;
}

static void releaseBlock(napi_env env, void *value, void *hint) {
    CFRelease(value);
}

static napi_value finish(napi_env env, napi_callback_info info) {
    napi_value result;
    size_t count = 1;
    void *data;
    napi_get_cb_info(env, info, &count, &result, NULL, &data);
    bool ok = false;
    if (count) napi_get_value_bool(env, result, &ok);
    Completion done = (__bridge Completion)data;
    done(ok ? nil : [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteUnknownError userInfo:nil]);
    return NULL;
}

@interface AMDrag : NSView <NSDraggingSource, NSFilePromiseProviderDelegate>
@property(nonatomic) napi_threadsafe_function callback;
@property(nonatomic, copy) NSArray<NSString *> *names;
@end

@implementation AMDrag
- (BOOL)isFlipped { return YES; }

- (void)dealloc {
    if (_callback) napi_release_threadsafe_function(_callback, napi_tsfn_release);
}

- (void)send:(NSString *)kind point:(NSPoint)p path:(NSString *)path completion:(Completion)completion {
    Delivery block = ^(napi_env env, napi_value callback) {
        if (!env) {
            if (completion) completion([NSError errorWithDomain:NSCocoaErrorDomain code:NSUserCancelledError userInfo:nil]);
            return;
        }
        napi_value args[5], receiver;
        napi_get_undefined(env, &receiver);
        args[0] = stringValue(env, kind);
        napi_create_double(env, p.x, &args[1]);
        napi_create_double(env, p.y, &args[2]);
        if (completion) {
            args[3] = stringValue(env, path);
            void *data = (void *)CFBridgingRetain([completion copy]);
            napi_create_function(env, "finish", NAPI_AUTO_LENGTH, finish, data, &args[4]);
            napi_add_finalizer(env, args[4], data, releaseBlock, NULL, NULL);
        }
        napi_call_function(env, receiver, callback, completion ? 5 : 3, args, NULL);
    };
    void *data = (void *)CFBridgingRetain([block copy]);
    if (napi_call_threadsafe_function(_callback, data, napi_tsfn_nonblocking) != napi_ok) {
        CFRelease(data);
        block(NULL, NULL);
    }
}

- (NSString *)filePromiseProvider:(NSFilePromiseProvider *)provider fileNameForType:(NSString *)type {
    return _names[[provider.userInfo unsignedIntegerValue]];
}

- (NSOperationQueue *)operationQueueForFilePromiseProvider:(NSFilePromiseProvider *)provider {
    return NSOperationQueue.mainQueue;
}

- (void)filePromiseProvider:(NSFilePromiseProvider *)provider writePromiseToURL:(NSURL *)url
          completionHandler:(Completion)completion {
    if (!url.isFileURL || !url.path) {
        completion([NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteInvalidFileNameError userInfo:nil]);
        return;
    }
    __block Completion pending = [completion copy];
    [self send:@"write" point:NSMakePoint([provider.userInfo unsignedIntegerValue], 0) path:url.path
         completion:^(NSError *error) {
             Completion done = pending;
             pending = nil;
             if (done) done(error);
         }];
}

// Receive drops over our own document as mentions, not uploads. AppKit handles other applications.
- (NSDragOperation)draggingSession:(NSDraggingSession *)session sourceOperationMaskForDraggingContext:(NSDraggingContext)ctx {
    return NSDragOperationCopy;
}

- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender { return [self draggingUpdated:sender]; }

- (NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)sender {
    if (sender.draggingSource != self) return NSDragOperationNone;
    [self send:@"over" point:[self convertPoint:sender.draggingLocation fromView:nil] path:nil completion:nil];
    return NSDragOperationCopy;
}

- (void)draggingExited:(id<NSDraggingInfo>)sender {
    [self send:@"leave" point:NSZeroPoint path:nil completion:nil];
}

- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    if (sender.draggingSource != self) return NO;
    [self send:@"drop" point:[self convertPoint:sender.draggingLocation fromView:nil] path:nil completion:nil];
    return YES;
}

- (void)draggingSession:(NSDraggingSession *)session endedAtPoint:(NSPoint)point operation:(NSDragOperation)operation {
    [self send:@"end" point:NSZeroPoint path:nil completion:nil];
    [self removeFromSuperview];
}
@end

// The provider's delegate is weak. Keep it alive until AppKit releases this specific promise.
@interface AMPromise : NSFilePromiseProvider
@property(nonatomic, strong) AMDrag *owner;
@end
@implementation AMPromise
@end

static napi_value start(napi_env env, napi_callback_info info) {
    size_t count = 3, bytes;
    napi_value args[3], result;
    napi_get_cb_info(env, info, &count, args, NULL, NULL);
    void *handle;
    uint32_t length;
    napi_get_boolean(env, false, &result);
    if (count != 3 || napi_get_buffer_info(env, args[0], &handle, &bytes) != napi_ok ||
        bytes != sizeof(void *) || napi_get_array_length(env, args[1], &length) != napi_ok ||
        !length || length > 100 || !NSThread.isMainThread) return result;
    NSView *view = (__bridge NSView *)*(void **)handle;
    NSEvent *event = view.window.currentEvent;
    if (!view.window.isKeyWindow || !event || event.window != view.window) return result;
    BOOL released = event.type == NSEventTypeLeftMouseUp || !(NSEvent.pressedMouseButtons & 1);
    if (!released && event.type != NSEventTypeLeftMouseDragged && event.type != NSEventTypeLeftMouseDown) return result;
    AMDrag *drag = [[AMDrag alloc] initWithFrame:view.bounds];
    napi_threadsafe_function callback;
    if (napi_create_threadsafe_function(env, args[2], NULL, stringValue(env, @"filePromise"), 0, 1, NULL,
                                        NULL, NULL, deliver, &callback) != napi_ok) return result;
    napi_unref_threadsafe_function(env, callback);
    drag.callback = callback;
    NSMutableArray *names = [NSMutableArray array], *items = [NSMutableArray array];
    NSPoint at = [view convertPoint:event.locationInWindow fromView:nil];
    // A busy renderer may deliver dragstart after mouseUp. Never start a stale native session.
    if (released) {
        BOOL inside = NSPointInRect(at, view.bounds);
        if (!view.isFlipped) at.y = NSHeight(view.bounds) - at.y;
        [drag send:inside ? @"drop" : @"released" point:at path:nil completion:nil];
        napi_get_boolean(env, true, &result);
        return result;
    }
    for (uint32_t i = 0; i < length; ++i) {
        napi_value name;
        char utf8[1024];
        size_t size;
        napi_get_element(env, args[1], i, &name);
        if (napi_get_value_string_utf8(env, name, utf8, sizeof utf8, &size) != napi_ok || !size) return result;
        NSString *file = [NSString stringWithUTF8String:utf8];
        [names addObject:file];
        UTType *type = file.pathExtension.length ? [UTType typeWithFilenameExtension:file.pathExtension] : nil;
        if (![type conformsToType:UTTypeData]) type = UTTypeData;
        AMPromise *promise = [[AMPromise alloc] initWithFileType:type.identifier delegate:drag];
        promise.owner = drag;
        promise.userInfo = @(i);
        NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:promise];
        [item setDraggingFrame:NSMakeRect(at.x - 16, at.y - 16, 32, 32)
                      contents:[NSWorkspace.sharedWorkspace iconForContentType:type]];
        [items addObject:item];
    }
    drag.names = names;
    [drag registerForDraggedTypes:NSFilePromiseReceiver.readableDraggedTypes];
    [view addSubview:drag];
    @try {
        NSDraggingSession *session = [view beginDraggingSessionWithItems:items event:event source:drag];
        if (session) {
            session.draggingFormation = NSDraggingFormationStack;
            napi_get_boolean(env, true, &result);
        } else [drag removeFromSuperview];
    } @catch (NSException *error) {
        [drag removeFromSuperview];
    }
    return result;
}

NAPI_MODULE_INIT() {
    napi_value fn;
    napi_create_function(env, "start", NAPI_AUTO_LENGTH, start, NULL, &fn);
    napi_set_named_property(env, exports, "start", fn);
    return exports;
}
