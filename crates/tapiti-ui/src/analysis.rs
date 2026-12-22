//! Analysis tab view: verdict, overview tiles, distribution charts, walk, phases, progression,
//! detailed metrics, generator log, and throughput benchmarks.

use crate::charts::{self, Bar};
use crate::format::{class_label, size_label, summary, translate_log, translate_violation};
use crate::host::{BenchmarkKind, GeneratedPayload};
use crate::state::WorkbenchState;
use crate::theme::{MapPalette, SHAPE_CLASSES};
use crate::view::WorkbenchView;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::{Context, Div, Hsla, IntoElement, ParentElement as _, Styled as _, div, px, rgb};

fn card(title: &str, pal: &MapPalette, body: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(pal.surface)
        .border_1()
        .border_color(pal.grid)
        .w_full()
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(pal.ink)
                .child(title.to_string()),
        )
        .child(body)
}

fn tile(value: String, title: &str, caption: &str, pal: &MapPalette) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .bg(pal.background)
        .border_1()
        .border_color(pal.grid)
        .child(
            div()
                .text_xl()
                .font_weight(gpui_kit::FontWeight::BOLD)
                .text_color(pal.ink)
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(pal.ink)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child(caption.to_string()),
        )
}

fn phase_name(name: &str) -> &str {
    match name {
        "rooms" => "Placing rooms",
        "candidates" => "Corridor search",
        "tree" => "Joining rooms",
        "β_max" => "Loop capacity",
        "cycles" => "Adding loops",
        "leaf chambers" => "Leaf chambers",
        "metrics" => "Measuring",
        "mesh" => "3D mesh",
        other => other,
    }
}

pub(crate) fn render_analysis(
    state: &WorkbenchState,
    pal: &MapPalette,
    show_all_numbers: bool,
    show_log: bool,
    cx: &Context<WorkbenchView>,
) -> Div {
    let mut col = div().flex().flex_col().gap(px(10.0)).w_full();
    let Some(map) = &state.generated else {
        col = col
            .child(
                div()
                    .text_sm()
                    .text_color(pal.muted)
                    .child("Generate a floor to inspect its topology and metrics."),
            )
            .child(benchmark_card(state, pal, cx));
        return col;
    };

    col = col
        .child(verdict_card(state, map, pal))
        .child(overview_card(map, pal))
        .child(shapes_and_doors_cards(map, pal))
        .child(loops_and_walk_cards(map, pal));

    if let Some(prog_card) = progression_card(map, pal) {
        col = col.child(prog_card);
    }
    if let Some(phases_card) = phases_card(map, pal) {
        col = col.child(phases_card);
    }

    col = col
        .child(all_numbers_card(map, pal, show_all_numbers, cx))
        .child(log_card(map, pal, show_log, cx))
        .child(benchmark_card(state, pal, cx));
    col
}

fn verdict_card(state: &WorkbenchState, map: &GeneratedPayload, pal: &MapPalette) -> Div {
    let mut body = div().flex().flex_col().gap(px(6.0));
    if map.violations.is_empty() {
        body = body
            .child(
                div()
                    .text_base()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(pal.success)
                    .child("Yes: every check passes"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .child("Every room is reachable, clearances hold, and door/corridor/progression rules pass."),
            );
    } else {
        body = body
            .child(
                div()
                    .text_base()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(pal.danger)
                    .child(format!(
                        "Not quite: {} rule(s) not met",
                        map.violations.len()
                    )),
            )
            .child(div().text_xs().text_color(pal.muted).child(format!(
                "Tried {} attempt(s) and kept the best floor:",
                map.draws
            )));
        for v in map.violations.iter().take(12) {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(pal.ink)
                    .child(format!("• {}", translate_violation(v))),
            );
        }
    }
    body = body.child(div().text_xs().text_color(pal.muted).child(format!(
        "{} size · seed {}",
        size_label(state.size),
        state.seed
    )));
    card("Does this floor work?", pal, body)
}

