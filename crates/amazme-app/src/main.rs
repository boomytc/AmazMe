//! Native macOS GPUI desktop application entry point (`amazme`).

use std::sync::Arc;

use amazme_app::menus::{Quit, install_app_menus};
use amazme_app::runtime::{AppRuntime, AppRuntimeConfig, theme_mode_to_preference};
use amazme_core::{MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
use amazme_ui::{
    CockpitView, TerminalBridgeEnv, UiEvent, bind_cockpit_keys, init_theme, resolve_locale,
    set_theme_preference, set_theme_preference_in_window,
};
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use parking_lot::Mutex;
use tracing_subscriber::EnvFilter;

const DEFAULT_WINDOW_WIDTH: f32 = 1360.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 860.0;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let tokio_runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("amazme-runtime")
            .build()
            .expect("failed to initialize AmazMe tokio runtime"),
    );

    let handle = tokio_runtime
        .block_on(AppRuntime::start(AppRuntimeConfig::production()))
        .expect("failed to start AmazMe desktop runtime");

    let initial_state = handle.initial_state;
    let initial_prefs = handle.initial_preferences;
    let cmd_tx = handle.cmd_tx;
    let mut ui_event_rx = handle.ui_event_rx;
    let bridge_url = handle.bridge_url.clone();
    let bridge_token = handle.bridge_token.clone();
    let controller = handle.controller;

    if let Some(url) = &bridge_url {
        tracing::info!(bridge_url = %url, "AmazMe desktop cockpit ready");
    }

    let initial_locale = resolve_locale(initial_prefs.language);
    let initial_theme = initial_prefs.theme_mode;
    let last_window_size = Arc::new(Mutex::new(initial_prefs.window_size));

    let tokio_for_quit = Arc::clone(&tokio_runtime);
    let controller_for_quit = controller.clone();
    let size_for_quit = Arc::clone(&last_window_size);

    let tokio_for_window = Arc::clone(&tokio_runtime);
    let controller_for_window = controller;
    let size_for_window = Arc::clone(&last_window_size);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            init_theme(cx);
            set_theme_preference(initial_theme, cx);
            bind_cockpit_keys(cx);
            install_app_menus(cx, initial_locale);

            cx.on_action(|_: &Quit, cx| cx.quit());

            // Ensure window size is saved and all harness child processes & bridge stop cleanly on quit.
            let quit_rt = Arc::clone(&tokio_for_quit);
            let quit_ctrl = controller_for_quit.clone();
            let quit_size = Arc::clone(&size_for_quit);
            cx.on_app_quit(move |_| {
                let rt = Arc::clone(&quit_rt);
                let ctrl = quit_ctrl.clone();
                let final_size = *quit_size.lock();
                async move {
                    if let Some((w, h)) = final_size {
                        rt.block_on(ctrl.persist_window_size(w, h));
                    }
                    rt.block_on(ctrl.shutdown());
                }
            })
            .detach();

            // Close the application when the last cockpit window closes so no background processes linger.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let (win_w, win_h) = initial_prefs
                .window_size
                .unwrap_or((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT));
            let window_bounds = WindowBounds::centered(size(px(win_w), px(win_h)), cx);
            let options = WindowOptions {
                window_bounds: Some(window_bounds),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(TitleBar::title_bar_options()),
                ..WindowOptions::default()
            };

            let open_res = gpui_kit::open_window(options, cx, |window, cx| {
                let initial_bridge_env =
                    bridge_url
                        .zip(bridge_token)
                        .map(|(url, token)| TerminalBridgeEnv {
                            url,
                            token,
                            session_id: initial_state
                                .active_session_id
                                .as_ref()
                                .map(|id| id.as_str().to_owned()),
                        });
                let view = cx.new(|cx| {
                    set_theme_preference_in_window(initial_theme, window, cx);
                    let mut cockpit =
                        CockpitView::new(window, initial_state, cmd_tx, initial_bridge_env, cx);
                    cockpit.apply_preferences_in_window(&initial_prefs, window, cx);
                    cockpit
                });

                // Focus the root cockpit view immediately so ⌘K/⌘N/⌘B/⌘I/⌘J/⌘, work on launch.
                let root_focus = view.read(cx).focus_handle(cx);
                window.focus(&root_focus, cx);

                // Track window resizes and persist window size cleanly on resize and window close.
                let obs_size = Arc::clone(&size_for_window);
                let obs_ctrl = controller_for_window.clone();
                view.update(cx, |_, cx| {
                    cx.observe_window_bounds(window, move |_, window, _| {
                        if let Some((w, h)) = capture_valid_window_size(window) {
                            let mut guard = obs_size.lock();
                            let changed = match *guard {
                                Some((pw, ph)) => (pw - w).abs() >= 2.0 || (ph - h).abs() >= 2.0,
                                None => true,
                            };
                            if changed {
                                *guard = Some((w, h));
                                obs_ctrl.update_window_size(w, h);
                            }
                        }
                    })
                    .detach();
                });

                let close_size = Arc::clone(&size_for_window);
                let close_ctrl = controller_for_window.clone();
                let close_rt = Arc::clone(&tokio_for_window);
                window.on_window_should_close(cx, move |window, _| {
                    if let Some((w, h)) = capture_valid_window_size(window) {
                        *close_size.lock() = Some((w, h));
                        close_rt.block_on(close_ctrl.persist_window_size(w, h));
                    }
                    true
                });

                let view_weak = view.downgrade();
                let mut current_locale = initial_locale;
                let mut current_theme = initial_theme;
                window
                    .spawn(cx, async move |cx| {
                        while let Some(event) = ui_event_rx.recv().await {
                            let Some(entity) = view_weak.upgrade() else {
                                break;
                            };
                            let updated = cx.update(|window, cx| match event {
                                UiEvent::PreferencesUpdated(prefs) => {
                                    let next_locale = resolve_locale(prefs.language);
                                    if next_locale != current_locale {
                                        current_locale = next_locale;
                                        install_app_menus(cx, next_locale);
                                    }
                                    if prefs.theme_mode != current_theme {
                                        current_theme = prefs.theme_mode;
                                        set_theme_preference_in_window(
                                            prefs.theme_mode,
                                            window,
                                            cx,
                                        );
                                    }
                                    entity.update(cx, |cockpit, cx| {
                                        cockpit.apply_preferences_in_window(&prefs, window, cx);
                                    });
                                }
                                UiEvent::ThemeChanged(mode) => {
                                    current_theme = theme_mode_to_preference(mode);
                                    entity.update(cx, |cockpit, cx| {
                                        cockpit.apply_ui_event(
                                            UiEvent::ThemeChanged(mode),
                                            window,
                                            cx,
                                        );
                                    });
                                }
                                other => {
                                    entity.update(cx, |cockpit, cx| {
                                        cockpit.apply_ui_event(other, window, cx);
                                    });
                                }
                            });
                            if updated.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();

                view
            });

            if let Err(err) = open_res {
                tracing::error!(?err, "failed to open main cockpit window");
                cx.quit();
                return;
            }

            cx.activate(true);
        });
}

fn capture_valid_window_size(window: &Window) -> Option<(f32, f32)> {
    let vp = window.viewport_size();
    let w = f32::from(vp.width).round();
    let h = f32::from(vp.height).round();
    if w.is_finite()
        && h.is_finite()
        && (MIN_WINDOW_WIDTH..=MAX_WINDOW_WIDTH).contains(&w)
        && (MIN_WINDOW_HEIGHT..=MAX_WINDOW_HEIGHT).contains(&h)
    {
        Some((w, h))
    } else {
        None
    }
}
