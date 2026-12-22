//! Shared GPUI workbench UI for Tapiti (native desktop and WebAssembly `/lab`).

pub mod analysis;
pub mod charts;
pub mod format;
pub mod history;
pub mod host;
pub mod map2d;
pub mod modals;
pub mod permalink;
pub mod pick;
pub mod state;
pub mod theme;
pub mod view;
pub mod view3d;
pub mod zip_store;

pub use host::{
    BenchmarkKind, ExplorerCard, ExportKind, GeneratedPayload, HostEvent, Timings, WorkbenchHost,
    export_bytes, timed,
};
pub use permalink::PermalinkState;
pub use view::WorkbenchView;

/// Initializes `gpui-kit` and `gpui-component` theme/state inside a GPUI `App`.
pub fn init(cx: &mut gpui_kit::App) {
    gpui_kit::init(cx);
}
