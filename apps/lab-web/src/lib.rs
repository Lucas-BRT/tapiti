//! WebAssembly GPUI host for `/lab` plus a lightweight `window.__tapitiLab` test bridge.

mod web_host;

use wasm_bindgen::prelude::*;

#[cfg(target_family = "wasm")]
mod wasm_entry {
    use super::web_host::WebHost;
    use gpui_kit::assets::Assets;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::web::{CanvasFontFallback, WebBackendPreference, WebPlatform};
    use gpui_kit::{
        App, AppContext as _, Application, ApplicationHandle, TaskExt as _, WeakEntity,
        WindowOptions,
    };
    use serde_json::{Value, json};
    use std::borrow::Cow;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use tapiti_core::params::Size;
    use tapiti_ui::{BenchmarkKind, WorkbenchView};

    const IBM_PLEX: &[u8] = include_bytes!("../fonts/IBMPlexSans-Regular.ttf");
    const INTER: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
    const JETBRAINS_MONO: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");

    #[derive(Default)]
    struct LiveApp {
        handle: Option<ApplicationHandle>,
        view: Option<WeakEntity<WorkbenchView>>,
    }

    thread_local! {
        static LIVE: RefCell<LiveApp> = RefCell::new(LiveApp::default());
    }

    /// GPUI types through a hidden `<textarea>` that it adds to the body without a name; screen readers need one.
    fn label_text_input() {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        if let Ok(Some(input)) = document.query_selector("body > textarea") {
            let _ = input.set_attribute("aria-label", "Workbench text input");
        }
    }

    pub(super) fn run_lab_impl() {
        console_error_panic_hook::set_once();
        gpui_kit::platform::web_init();

        let platform = Rc::new(WebPlatform::new_with_backend_and_font_fallback(
            false,
            WebBackendPreference::Auto,
            CanvasFontFallback::EmojiAndCjk,
        ));
        let app = Application::with_platform(platform).with_assets(Assets::new("/lab/pkg/"));
        let handle = app.run_embedded(|cx: &mut App| {
            tapiti_ui::init(cx);
            let _ = cx.text_system().add_fonts(vec![
                Cow::Borrowed(IBM_PLEX),
                Cow::Borrowed(INTER),
                Cow::Borrowed(JETBRAINS_MONO),
            ]);
            Theme::update(cx, |theme| {
                theme.font_family = "Inter".into();
                theme.mono_font_family = "JetBrains Mono".into();
            });
            Theme::change(ThemeMode::Dark, None, cx);

            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                label_text_input();
                let host = Arc::new(WebHost);
                let entity = cx.new(|cx| WorkbenchView::new(host, window, cx));
                LIVE.with(|live| live.borrow_mut().view = Some(entity.downgrade()));
                entity
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
        LIVE.with(|live| live.borrow_mut().handle = Some(handle));
    }

    pub(super) fn state_json_impl() -> String {
        LIVE.with(|live| {
            let l = live.borrow();
            let (Some(handle), Some(weak)) = (&l.handle, &l.view) else {
                return json!({ "ready": false }).to_string();
            };
            let mut out = json!({ "ready": false });
            let weak = weak.clone();
            handle.update(|cx| {
                if let Some(ent) = weak.upgrade() {
                    let v = ent.read(cx);
                    let s = &v.state;
                    let valid = s
                        .generated
                        .as_ref()
                        .is_some_and(|g| g.violations.is_empty());
                    out = json!({
                        "ready": true,
                        "busy": s.busy,
                        "hasFloor": s.generated.is_some(),
                        "valid": valid,
                        "size": tapiti_ui::format::size_label(s.size).to_ascii_lowercase(),
                        "seed": s.seed,
                        "changedCount": s.changed.len(),
                        "view3d": s.view_3d,
                        "drawCalls3d": v.viewport_3d.draw_calls(),
                        "status": s.status,
                        "perfStatus": s.performance_status,
                        "fieldErrors": s.field_errors,
                    });
                }
            });
            out.to_string()
        })
    }

    pub(super) fn set_size_impl(index: u32) {
        LIVE.with(|live| {
            let l = live.borrow();
            let (Some(handle), Some(weak)) = (&l.handle, &l.view) else {
                return;
            };
            let weak = weak.clone();
            handle.update(|cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.state.set_size(Size::of_index(index as usize));
                    cx.notify();
                });
            });
        });
    }

    pub(super) fn set_param_impl(path: &str, value_json: &str) -> String {
        LIVE.with(|live| {
            let l = live.borrow();
            let (Some(handle), Some(weak)) = (&l.handle, &l.view) else {
                return "not ready".into();
            };
            let weak = weak.clone();
            let parsed = serde_json::from_str::<Value>(value_json);
            let mut err = String::new();
            handle.update(|cx| {
                let _ = weak.update(cx, |v, cx| match parsed {
                    Ok(val) => {
                        if let Err(e) = v.state.change_param(path, val) {
                            v.state.field_errors.insert(path.to_string(), e.clone());
                            err = e;
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        err = e.to_string();
                    }
                });
            });
            err
        })
    }

    pub(super) fn set_view_3d_impl(on: bool) {
        LIVE.with(|live| {
            let l = live.borrow();
            let (Some(handle), Some(weak)) = (&l.handle, &l.view) else {
                return;
            };
            let weak = weak.clone();
            handle.update(|cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.state.view_3d = on;
                    if !on {
                        v.viewport_3d.hide();
                    }
                    v.state.sync_permalink();
                    cx.notify();
                });
            });
        });
    }

    pub(super) fn run_bench_40_impl() {
        LIVE.with(|live| {
            let l = live.borrow();
            let (Some(handle), Some(weak)) = (&l.handle, &l.view) else {
                return;
            };
            let weak = weak.clone();
            handle.update(|cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.state.start_benchmark(BenchmarkKind::Forty);
                    cx.notify();
                });
            });
        });
    }
}

