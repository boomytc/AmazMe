//! Native macOS GPUI desktop application entry point (`amazme`).

use std::sync::Arc;

use amazme_app::menus::{Quit, install_app_menus};
use amazme_app::runtime::{AppRuntime, AppRuntimeConfig, preference_to_theme_mode};
use amazme_ui::{CockpitView, TerminalBridgeEnv, bind_cockpit_keys, init_theme, set_theme_mode};
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use tracing_subscriber::EnvFilter;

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

    let tokio_for_quit = Arc::clone(&tokio_runtime);
    let controller_for_quit = controller;

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            init_theme(cx);
            if let Some(mode) = preference_to_theme_mode(initial_prefs.theme_mode) {
                set_theme_mode(mode, cx);
            }
            bind_cockpit_keys(cx);
            install_app_menus(cx);

            cx.on_action(|_: &Quit, cx| cx.quit());

            // Ensure all harness child processes and the loopback bridge stop cleanly on quit.
            let quit_rt = Arc::clone(&tokio_for_quit);
            let quit_ctrl = controller_for_quit.clone();
            cx.on_app_quit(move |_| {
                let rt = Arc::clone(&quit_rt);
                let ctrl = quit_ctrl.clone();
                async move {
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

            let window_bounds = WindowBounds::centered(size(px(1360.), px(860.)), cx);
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
                    let mut cockpit =
                        CockpitView::new(window, initial_state, cmd_tx, initial_bridge_env, cx);
                    cockpit.apply_preferences(&initial_prefs, cx);
                    cockpit
                });

                // H9: Focus the root cockpit view immediately so ⌘K/⌘N/⌘B/⌘I/⌘J work on launch.
                let root_focus = view.read(cx).focus_handle(cx);
                window.focus(&root_focus, cx);

                let view_weak = view.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        while let Some(event) = ui_event_rx.recv().await {
                            let Some(entity) = view_weak.upgrade() else {
                                break;
                            };
                            let updated = cx.update(|window, cx| {
                                entity.update(cx, |cockpit, cx| {
                                    cockpit.apply_ui_event(event, window, cx);
                                });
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