fn overview_card(map: &GeneratedPayload, pal: &MapPalette) -> Div {
    let m = &map.metrics;
    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(tile(
                    (m.rooms + m.leaf_chambers).to_string(),
                    "Rooms",
                    &format!("{} main, {} leaf", m.rooms, m.leaf_chambers),
                    pal,
                ))
                .child(tile(
                    m.edges.to_string(),
                    "Corridors",
                    "Graph segments",
                    pal,
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(tile(
                    m.beta.to_string(),
                    "Loops (β)",
                    "Independent cycles",
                    pal,
                ))
                .child(tile(
                    m.hops_to_exit
                        .map_or_else(|| "—".into(), |h| format!("{h:.0}")),
                    "Hops to exit",
                    "Shortest path",
                    pal,
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(tile(
                    m.leaves.to_string(),
                    "One-door rooms",
                    "Dead ends + roles",
                    pal,
                ))
                .child(tile(
                    format!("{:.1} ms", map.timings.total()),
                    "Build time",
                    &format!("{} attempt(s)", map.draws),
                    pal,
                )),
        );
    card("At a glance", pal, body)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "room counts fit well inside exact f64 range"
)]
fn shapes_and_doors_cards(map: &GeneratedPayload, pal: &MapPalette) -> Div {
    let m = &map.metrics;
    let shape_bars: Vec<Bar> = SHAPE_CLASSES
        .iter()
        .filter_map(|cls| {
            let n = *m.by_class.get(*cls)?;
            Some(Bar::new(class_label(cls), n as f64, pal.shape(cls)))
        })
        .collect();
    let max_shape = shape_bars.iter().map(|b| b.value).fold(1.0, f64::max);

    let mut counts = [0usize; 5];
    for room in map.floor.rooms.iter().filter(|r| r.alive) {
        counts[room.used.len().min(4)] += 1;
    }
    let labels = ["0", "1", "2", "3", "4+"];
    let door_bars: Vec<Bar> = counts
        .iter()
        .enumerate()
        .filter(|(i, n)| *i > 0 || **n > 0)
        .map(|(i, n)| {
            let color = match i {
                1 => pal.warning,
                2 => pal.accent,
                _ => pal.success,
            };
            Bar::new(labels[i], *n as f64, color)
        })
        .collect();
    let max_door = door_bars.iter().map(|b| b.value).fold(1.0, f64::max);

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(card(
            "Rooms by shape",
            pal,
            charts::hbars(&shape_bars, max_shape, pal.background, pal.ink, pal.muted),
        ))
        .child(card(
            "Doors per room",
            pal,
            charts::columns(&door_bars, max_door, 124.0, pal.ink, pal.muted),
        ))
}

fn loops_and_walk_cards(map: &GeneratedPayload, pal: &MapPalette) -> Div {
    let m = &map.metrics;
    let max_beta = f64::from(m.beta.max(m.beta_target).max(m.beta_max).max(1));
    let loop_bars = [
        Bar::new("This floor", f64::from(m.beta), pal.accent),
        Bar::new("Aimed for", f64::from(m.beta_target), pal.success),
        Bar::new("Room for", f64::from(m.beta_max), pal.corridor),
    ];

    let walk_body = m.hops_to_exit.map_or_else(
        || {
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("No entrance/exit walk on this floor.")
        },
        |hops| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "hop count is non-negative"
            )]
            let steps = hops.round() as usize;
            let routes = m
                .routes_to_exit
                .map_or_else(|| "—".into(), |r| format!("{r} independent route(s)"));
            let geo = m
                .geometric_path_to_exit
                .map_or_else(|| "—".into(), |l| format!("{l:.0} px"));
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(charts::walk(steps, pal.success, pal.accent, pal.corridor))
                .child(div().text_xs().text_color(pal.ink).child(format!(
                    "{hops:.0} rooms · {routes} · {geo} · diameter {:.0}",
                    m.diameter
                )))
        },
    );

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(card(
            "Ways around: loops",
            pal,
            charts::hbars(&loop_bars, max_beta, pal.background, pal.ink, pal.muted),
        ))
        .child(card("From entrance to exit", pal, walk_body))
}

fn progression_card(map: &GeneratedPayload, pal: &MapPalette) -> Option<Div> {
    let prog = map.floor.progression.as_ref()?;
    let mut body = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .flex()
            .gap(px(6.0))
            .child(tile(prog.zones.len().to_string(), "Zones", "By depth", pal))
            .child(tile(
                prog.locks.len().to_string(),
                "Locks",
                "Key-gated bridges",
                pal,
            )),
    );
    for z in &prog.zones {
        body = body.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child(format!("{}: {} room(s)", z.name, z.room_count)),
        );
    }
    for lock in &prog.locks {
        body = body.child(div().text_xs().text_color(pal.ink).child(format!(
            "Lock #{}: edge {}, key in room #{} (gates {} room(s))",
            lock.id,
            lock.edge_id,
            lock.key_room,
            lock.gated_rooms.len()
        )));
    }
    Some(card("Progression", pal, body))
}

