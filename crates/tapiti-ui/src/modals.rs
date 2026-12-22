//! Modal overlay panels: Seed Explorer, History & Favorites, JSON Editor, and Shortcuts.

use crate::map2d::{self, Overlays, Xf};
use crate::state::{ActiveModal, EXPLORER_BATCH_SIZE, WorkbenchState};
use crate::theme::MapPalette;
use crate::view::WorkbenchView;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px, rgba,
};

fn modal_shell(
    title: &str,
    width_px: f32,
    pal: &MapPalette,
    body: impl IntoElement,
    cx: &Context<WorkbenchView>,
) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0000_0099))
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(width_px))
                .max_h(px(640.0))
                .rounded(px(10.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.grid)
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(pal.ink)
                                .child(title.to_string()),
                        )
                        .child(
                            Button::new("modal-close")
                                .ghost()
                                .small()
                                .label("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.modal = ActiveModal::None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(body),
        )
}

pub(crate) fn render_modal(
    view: &WorkbenchView,
    pal: &MapPalette,
    cx: &Context<WorkbenchView>,
) -> Option<Div> {
    match view.state.modal {
        ActiveModal::None => None,
        ActiveModal::Explorer => Some(render_explorer(&view.state, pal, cx)),
        ActiveModal::History => Some(render_history(&view.state, pal, cx)),
        ActiveModal::JsonEditor => Some(render_json_editor(view, pal, cx)),
        ActiveModal::Shortcuts => Some(render_shortcuts(pal, cx)),
    }
}

fn stepper_filter(
    id: &'static str,
    label: &str,
    value: impl std::fmt::Display,
    pal: &MapPalette,
    on_dec: impl Fn(&mut WorkbenchView) + 'static,
    on_inc: impl Fn(&mut WorkbenchView) + 'static,
    cx: &Context<WorkbenchView>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child(label.to_string()),
        )
        .child(
            Button::new((id, 0u32))
                .xsmall()
                .label("−")
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_dec(this);
                    cx.notify();
                })),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(pal.ink)
                .min_w(px(20.0))
                .child(value.to_string()),
        )
        .child(
            Button::new((id, 1u32))
                .xsmall()
                .label("+")
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_inc(this);
                    cx.notify();
                })),
        )
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative Seed Explorer contact-sheet modal"
)]
fn render_explorer(state: &WorkbenchState, pal: &MapPalette, cx: &Context<WorkbenchView>) -> Div {
    let controls = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(12.0))
        .child(stepper_filter(
            "exp-routes",
            "Min routes:",
            state.explorer_min_routes,
            pal,
            |v| v.state.explorer_min_routes = v.state.explorer_min_routes.saturating_sub(1),
            |v| v.state.explorer_min_routes = (v.state.explorer_min_routes + 1).min(8),
            cx,
        ))
        .child(stepper_filter(
            "exp-hops",
            "Min hops:",
            state.explorer_min_hops,
            pal,
            |v| v.state.explorer_min_hops = v.state.explorer_min_hops.saturating_sub(1),
            |v| v.state.explorer_min_hops = (v.state.explorer_min_hops + 1).min(50),
            cx,
        ))
        .child(stepper_filter(
            "exp-beta",
            "Min β:",
            state.explorer_min_beta,
            pal,
            |v| v.state.explorer_min_beta = v.state.explorer_min_beta.saturating_sub(1),
            |v| v.state.explorer_min_beta = (v.state.explorer_min_beta + 1).min(50),
            cx,
        ))
        .child(
            Button::new("exp-next-batch")
                .primary()
                .small()
                .disabled(state.explorer_busy)
                .label(if state.explorer_busy {
                    "Generating…"
                } else {
                    "Next 12 seeds"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = this
                        .state
                        .explorer_cursor
                        .saturating_add(EXPLORER_BATCH_SIZE);
                    this.state.launch_explorer(next);
                    cx.notify();
                })),
        );

    let filtered: Vec<_> = state
        .explorer_cards
        .iter()
        .filter(|c| {
            c.metrics.routes_to_exit.unwrap_or(0) >= state.explorer_min_routes
                && c.metrics.hops_to_exit.unwrap_or(0.0) >= f64::from(state.explorer_min_hops)
                && c.metrics.beta >= state.explorer_min_beta
        })
        .collect();

    let mut grid = div()
        .id("explorer-scroll")
        .flex()
        .flex_wrap()
        .gap(px(10.0))
        .max_h(px(480.0))
        .overflow_y_scroll();

    if filtered.is_empty() && !state.explorer_busy {
        grid = grid.child(
            div()
                .text_sm()
                .text_color(pal.muted)
                .child("No seeds in this batch match the active filters."),
        );
    }

    let thumb_overlays = Overlays {
        cells: false,
        labels: false,
        ports: false,
        pairs: false,
        candidates: false,
        legend: false,
    };

    for card in filtered {
        let seed = card.seed;
        let floor = card.floor.clone();
        let pal_copy = *pal;
        let hops = card
            .metrics
            .hops_to_exit
            .map_or_else(|| "—".into(), |h| format!("{h:.0}"));
        let routes = card
            .metrics
            .routes_to_exit
            .map_or_else(|| "—".into(), |r| r.to_string());
        let title_color = if card.valid { pal.ink } else { pal.danger };
        let title = if card.valid {
            format!("Seed #{seed}")
        } else {
            format!("Seed #{seed} !")
        };

        grid = grid.child(
            div()
                .id(("exp-card", u64::from(seed)))
                .flex()
                .flex_col()
                .w(px(200.0))
                .p(px(6.0))
                .gap(px(4.0))
                .rounded(px(6.0))
                .bg(pal.background)
                .border_1()
                .border_color(pal.grid)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.state.set_seed(seed);
                    this.sync_seed_input(window, cx);
                    this.state.modal = ActiveModal::None;
                    cx.notify();
                }))
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            if let (Some(&x0), Some(&x1), Some(&y0), Some(&y1)) = (
                                floor.grid_x.first(),
                                floor.grid_x.last(),
                                floor.grid_y.first(),
                                floor.grid_y.last(),
                            ) {
                                let xf = Xf::new(bounds, [x0, y0], [x1, y1], 1.0, [0.0, 0.0]);
                                map2d::paint_floor(
                                    window,
                                    cx,
                                    &xf,
                                    &floor,
                                    thumb_overlays,
                                    &pal_copy,
                                );
                            }
                        },
                    )
                    .w(px(186.0))
                    .h(px(124.0)),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(title_color)
                        .child(title),
                )
                .child(div().text_xs().text_color(pal.muted).child(format!(
                    "{} rooms · β {} · hops {hops} · routes {routes}",
                    card.metrics.rooms + card.metrics.leaf_chambers,
                    card.metrics.beta
                ))),
        );
    }

    let body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(controls)
        .child(grid);
    modal_shell("Seed Explorer", 880.0, pal, body, cx)
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative History & Favorites modal"
)]
fn render_history(state: &WorkbenchState, pal: &MapPalette, cx: &Context<WorkbenchView>) -> Div {
    let mut recent = div().flex().flex_wrap().gap(px(6.0));
    if state.history.recent_seeds.is_empty() {
        recent = recent.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("No recent seeds yet."),
        );
    } else {
        for &seed in &state.history.recent_seeds {
            recent = recent.child(
                Button::new(("recent-seed", u64::from(seed)))
                    .xsmall()
                    .label(format!("#{seed}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.state.set_seed(seed);
                        this.sync_seed_input(window, cx);
                        this.state.modal = ActiveModal::None;
                        cx.notify();
                    })),
            );
        }
    }

    let mut favs = div()
        .id("favs-scroll")
        .flex()
        .flex_col()
        .gap(px(6.0))
        .max_h(px(280.0))
        .overflow_y_scroll();
    if state.history.favorites.is_empty() {
        favs = favs.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("Click ★ Save current to store a seed and parameter configuration."),
        );
    } else {
        for (idx, fav) in state.history.favorites.iter().enumerate() {
            let fav_clone = fav.clone();
            favs = favs.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        Button::new(("load-fav", idx))
                            .small()
                            .label(fav.name.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.state.apply_favorite(&fav_clone);
                                this.sync_all_inputs(window, cx);
                                this.state.modal = ActiveModal::None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("del-fav", idx))
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.remove_favorite(idx);
                                cx.notify();
                            })),
                    ),
            );
        }
    }

    let body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(pal.ink)
                        .child("Recent seeds"),
                )
                .child(
                    Button::new("hist-save-fav")
                        .primary()
                        .xsmall()
                        .label("★ Save current")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.save_favorite();
                            cx.notify();
                        })),
                ),
        )
        .child(recent)
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(pal.ink)
                .child("Favorites"),
        )
        .child(favs);

    modal_shell("History & Favorites", 440.0, pal, body, cx)
}

