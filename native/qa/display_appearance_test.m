// Run in a separate process. Only this windowless application's appearance changes.
// xcrun clang -std=c23 -fobjc-arc -Wall -Wextra -Werror -framework AppKit display_appearance_test.m -o "$TMPDIR/appearance"
#import "../desktop/display_host.m"
#include <assert.h>

int main(void) {
    @autoreleasepool {
        NSApplication *app = NSApplication.sharedApplication;
        [app setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSAppearance *original = app.appearance;
        @try {
            app.appearance = [NSAppearance appearanceNamed:NSAppearanceNameAqua];
            uint32_t light = amazme_display_flags();
            assert(((light & 8u) != 0) == NSWorkspace.sharedWorkspace.accessibilityDisplayShouldIncreaseContrast);
            assert((light & 4u) == 0 && amazme_display_flags() == light);
            app.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
            assert(flags == (light | 4u));
            assert(amazme_display_flags() == flags);
            app.appearance = [NSAppearance appearanceNamed:NSAppearanceNameAccessibilityHighContrastAqua];
            assert(flags == light);
            amazme_display_close();
            amazme_display_close();
            app.appearance = [NSAppearance appearanceNamed:NSAppearanceNameAccessibilityHighContrastDarkAqua];
            assert(flags == light);
            assert(amazme_display_flags() == (light | 4u));
            app.appearance = [NSAppearance appearanceNamed:NSAppearanceNameAqua];
            assert(flags == light);
        } @finally {
            amazme_display_close();
            app.appearance = original;
        }
    }
    return 0;
}