fn phases_card(map: &GeneratedPayload, pal: &MapPalette) -> Option<Div> {
    if map.floor.phases.is_empty() {
        return None;
    }
    let palette: [Hsla; 6] = [
        pal.accent,
        pal.success,
        pal.warning,
        rgb(0x009b_78d1).into(),
        rgb(0x0029_a89a).into(),
        pal.pinned_gold,
    ];
    let parts: Vec<Bar> = map
        .floor
        .phases
        .iter()
        .map(|(name, ms)| (name.as_str(), *ms))
        .chain([("metrics", map.timings.metrics), ("mesh", map.timings.mesh)])
        .enumerate()
        .map(|(i, (name, ms))| Bar::new(phase_name(name), ms, palette[i % palette.len()]))
        .collect();
    Some(card(
        "Where the time went",
        pal,
        charts::stacked(&parts, pal.muted),
    ))
}

fn all_numbers_card(
    map: &GeneratedPayload,
    pal: &MapPalette,
    open: bool,
    cx: &Context<WorkbenchView>,
) -> Div {
    let m = &map.metrics;
    let toggle = Button::new("toggle-all-numbers")
        .ghost()
        .small()
        .label(if open {
            "▾ All numbers"
        } else {
            "▸ All numbers"
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_all_numbers = !this.show_all_numbers;
            cx.notify();
        }));
    let mut box_div = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(pal.surface)
        .border_1()
        .border_color(pal.grid)
        .child(toggle);
    if open {
        let rows: [(&str, String); 13] = [
            ("Main rooms", m.rooms.to_string()),
            ("Leaf chambers", m.leaf_chambers.to_string()),
            ("T/X junctions", m.junctions.to_string()),
            ("Corridor segments", m.edges.to_string()),
            (
                "Cycles β / target / max",
                format!("{} / {} / {}", m.beta, m.beta_target, m.beta_max),
            ),
            ("Density δ", format!("{:.2}", m.delta)),
            ("Mean degree", format!("{:.2}", m.mean_degree)),
            (
                "Bridges",
                format!("{} ({:.0}%)", m.bridges, m.bridge_share * 100.0),
            ),
            ("Articulations", m.articulations.to_string()),
            (
                "Shortest cycle",
                m.cycle_girth.map_or_else(|| "—".into(), |v| v.to_string()),
            ),
            (
                "Side branches / depth",
                format!("{} / {}", m.side_branches, m.deepest_branch),
            ),
            ("Max node degree", m.max_node_degree.to_string()),
            ("Connectivity λ₂", format!("{:.3}", m.lambda2)),
        ];
        for (k, v) in rows {
            box_div = box_div.child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(pal.muted).child(k))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(pal.ink)
                            .child(v),
                    ),
            );
        }
        box_div = box_div.child(div().text_xs().text_color(pal.muted).child(summary(map)));
    }
    box_div
}

fn log_card(
    map: &GeneratedPayload,
    pal: &MapPalette,
    open: bool,
    cx: &Context<WorkbenchView>,
) -> Div {
    let mut box_div = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(pal.surface)
        .border_1()
        .border_color(pal.grid);
    if map.floor.log.is_empty() {
        return box_div.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("Generator log: clean (no fallback notes)."),
        );
    }
    box_div = box_div.child(
        Button::new("toggle-gen-log")
            .ghost()
            .small()
            .label(if open {
                format!("▾ Generator log ({})", map.floor.log.len())
            } else {
                format!("▸ Generator log ({})", map.floor.log.len())
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_log = !this.show_log;
                cx.notify();
            })),
    );
    if open {
        for line in &map.floor.log {
            box_div = box_div.child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .child(translate_log(line)),
            );
        }
    }
    box_div
}

fn benchmark_card(state: &WorkbenchState, pal: &MapPalette, cx: &Context<WorkbenchView>) -> Div {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child("Benchmark generator throughput on the selected size defaults."),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .child(
                    Button::new("bench-40")
                        .small()
                        .disabled(state.busy)
                        .label("Measure 40 floors")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.start_benchmark(BenchmarkKind::Forty);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("bench-800")
                        .small()
                        .disabled(state.busy)
                        .label("Batch of 800")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.start_benchmark(BenchmarkKind::Batch);
                            cx.notify();
                        })),
                ),
        );
    if let Some(status) = &state.performance_status {
        body = body.child(div().text_xs().text_color(pal.ink).child(status.clone()));
    }
    card("Generator speed", pal, body)
}