fn render_json_editor(view: &WorkbenchView, pal: &MapPalette, cx: &Context<WorkbenchView>) -> Div {
    let mut body =
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(div().text_xs().text_color(pal.muted).child(
                "Paste or edit a full Λ (or { size, seed, params } export) and click Apply.",
            ))
            .child(
                div()
                    .h(px(360.0))
                    .w_full()
                    .child(Textarea::new(&view.json_input).h_full()),
            );
    if let Some(err) = &view.state.json_error {
        body = body.child(div().text_xs().text_color(pal.danger).child(err.clone()));
    }
    body = body.child(
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(
                Button::new("json-open-file")
                    .small()
                    .label("Open file…")
                    .on_click(cx.listener(|this, _, _, _| {
                        this.state.host.request_open_json();
                    })),
            )
            .child(
                Button::new("json-apply")
                    .primary()
                    .small()
                    .label("Apply Λ")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let text = this.json_input.read(cx).value().to_string();
                        if this.state.import_json_str(&text, None) {
                            this.sync_all_inputs(window, cx);
                            this.state.modal = ActiveModal::None;
                        }
                        cx.notify();
                    })),
            ),
    );
    modal_shell("JSON Editor / Import Λ", 560.0, pal, body, cx)
}

fn render_shortcuts(pal: &MapPalette, cx: &Context<WorkbenchView>) -> Div {
    let lines = [
        "Alt+1–4: switch floor size · Alt+R: random seed · Alt+B: toggle sidebar",
        "Alt+Left / Right: previous / next seed",
        "Ctrl+Z / Ctrl+Shift+Z: undo / redo",
        "Esc: cancel active generation or close modal",
        "2D Plan: drag pans · wheel zooms · double-click fits · drag pin moves · right-click removes pin/zone",
        "3D View: drag orbits/looks · right-drag pans · wheel zooms · WASD walks · click minimap to jump",
    ];
    let mut body = div().flex().flex_col().gap(px(6.0));
    for line in lines {
        body = body.child(div().text_sm().text_color(pal.ink).child(line));
    }
    modal_shell("Keyboard Shortcuts", 460.0, pal, body, cx)
}
