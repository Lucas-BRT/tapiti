//! Native desktop frontend (GPUI) for Tapiti.
//!
//! Shares the exact same `tapiti-ui` workbench as the WebAssembly `/lab` build, backed by
//! OS worker threads + Rayon parallelism, native file dialogs, and offscreen `wgpu` 3D rendering.

// A release build on Windows is a GUI program: without this it opens a console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;

use gpui_kit::assets::Assets;
use gpui_kit::{App, AppContext as _, TaskExt as _, WindowBounds, WindowOptions, px, size};
use host::DesktopHost;
use std::sync::Arc;
use tapiti_ui::WorkbenchView;

fn main() {
    let app = gpui_kit::application().with_assets(Assets);
    app.run(|cx: &mut App| {
        tapiti_ui::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1360.0), px(860.0)),
                cx,
            )),
            window_min_size: Some(size(px(960.0), px(640.0))),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let host = Arc::new(DesktopHost::new());
            cx.new(|cx| WorkbenchView::new(host, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
