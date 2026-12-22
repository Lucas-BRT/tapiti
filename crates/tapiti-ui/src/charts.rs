//! Compact GPUI charts for the Analysis tab: horizontal bars, column bars, walk diagram, and phase breakdown.

use gpui_kit::{Div, Hsla, IntoElement, ParentElement as _, Styled as _, div, px, relative};

#[derive(Clone, Debug)]
pub struct Bar {
    pub label: String,
    pub value: f64,
    pub color: Hsla,
}

impl Bar {
    #[must_use]
    pub fn new(label: impl Into<String>, value: f64, color: Hsla) -> Self {
        Self {
            label: label.into(),
            value,
            color,
        }
    }
}

/// Horizontal bar chart (room shapes, loop targets).
#[must_use]
pub fn hbars(bars: &[Bar], max_value: f64, track_bg: Hsla, text_color: Hsla, muted: Hsla) -> Div {
    let denom = max_value.max(1e-6);
    let mut root = div().flex().flex_col().gap(px(6.0)).w_full();
    for bar in bars {
        #[expect(clippy::cast_possible_truncation, reason = "bar ratio is in 0.0..=1.0")]
        let frac = (bar.value / denom).clamp(0.0, 1.0) as f32;
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .child(
                    div()
                        .w(px(110.0))
                        .text_xs()
                        .text_color(text_color)
                        .child(bar.label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(10.0))
                        .rounded(px(4.0))
                        .bg(track_bg)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(frac))
                                .rounded(px(4.0))
                                .bg(bar.color),
                        ),
                )
                .child(
                    div()
                        .w(px(34.0))
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{:.0}", bar.value)),
                ),
        );
    }
    root
}

/// Vertical column chart (doors per room).
#[must_use]
pub fn columns(bars: &[Bar], max_value: f64, height_px: f32, text_color: Hsla, muted: Hsla) -> Div {
    let denom = max_value.max(1e-6);
    let mut row = div()
        .flex()
        .items_end()
        .gap(px(8.0))
        .w_full()
        .h(px(height_px));
    for bar in bars {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "bar height fits in f32 pixels"
        )]
        let h = ((bar.value / denom).clamp(0.0, 1.0) * f64::from(height_px - 36.0)) as f32;
        row = row.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .gap(px(4.0))
                .h_full()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{:.0}", bar.value)),
                )
                .child(
                    div()
                        .w(px(26.0))
                        .h(px(h.max(3.0)))
                        .rounded_t(px(4.0))
                        .bg(bar.color),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(text_color)
                        .child(bar.label.clone()),
                ),
        );
    }
    row
}

/// Visual stepping stones from entrance to exit.
#[must_use]
pub fn walk(steps: usize, start_color: Hsla, end_color: Hsla, mid_color: Hsla) -> Div {
    let shown = steps.clamp(2, 18);
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .w_full()
        .py(px(6.0));
    for i in 0..shown {
        let color = if i == 0 {
            start_color
        } else if i + 1 == shown {
            end_color
        } else {
            mid_color
        };
        row = row.child(div().size(px(10.0)).rounded_full().bg(color));
        if i + 1 < shown {
            row = row.child(div().flex_1().h(px(2.0)).bg(mid_color));
        }
    }
    row
}

/// Stacked phase timing bar + legend.
#[must_use]
pub fn stacked(parts: &[Bar], muted: Hsla) -> Div {
    let total: f64 = parts.iter().map(|p| p.value).sum::<f64>().max(1e-6);
    let mut bar_row = div()
        .flex()
        .w_full()
        .h(px(12.0))
        .rounded(px(4.0))
        .overflow_hidden();
    let mut legend = div().flex().flex_wrap().gap(px(8.0)).pt(px(6.0));

    for part in parts {
        #[expect(clippy::cast_possible_truncation, reason = "fraction is in 0.0..=1.0")]
        let frac = (part.value / total).clamp(0.0, 1.0) as f32;
        if frac > 0.005 {
            bar_row = bar_row.child(div().h_full().w(relative(frac)).bg(part.color));
        }
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(div().size(px(8.0)).rounded(px(2.0)).bg(part.color))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{} {:.1}ms", part.label, part.value)),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .w_full()
        .child(bar_row)
        .child(legend)
}

#[must_use]
pub fn into_any(d: Div) -> impl IntoElement {
    d
}
