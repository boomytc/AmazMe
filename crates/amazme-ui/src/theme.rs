//! Refined dual-theme (Light / Dark) design tokens and semantic color helpers for AmazMe.
//!
//! Follows a restrained Linear / Zed / Raycast aesthetic: crisp greyscale surface elevation,
//! 1px hairline borders, WCAG AA verified typography, cross-platform monospace font tokens,
//! and deliberate semantic accents.

use amazme_core::{HarnessKind, ThemePreference};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, Rgba, Window, rgb, rgba};

/// Cross-platform monospace font family token used across code, diffs, paths, and PTY terminal.
#[cfg(target_os = "macos")]
pub const MONO_FONT_FAMILY: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const MONO_FONT_FAMILY: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO_FONT_FAMILY: &str = "monospace";

/// Unified typography scale tokens (logical px) shared across all AmazMe UI surfaces.
pub const FONT_SIZE_TITLE: f32 = 17.0;
pub const FONT_SIZE_HEADING: f32 = 15.0;
pub const FONT_SIZE_BODY: f32 = 14.5;
pub const FONT_SIZE_UI: f32 = 13.5;
pub const FONT_SIZE_CODE: f32 = 13.0;
pub const FONT_SIZE_META: f32 = 12.5;

/// Initialize AmazMe theme defaults and synchronize with OS light/dark appearance.
pub fn init_theme(cx: &mut App) {
    Theme::sync_system_appearance(None, cx);
}

/// Explicitly switch between light and dark theme modes.
pub fn set_theme_mode(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
}

