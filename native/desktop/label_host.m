#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>
#include <string.h>

// Compare the visible shapes of two short strings in the system control face.
// Each record uses the resolved font name including its terminator, followed
// by fixed-size fields. Skip the empty glyphs CoreText inserts for some variation selectors.
static NSData *labelInk(const uint8_t *bytes, uint64_t count, CGFloat size) {
    // Two 3-byte corner quotes surround at most 512 bytes of label text.
    if (count > 518 || (!bytes && count)) return nil;
    NSString *s = [[NSString alloc] initWithBytes:bytes length:count encoding:NSUTF8StringEncoding];
    if (!s) return nil;
    NSAttributedString *attr = [[NSAttributedString alloc] initWithString:s attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:size weight:NSFontWeightMedium]
    }];
    CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)attr);
    if (!line) return nil;
    NSMutableData *parts = [NSMutableData data];
    for (id item in (__bridge NSArray *)CTLineGetGlyphRuns(line)) {
        CTRunRef run = (__bridge CTRunRef)item;
        CTFontRef font = CFDictionaryGetValue(CTRunGetAttributes(run), kCTFontAttributeName);
        if (!font) { parts = nil; break; }
        NSString *name = CFBridgingRelease(CTFontCopyPostScriptName(font));
        const char *face = name.UTF8String;
        if (!face) { parts = nil; break; }
        NSMutableData *prefix = [NSMutableData dataWithBytes:face length:strlen(face) + 1];
        CGFloat pt = CTFontGetSize(font);
        [prefix appendBytes:&pt length:sizeof pt];
        for (CFIndex i = 0; i < CTRunGetGlyphCount(run); i += 64) {
            CFIndex n = MIN(64, CTRunGetGlyphCount(run) - i);
            CGGlyph ids[64]; CGPoint positions[64]; CGRect bounds[64];
            CTRunGetGlyphs(run, CFRangeMake(i, n), ids);
            CTRunGetPositions(run, CFRangeMake(i, n), positions);
            CTFontGetBoundingRectsForGlyphs(font, kCTFontOrientationHorizontal, ids, bounds, n);
            for (CFIndex j = 0; j < n; j++) {
                if (CGRectIsEmpty(bounds[j])) continue;
                [parts appendData:prefix];
                [parts appendBytes:&ids[j] length:sizeof ids[j]];
                [parts appendBytes:&positions[j] length:sizeof positions[j]];
            }
        }
    }
    CFRelease(line);
    return parts;
}

int32_t amazme_display_same_ink(const uint8_t *a, uint64_t an, const uint8_t *b, uint64_t bn, float size) {
    @autoreleasepool {
        NSData *left = labelInk(a, an, size);
        NSData *right = labelInk(b, bn, size);
        return left && right ? [left isEqualToData:right] : -1;
    }
}
