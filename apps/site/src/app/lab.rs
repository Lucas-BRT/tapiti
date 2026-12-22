//! Full-bleed host page for the GPUI WebAssembly `/lab` workbench.
//!
//! Landing (`/`) and documentation (`/docs/*`) remain server-rendered Topcoat HTML;
//! `/lab` boots `apps/lab-web` (`tapiti_lab.wasm`) so Desktop and Web share one GPUI codebase.

use crate::app::docs;
use topcoat::{
    Result,
    asset::asset,
    context::Cx,
    l10n::fluent::messages,
    metadata::Metadata,
    router::{href, page},
    view::{View, view},
};

messages!("{mod}/l10n/{locale}.ftl");

#[page(
    with(Metadata::new()
        .title("Lab")
        .description(
            "Interactive Tapiti dungeon workbench running in your browser via GPUI and WebAssembly. Share permalinks, explore seeds, inspect 3D views, and export to SVG, PNG, glTF, OBJ, Tiled, and LDtk.",
        ))
)]
pub(crate) async fn page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <link rel="stylesheet" href=(asset!("assets/lab/lab-host.css"))>
        <div id="lab-root" class="lab-root">
            <h1 class="sr-only">(t!(lab_title))</h1>
            <canvas id="tapiti-3d-canvas" class="lab-3d-canvas" aria-hidden="true"></canvas>
            <div id="lab-loading" class="lab-loading" role="status" aria-live="polite">
                <p id="lab-loading-text">(t!(lab_loading))</p>
                <div class="lab-progress" aria-hidden="true">
                    <div id="lab-progress-bar" class="lab-progress-bar"></div>
                </div>
                <a class="lab-loading-back" href=(href!(docs::_page::page))>
                    (t!(lab_back_docs))
                </a>
            </div>
            <noscript>
                <div class="lab-noscript">
                    <p>(t!(lab_noscript))</p>
                    <p><a href=(href!(docs::_page::page))>(t!(lab_back_docs))</a></p>
                </div>
            </noscript>
        </div>
        <script type="module" src=(asset!("assets/lab/lab-boot.js"))></script>
    })
}