/// Launches the GPUI workbench in a single-threaded browser canvas.
///
/// # Errors
/// Returns a `JsValue` if initialization fails.
#[cfg_attr(
    not(target_family = "wasm"),
    expect(
        clippy::missing_const_for_fn,
        reason = "wasm32 implementation initializes the browser GPUI platform at runtime"
    )
)]
#[wasm_bindgen]
pub fn run_lab() -> Result<(), JsValue> {
    #[cfg(target_family = "wasm")]
    wasm_entry::run_lab_impl();
    Ok(())
}

/// Returns a JSON snapshot of the live GPUI workbench state for automated browser smoke tests.
#[must_use]
#[wasm_bindgen]
pub fn lab_state_json() -> String {
    #[cfg(target_family = "wasm")]
    {
        wasm_entry::state_json_impl()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        r#"{"ready":false}"#.into()
    }
}

/// Switches the active floor size (`1..=4`) from the automated test bridge.
#[cfg_attr(
    not(target_family = "wasm"),
    expect(
        clippy::missing_const_for_fn,
        reason = "wasm32 implementation mutates live GPUI workbench state"
    )
)]
#[wasm_bindgen]
pub fn lab_set_size(index: u32) {
    #[cfg(target_family = "wasm")]
    wasm_entry::set_size_impl(index);
    #[cfg(not(target_family = "wasm"))]
    let _ = index;
}

/// Sets a parameter by dot-path and JSON value, returning an error string if rejected.
#[cfg_attr(
    not(target_family = "wasm"),
    expect(
        clippy::missing_const_for_fn,
        reason = "wasm32 implementation mutates live GPUI workbench state"
    )
)]
#[must_use]
#[wasm_bindgen]
pub fn lab_set_param(path: &str, value_json: &str) -> String {
    #[cfg(target_family = "wasm")]
    {
        wasm_entry::set_param_impl(path, value_json)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let _ = (path, value_json);
        String::new()
    }
}

/// Toggles 2D Plan vs 3D View from the automated test bridge.
#[cfg_attr(
    not(target_family = "wasm"),
    expect(
        clippy::missing_const_for_fn,
        reason = "wasm32 implementation mutates live GPUI workbench state"
    )
)]
#[wasm_bindgen]
pub fn lab_set_view_3d(on: bool) {
    #[cfg(target_family = "wasm")]
    wasm_entry::set_view_3d_impl(on);
    #[cfg(not(target_family = "wasm"))]
    let _ = on;
}

/// Triggers the 40-floor benchmark from the automated test bridge.
#[cfg_attr(
    not(target_family = "wasm"),
    expect(
        clippy::missing_const_for_fn,
        reason = "wasm32 implementation mutates live GPUI workbench state"
    )
)]
#[wasm_bindgen]
pub fn lab_run_bench_40() {
    #[cfg(target_family = "wasm")]
    wasm_entry::run_bench_40_impl();
}