/// Apply a persisted [`ThemePreference`], including restoring live OS appearance tracking for [`ThemePreference::System`].
pub fn set_theme_preference(pref: ThemePreference, cx: &mut App) {
    match pref {
        ThemePreference::System => Theme::sync_system_appearance(None, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
}

/// Apply a persisted [`ThemePreference`] using the active [`Window`] appearance when available.
pub fn set_theme_preference_in_window(pref: ThemePreference, window: &mut Window, cx: &mut App) {
    match pref {
        ThemePreference::System => Theme::sync_system_appearance(Some(window), cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
}

/// Toggle between dark and light mode, returning the newly activated [`ThemeMode`].
pub fn toggle_theme(cx: &mut App) -> ThemeMode {
    let next = if cx.theme().is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    set_theme_mode(next, cx);
    next
}

/// Complete semantic color palette for the AmazMe desktop cockpit.
#[derive(Debug, Clone, Copy)]
pub struct CockpitPalette {
    pub is_dark: bool,

    // Surface hierarchy (strictly restrained greyscale elevation)
    pub canvas_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub inspector_bg: Hsla,
    pub titlebar_bg: Hsla,
    pub card_bg: Hsla,
    pub card_hover_bg: Hsla,
    pub selected_bg: Hsla,
    pub code_bg: Hsla,
    pub input_bg: Hsla,
    pub overlay_backdrop: Hsla,

    // Hairline 1px borders
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,

    // Typography
    pub fg: Hsla,
    pub fg_secondary: Hsla,
    pub fg_muted: Hsla,

    // Primary & semantic accents
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,

    // Restrained primary action button tokens
    pub primary_btn_bg: Hsla,
    pub primary_btn_hover_bg: Hsla,
    pub primary_btn_fg: Hsla,

    // Resizable pane splitter tokens
    pub splitter_bg: Hsla,
    pub splitter_hover_bg: Hsla,
    pub splitter_handle: Hsla,

    pub streaming: Hsla,
    pub streaming_soft: Hsla,

    pub sandbox_fg: Hsla,
    pub sandbox_bg: Hsla,
    pub sandbox_border: Hsla,

    pub approval_fg: Hsla,
    pub approval_bg: Hsla,
    pub approval_border: Hsla,

    pub success_fg: Hsla,
    pub success_bg: Hsla,

    pub danger_fg: Hsla,
    pub danger_bg: Hsla,
    pub danger_border: Hsla,

    // Diff micro-tints
    pub diff_add_bg: Hsla,
    pub diff_add_fg: Hsla,
    pub diff_del_bg: Hsla,
    pub diff_del_fg: Hsla,

    // Context budget segments
    pub ctx_system: Hsla,
    pub ctx_history: Hsla,
    pub ctx_tools: Hsla,
    pub ctx_images: Hsla,
    pub ctx_track: Hsla,

    // Embedded terminal colors (ANSI 0..=15 + canvas)
    pub terminal_bg: Hsla,
    pub terminal_fg: Hsla,
    pub terminal_cursor: Hsla,
    pub ansi: [Hsla; 16],
}

/// Return the [`CockpitPalette`] corresponding to the active GPUI theme.
pub fn palette(cx: &App) -> CockpitPalette {
    let mode = if cx.theme().is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    palette_for(mode)
}

/// Build the deterministic [`CockpitPalette`] for either Light or Dark mode.
pub fn palette_for(mode: ThemeMode) -> CockpitPalette {
    if mode.is_dark() {
        CockpitPalette {
            is_dark: true,

            canvas_bg: rgb(0x0E1014).into(),
            sidebar_bg: rgb(0x121419).into(),
            inspector_bg: rgb(0x111318).into(),
            titlebar_bg: rgb(0x121419).into(),
            card_bg: rgb(0x171A21).into(),
            card_hover_bg: rgb(0x1E222B).into(),
            selected_bg: rgb(0x222733).into(),
            code_bg: rgb(0x0B0D11).into(),
            input_bg: rgb(0x151820).into(),
            overlay_backdrop: rgba(0x00000088).into(),

            border: rgba(0xFFFFFF16).into(),
            border_subtle: rgba(0xFFFFFF0D).into(),
            border_strong: rgba(0xFFFFFF2A).into(),

            fg: rgb(0xEDF0F5).into(),
            fg_secondary: rgb(0xB4BCCB).into(),
            // WCAG AA >= 4.5:1 against canvas_bg, sidebar_bg, and card_bg (#171A21).
            fg_muted: rgb(0x8B94A5).into(),

            accent: rgb(0x6C8EFF).into(),
            accent_soft: rgba(0x6C8EFF22).into(),
            accent_border: rgba(0x6C8EFF55).into(),

            // Soft bright blue tuned to preserve WCAG AA >= 4.5:1 contrast with white label text.
            primary_btn_bg: rgb(0x2E6EE6).into(),
            primary_btn_hover_bg: rgb(0x2563EB).into(),
            primary_btn_fg: rgb(0xFFFFFF).into(),

            splitter_bg: rgba(0xFFFFFF18).into(),
            splitter_hover_bg: rgba(0x6C8EFF55).into(),
            splitter_handle: rgba(0xFFFFFF38).into(),

            streaming: rgb(0x38BDF8).into(),
            streaming_soft: rgba(0x38BDF820).into(),

            sandbox_fg: rgb(0x34D399).into(),
            sandbox_bg: rgba(0x10B9811E).into(),
            sandbox_border: rgba(0x10B9814C).into(),

            approval_fg: rgb(0xFBBF24).into(),
            approval_bg: rgba(0xF59E0B22).into(),
            approval_border: rgba(0xF59E0B55).into(),

            success_fg: rgb(0x34D399).into(),
            success_bg: rgba(0x10B9811F).into(),

            danger_fg: rgb(0xFB7185).into(),
            danger_bg: rgba(0xF43F5E20).into(),
            danger_border: rgba(0xF43F5E55).into(),

            diff_add_bg: rgba(0x10B9811D).into(),
            diff_add_fg: rgb(0x4ADE80).into(),
            diff_del_bg: rgba(0xF43F5E1E).into(),
            diff_del_fg: rgb(0xFB7185).into(),

            ctx_system: rgb(0x818CF8).into(),
            ctx_history: rgb(0x38BDF8).into(),
            ctx_tools: rgb(0xFBBF24).into(),
            ctx_images: rgb(0xC084FC).into(),
            ctx_track: rgb(0x232834).into(),

            terminal_bg: rgb(0x0B0D11).into(),
            terminal_fg: rgb(0xE6EAF2).into(),
            terminal_cursor: rgb(0x6C8EFF).into(),
            ansi: [
                rgb(0x1A1E26).into(), // 0 black
                rgb(0xF87171).into(), // 1 red
                rgb(0x4ADE80).into(), // 2 green
                rgb(0xFBBF24).into(), // 3 yellow
                rgb(0x60A5FA).into(), // 4 blue
                rgb(0xC084FC).into(), // 5 magenta
                rgb(0x22D3EE).into(), // 6 cyan
                rgb(0xCBD5E1).into(), // 7 white
                rgb(0x64748B).into(), // 8 bright black
                rgb(0xFCA5A5).into(), // 9 bright red
                rgb(0x86EFAC).into(), // 10 bright green
                rgb(0xFDE68A).into(), // 11 bright yellow
                rgb(0x93C5FD).into(), // 12 bright blue
                rgb(0xD8B4FE).into(), // 13 bright magenta
                rgb(0x67E8F9).into(), // 14 bright cyan
                rgb(0xF8FAFC).into(), // 15 bright white
            ],
        }
    } else {
        CockpitPalette {
            is_dark: false,

            canvas_bg: rgb(0xFFFFFF).into(),
            sidebar_bg: rgb(0xF2F4F8).into(),
            inspector_bg: rgb(0xF5F7FA).into(),
            titlebar_bg: rgb(0xF2F4F8).into(),
            card_bg: rgb(0xFFFFFF).into(),
            card_hover_bg: rgb(0xEAEFF6).into(),
            selected_bg: rgb(0xE0E8F9).into(),
            code_bg: rgb(0xF4F6F9).into(),
            input_bg: rgb(0xFFFFFF).into(),
            overlay_backdrop: rgba(0x0F172A44).into(),

            border: rgba(0x0F172A30).into(),
            border_subtle: rgba(0x0F172A1E).into(),
            border_strong: rgba(0x0F172A4C).into(),

            fg: rgb(0x111827).into(),
            fg_secondary: rgb(0x374151).into(),
            // WCAG AA >= 4.5:1 against canvas_bg, sidebar_bg, card_bg, and selected_bg.
            fg_muted: rgb(0x4B5563).into(),

            accent: rgb(0x2454D3).into(),
            accent_soft: rgba(0x2454D316).into(),
            accent_border: rgba(0x2454D348).into(),

            // Restrained deep slate blue tuned for calm focus and WCAG AA contrast with white text.
            primary_btn_bg: rgb(0x2454D3).into(),
            primary_btn_hover_bg: rgb(0x1E46B5).into(),
            primary_btn_fg: rgb(0xFFFFFF).into(),

            splitter_bg: rgba(0x0F172A24).into(),
            splitter_hover_bg: rgba(0x2454D348).into(),
            splitter_handle: rgba(0x0F172A40).into(),

            streaming: rgb(0x0284C7).into(),
            streaming_soft: rgba(0x0284C718).into(),

            sandbox_fg: rgb(0x047857).into(),
            sandbox_bg: rgba(0x05966914).into(),
            sandbox_border: rgba(0x05966940).into(),

            approval_fg: rgb(0xB45309).into(),
            approval_bg: rgba(0xD9770618).into(),
            approval_border: rgba(0xD9770644).into(),

            success_fg: rgb(0x047857).into(),
            success_bg: rgba(0x05966914).into(),

            danger_fg: rgb(0xBE123C).into(),
            danger_bg: rgba(0xE11D4814).into(),
            danger_border: rgba(0xE11D4840).into(),

            diff_add_bg: rgba(0x16A34A18).into(),
            diff_add_fg: rgb(0x15803D).into(),
            diff_del_bg: rgba(0xE11D4816).into(),
            diff_del_fg: rgb(0xBE123C).into(),

            ctx_system: rgb(0x4F46E5).into(),
            ctx_history: rgb(0x0284C7).into(),
            ctx_tools: rgb(0xD97706).into(),
            ctx_images: rgb(0x9333EA).into(),
            ctx_track: rgb(0xE5E7EB).into(),

            terminal_bg: rgb(0xF8FAFC).into(),
            terminal_fg: rgb(0x1E293B).into(),
            terminal_cursor: rgb(0x2454D3).into(),
            ansi: [
                rgb(0x1E293B).into(), // 0 black
                rgb(0xDC2626).into(), // 1 red
                rgb(0x15803D).into(), // 2 green
                rgb(0xB45309).into(), // 3 yellow
                rgb(0x1D4ED8).into(), // 4 blue
                rgb(0x7E22CE).into(), // 5 magenta
                rgb(0x0E7490).into(), // 6 cyan
                rgb(0x475569).into(), // 7 white
                rgb(0x64748B).into(), // 8 bright black
                rgb(0xEF4444).into(), // 9 bright red
                rgb(0x16A34A).into(), // 10 bright green
                rgb(0xD97706).into(), // 11 bright yellow
                rgb(0x2563EB).into(), // 12 bright blue
                rgb(0x9333EA).into(), // 13 bright magenta
                rgb(0x0891B2).into(), // 14 bright cyan
                rgb(0x0F172A).into(), // 15 bright white
            ],
        }
    }
}

/// Semantic pill colors `(background, foreground, border)` for each harness badge.
pub fn harness_badge_colors(kind: &HarnessKind, palette: &CockpitPalette) -> (Hsla, Hsla, Hsla) {
    match kind {
        HarnessKind::Pi => {
            if palette.is_dark {
                (
                    rgba(0x38BDF81C).into(),
                    rgb(0x7DD3FC).into(),
                    rgba(0x38BDF840).into(),
                )
            } else {
                (
                    rgba(0x0284C714).into(),
                    rgb(0x0369A1).into(),
                    rgba(0x0284C738).into(),
                )
            }
        }
        HarnessKind::DeepSeekHarness => {
            if palette.is_dark {
                (
                    rgba(0x10B9811C).into(),
                    rgb(0x6EE7B7).into(),
                    rgba(0x10B98140).into(),
                )
            } else {
                (
                    rgba(0x05966914).into(),
                    rgb(0x047857).into(),
                    rgba(0x05966938).into(),
                )
            }
        }
        HarnessKind::Acp => {
            if palette.is_dark {
                (
                    rgba(0x818CF81E).into(),
                    rgb(0xA5B4FC).into(),
                    rgba(0x818CF844).into(),
                )
            } else {
                (
                    rgba(0x4F46E514).into(),
                    rgb(0x4338CA).into(),
                    rgba(0x4F46E538).into(),
                )
            }
        }
        HarnessKind::ClaudeCode => {
            if palette.is_dark {
                (
                    rgba(0xF59E0B1C).into(),
                    rgb(0xFCD34D).into(),
                    rgba(0xF59E0B40).into(),
                )
            } else {
                (
                    rgba(0xD9770614).into(),
                    rgb(0xB45309).into(),
                    rgba(0xD9770638).into(),
                )
            }
        }
        HarnessKind::Codex => {
            if palette.is_dark {
                (
                    rgba(0xA78BFA1C).into(),
                    rgb(0xC4B5FD).into(),
                    rgba(0xA78BFA40).into(),
                )
            } else {
                (
                    rgba(0x7C3AED14).into(),
                    rgb(0x6D28D9).into(),
                    rgba(0x7C3AED38).into(),
                )
            }
        }
        HarnessKind::Custom(_) => (palette.selected_bg, palette.fg_secondary, palette.border),
    }
}

/// Format a primary-modifier shortcut badge for the active OS (`⌘K` on macOS, `Ctrl+K` elsewhere).
pub fn shortcut_mod(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Short uppercase/compact harness label for badges and pills.
pub fn harness_short_label(kind: &HarnessKind) -> String {
    match kind {
        HarnessKind::Pi => "Pi".to_owned(),
        HarnessKind::DeepSeekHarness => "DSH".to_owned(),
        HarnessKind::Acp => "ACP".to_owned(),
        HarnessKind::ClaudeCode => "Claude".to_owned(),
        HarnessKind::Codex => "Codex".to_owned(),
        HarnessKind::Custom(name) => name.clone(),
    }
}

/// Compute relative WCAG 2.1 luminance for an opaque color.
pub fn relative_luminance(color: Hsla) -> f32 {
    let rgba: Rgba = color.to_rgb();
    let linearize = |channel: f32| {
        if channel <= 0.03928 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linearize(rgba.r) + 0.7152 * linearize(rgba.g) + 0.0722 * linearize(rgba.b)
}

/// Compute WCAG contrast ratio (`1.0..=21.0`) between two opaque colors.
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let l1 = relative_luminance(a);
    let l2 = relative_luminance(b);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_palettes_meet_wcag_aa_readability() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = palette_for(mode);
            assert!(
                contrast_ratio(p.fg, p.canvas_bg) >= 10.0,
                "primary text must have high contrast in {mode:?}"
            );
            assert!(
                contrast_ratio(p.fg_secondary, p.canvas_bg) >= 4.5,
                "secondary text must meet WCAG AA in {mode:?}"
            );
            assert!(
                contrast_ratio(p.fg_muted, p.canvas_bg) >= 4.5,
                "muted text must meet WCAG AA against canvas in {mode:?} (got {:.2})",
                contrast_ratio(p.fg_muted, p.canvas_bg)
            );
            assert!(
                contrast_ratio(p.fg_muted, p.card_bg) >= 4.5,
                "muted text must meet WCAG AA against card_bg in {mode:?} (got {:.2})",
                contrast_ratio(p.fg_muted, p.card_bg)
            );
            assert!(
                contrast_ratio(p.fg_muted, p.sidebar_bg) >= 4.5,
                "muted text must meet WCAG AA against sidebar_bg in {mode:?} (got {:.2})",
                contrast_ratio(p.fg_muted, p.sidebar_bg)
            );
            assert!(
                contrast_ratio(p.fg_muted, p.selected_bg) >= 4.5,
                "muted text must meet WCAG AA against selected_bg in {mode:?} (got {:.2})",
                contrast_ratio(p.fg_muted, p.selected_bg)
            );
            assert!(
                contrast_ratio(p.primary_btn_fg, p.primary_btn_bg) >= 4.5,
                "primary button text must meet WCAG AA against primary_btn_bg in {mode:?} (got {:.2})",
                contrast_ratio(p.primary_btn_fg, p.primary_btn_bg)
            );
            assert!(
                contrast_ratio(p.primary_btn_fg, p.primary_btn_hover_bg) >= 4.5,
                "primary button text must meet WCAG AA against primary_btn_hover_bg in {mode:?} (got {:.2})",
                contrast_ratio(p.primary_btn_fg, p.primary_btn_hover_bg)
            );
            assert!(
                contrast_ratio(p.terminal_fg, p.terminal_bg) >= 10.0,
                "terminal text must have high contrast in {mode:?}"
            );
            assert!(
                contrast_ratio(p.sandbox_fg, p.card_bg) >= 4.0,
                "sandbox badge foreground must be legible in {mode:?}"
            );
            assert!(
                contrast_ratio(p.approval_fg, p.card_bg) >= 4.0,
                "approval badge foreground must be legible in {mode:?}"
            );
        }
    }

    #[test]
    fn typography_scale_tokens_are_ordered_and_readable() {
        let scale = [
            FONT_SIZE_TITLE,
            FONT_SIZE_HEADING,
            FONT_SIZE_BODY,
            FONT_SIZE_UI,
            FONT_SIZE_CODE,
            FONT_SIZE_META,
        ];
        assert_eq!(scale, [17.0, 15.0, 14.5, 13.5, 13.0, 12.5]);
        assert!(scale.windows(2).all(|pair| pair[0] >= pair[1]));
    }

    #[test]
    fn harness_short_labels_are_compact() {
        assert_eq!(harness_short_label(&HarnessKind::Pi), "Pi");
        assert_eq!(harness_short_label(&HarnessKind::DeepSeekHarness), "DSH");
        assert_eq!(harness_short_label(&HarnessKind::Acp), "ACP");
        assert_eq!(
            harness_short_label(&HarnessKind::Custom("MyAgent".to_owned())),
            "MyAgent"
        );
    }
}
