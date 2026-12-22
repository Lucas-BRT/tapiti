//! Root GPUI `WorkbenchView` combining Top Bar, 2D/3D Viewport, Side Panel, Bottom Bar, and Modals.

use crate::analysis::render_analysis;
use crate::format::{get_path, json_value_text, size_label};
use crate::host::{ExportKind, WorkbenchHost};
use crate::map2d::{self, MapTool, Xf};
use crate::modals::render_modal;
use crate::pick::map_object_at;
use crate::state::{ActiveModal, Experiment, Tab, ThemeChoice, WorkbenchState};
use crate::theme::{MapPalette, SHAPE_CLASSES};
use crate::view3d::{CameraMode, FrameRequest, Viewport3d, WalkInput, pack_uniforms};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tab::{Tab as UiTab, TabBar};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Render, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, canvas, div, img, px, rgba, transparent_black,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tapiti_core::params::{Layout, Size};
use tapiti_mesh::{MaterialBiome, TextureResolution};
use tapiti_schema::{FieldKind, FieldTier, ParamField};
use web_time::Instant;

pub struct WorkbenchView {
    pub state: WorkbenchState,
    pub viewport_3d: Viewport3d,
    pub(crate) seed_input: Entity<InputState>,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) json_input: Entity<TextareaState>,
    param_inputs: HashMap<String, Entity<InputState>>,
    param_sliders: HashMap<String, Entity<SliderState>>,
    focus_handle: FocusHandle,
    walk_input: WalkInput,
    last_frame_at: Instant,
    last_3d_interaction_at: Instant,
    last_viewport_bounds: Option<Bounds<Pixels>>,
    last_minimap_bounds: Option<Bounds<Pixels>>,
    drag_active: Option<(MouseButton, Point<Pixels>)>,
    pub(crate) show_all_numbers: bool,
    pub(crate) show_log: bool,
    _subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for WorkbenchView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkbenchView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Focusable for WorkbenchView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkbenchView {
    pub fn new(host: Arc<dyn WorkbenchHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = WorkbenchState::new(host);
        let seed_str = state.seed.to_string();
        let json_str = state.json_text.clone();
        let current = serde_json::to_value(&state.params).unwrap_or(Value::Null);

        let seed_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Seed")
                .default_value(seed_str)
        });
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search parameters…"));
        let json_input = cx.new(|cx| TextareaState::new(window, cx).default_value(json_str));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &seed_input,
            window,
            |this, input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let raw = input.read(cx).value().to_string();
                    if let Ok(seed) = raw.trim().parse::<u32>() {
                        this.state.set_seed(seed);
                    } else {
                        this.state.status = "Seed must be an integer 0..4294967295.".into();
                    }
                    this.sync_seed_input(window, cx);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &search_input,
            window,
            |this, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.state.filter = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        let (param_inputs, param_sliders) =
            Self::build_param_controls(&state, &current, &mut subscriptions, window, cx);

        let focus_handle = cx.focus_handle();
        subscriptions.push(cx.on_blur(&focus_handle, window, |this, _, _| {
            this.walk_input.clear();
        }));
        let view = Self {
            state,
            viewport_3d: Viewport3d::new(),
            seed_input,
            search_input,
            json_input,
            param_inputs,
            param_sliders,
            focus_handle,
            walk_input: WalkInput::default(),
            last_frame_at: Instant::now(),
            last_3d_interaction_at: Instant::now(),
            last_viewport_bounds: None,
            last_minimap_bounds: None,
            drag_active: None,
            show_all_numbers: false,
            show_log: false,
            _subscriptions: subscriptions,
        };
        apply_gpui_theme(view.state.theme, window, cx);
        view
    }

    fn build_param_controls(
        state: &WorkbenchState,
        current: &Value,
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        HashMap<String, Entity<InputState>>,
        HashMap<String, Entity<SliderState>>,
    ) {
        let mut param_inputs = HashMap::new();
        let mut param_sliders = HashMap::new();
        for group in &state.groups {
            for field in &group.fields {
                if !matches!(
                    field.kind,
                    FieldKind::Number { .. } | FieldKind::OptionalNumber { .. }
                ) {
                    continue;
                }
                let initial_num = get_path(current, &field.path).and_then(Value::as_f64);
                let initial = initial_num.map_or_else(String::new, format_num);
                let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                let path = field.path.clone();
                let kind = field.kind.clone();
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this, inp, ev: &InputEvent, window, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                            this.commit_number_field(&path, &kind, inp, window, cx);
                        }
                    },
                ));
                param_inputs.insert(field.path.clone(), input);

                if let FieldKind::Number { min, max, integer } = field.kind
                    && min.is_finite()
                    && max.is_finite()
                    && max > min
                {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "schema parameter slider bounds fit in f32"
                    )]
                    let (lo, hi, cur_f32) = (
                        min as f32,
                        max as f32,
                        initial_num.unwrap_or(min).clamp(min, max) as f32,
                    );
                    let step = if integer {
                        1.0
                    } else {
                        ((hi - lo) / 100.0).clamp(0.01, 1.0)
                    };
                    let slider = cx.new(|_| {
                        SliderState::new()
                            .min(lo)
                            .max(hi)
                            .step(step)
                            .default_value(cur_f32)
                    });
                    let s_path = field.path.clone();
                    subscriptions.push(cx.subscribe_in(
                        &slider,
                        window,
                        move |this, _, ev: &SliderEvent, window, cx| {
                            let (SliderEvent::Change(val) | SliderEvent::Release(val)) = ev;
                            let raw_f64 = f64::from(val.end()).clamp(min, max);
                            let json_val = if integer {
                                #[expect(
                                    clippy::cast_possible_truncation,
                                    reason = "integer slider value fits in i64"
                                )]
                                let rounded = raw_f64.round() as i64;
                                json!(rounded)
                            } else {
                                let snapped = (raw_f64 * 1000.0).round() / 1000.0;
                                json!(snapped)
                            };
                            if this.state.change_param(&s_path, json_val).is_ok() {
                                this.sync_number_input(&s_path, window, cx);
                                cx.notify();
                            }
                        },
                    ));
                    param_sliders.insert(field.path.clone(), slider);
                }
            }
        }
        (param_inputs, param_sliders)
    }

    fn commit_number_field(
        &mut self,
        path: &str,
        kind: &FieldKind,
        inp: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = inp.read(cx).value().trim().to_string();
        let next = match kind {
            FieldKind::Number { min, max, integer } => match raw.parse::<f64>() {
                Ok(v) if v.is_finite() && v >= *min && v <= *max => {
                    if *integer {
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "schema integer bounds fit in i64"
                        )]
                        let rounded = v.round() as i64;
                        Ok(json!(rounded))
                    } else {
                        Ok(json!(v))
                    }
                }
                _ => Err(format!("Must be between {min} and {max}.")),
            },
            FieldKind::OptionalNumber { min, max } => {
                if raw.is_empty() || raw == "∞" || raw.eq_ignore_ascii_case("inf") {
                    Ok(Value::Null)
                } else {
                    match raw.parse::<f64>() {
                        Ok(v) if v.is_finite() && v >= *min && v <= *max => Ok(json!(v)),
                        _ => Err(format!("Must be between {min} and {max} (or blank for ∞).")),
                    }
                }
            }
            _ => return,
        };
        match next.and_then(|val| self.state.change_param(path, val)) {
            Ok(()) => self.sync_all_inputs(window, cx),
            Err(err) => {
                self.state.field_errors.insert(path.to_string(), err);
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_seed_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.state.seed.to_string();
        self.seed_input.update(cx, |inp, cx| {
            if inp.value().as_ref() != text {
                inp.set_value(text, window, cx);
            }
        });
    }

    fn sync_number_input(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = serde_json::to_value(&self.state.params).unwrap_or(Value::Null);
        let formatted = get_path(&current, path)
            .and_then(Value::as_f64)
            .map_or_else(String::new, format_num);
        if let Some(entity) = self.param_inputs.get(path) {
            entity.update(cx, |inp, cx| {
                if inp.value().as_ref() != formatted {
                    inp.set_value(formatted, window, cx);
                }
            });
        }
    }

    pub(crate) fn sync_all_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_seed_input(window, cx);
        let json_text = self.state.json_text.clone();
        self.json_input.update(cx, |inp, cx| {
            if inp.value().as_ref() != json_text {
                inp.set_value(json_text, window, cx);
            }
        });
        let current = serde_json::to_value(&self.state.params).unwrap_or(Value::Null);
        for (path, entity) in &self.param_inputs {
            let num = get_path(&current, path).and_then(Value::as_f64);
            let formatted = num.map_or_else(String::new, format_num);
            entity.update(cx, |inp, cx| {
                if inp.value().as_ref() != formatted {
                    inp.set_value(formatted, window, cx);
                }
            });
            if let (Some(val), Some(slider)) = (num, self.param_sliders.get(path)) {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "parameter value fits in f32 slider range"
                )]
                let v32 = val as f32;
                slider.update(cx, |st, cx| {
                    if (st.value().end() - v32).abs() > 1e-4 {
                        st.set_value(v32, window, cx);
                    }
                });
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "escape" {
            if self.state.modal != ActiveModal::None {
                self.state.modal = ActiveModal::None;
                cx.notify();
            } else if self.state.busy {
                self.state.cancel_generation();
                cx.notify();
            }
            return;
        }
        if mods.alt && !mods.control && !mods.platform {
            match key {
                "1" => self.set_size_and_sync(Size::Small, window, cx),
                "2" => self.set_size_and_sync(Size::Medium, window, cx),
                "3" => self.set_size_and_sync(Size::Large, window, cx),
                "4" => self.set_size_and_sync(Size::Huge, window, cx),
                "r" => {
                    self.state.random_seed();
                    self.sync_seed_input(window, cx);
                    cx.notify();
                }
                "b" => {
                    self.state.sidebar_open = !self.state.sidebar_open;
                    cx.notify();
                }
                "left" => {
                    self.state.set_seed(self.state.seed.saturating_sub(1));
                    self.sync_seed_input(window, cx);
                    cx.notify();
                }
                "right" => {
                    self.state.set_seed(self.state.seed.saturating_add(1));
                    self.sync_seed_input(window, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if (mods.control || mods.platform) && !mods.alt {
            match key {
                "z" if mods.shift => {
                    self.state.redo();
                    self.sync_all_inputs(window, cx);
                    cx.notify();
                }
                "y" => {
                    self.state.redo();
                    self.sync_all_inputs(window, cx);
                    cx.notify();
                }
                "z" => {
                    self.state.undo();
                    self.sync_all_inputs(window, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if self.state.view_3d
            && self.state.camera_3d.mode == CameraMode::Walk
            && self.state.modal == ActiveModal::None
            && !mods.control
            && !mods.platform
            && !mods.alt
        {
            self.walk_input.sprint = mods.shift;
            if self.walk_input.set_key(key, true) {
                cx.notify();
            }
        }
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.walk_input.sprint = event.keystroke.modifiers.shift;
        if self.walk_input.set_key(event.keystroke.key.as_str(), false) {
            cx.notify();
        }
    }

    const fn handle_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.walk_input.sprint = event.modifiers.shift;
    }

    fn set_size_and_sync(&mut self, size: Size, window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_size(size);
        self.sync_all_inputs(window, cx);
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.theme = match self.state.theme {
            ThemeChoice::Dark => ThemeChoice::Light,
            ThemeChoice::Light => ThemeChoice::Dark,
        };
        apply_gpui_theme(self.state.theme, window, cx);
        cx.notify();
    }

    fn zoom_at(&mut self, anchor: Point<Pixels>, factor: f64) {
        let Some(bounds) = self.last_viewport_bounds else {
            return;
        };
        let Some((min, max)) = self.state.map_bounds() else {
            return;
        };
        let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
        let world = xf.to_world(anchor);
        let next = (self.state.zoom * factor).clamp(0.3, 20.0);
        if (next - self.state.zoom).abs() < 1e-9 {
            return;
        }
        self.state.zoom = next;
        let moved = Xf::new(bounds, min, max, self.state.zoom, self.state.pan).to_world(anchor);
        self.state.pan[0] += world[0] - moved[0];
        self.state.pan[1] += world[1] - moved[1];
    }

    fn on_viewport_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if self.state.view_3d
            && event.button == MouseButton::Left
            && let Some(mb) = self.last_minimap_bounds
            && mb.contains(&event.position)
            && let Some((min, max)) = self.state.map_bounds()
            && let Some(gen_map) = &self.state.generated
        {
            let xf = Xf::new(mb, min, max, 1.0, [0.0, 0.0]);
            self.state
                .camera_3d
                .teleport_to(xf.to_world(event.position), &gen_map.mesh);
            self.last_3d_interaction_at = Instant::now();
            cx.notify();
            return;
        }
        if !self.state.view_3d
            && event.button == MouseButton::Right
            && let Some(bounds) = self.last_viewport_bounds
            && let Some((min, max)) = self.state.map_bounds()
        {
            let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
            if self.state.remove_constraint_at(xf.to_world(event.position)) {
                self.sync_all_inputs(window, cx);
                cx.notify();
                return;
            }
        }
        if !self.state.view_3d && event.click_count >= 2 && event.button == MouseButton::Left {
            self.state.zoom = 1.0;
            self.state.pan = [0.0, 0.0];
            cx.notify();
            return;
        }
        if !self.state.view_3d
            && event.button == MouseButton::Left
            && let Some(bounds) = self.last_viewport_bounds
            && let Some((min, max)) = self.state.map_bounds()
        {
            let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
            let world = xf.to_world(event.position);
            if let Some(pin_idx) = self.state.pinned_room_at(world)
                && matches!(self.state.map_tool, MapTool::Inspect | MapTool::PinRoom)
            {
                self.state.begin_drag_pinned_room(pin_idx);
                self.drag_active = Some((event.button, event.position));
                cx.notify();
                return;
            }
            match self.state.map_tool {
                MapTool::PinRoom => {
                    self.state.pin_room_at(world);
                    self.sync_all_inputs(window, cx);
                    cx.notify();
                    return;
                }
                MapTool::ForbiddenZone => {
                    self.state.forbid_drag = Some(world);
                    self.drag_active = Some((event.button, event.position));
                    cx.notify();
                    return;
                }
                MapTool::Inspect => {}
            }
        }
        self.drag_active = Some((event.button, event.position));
    }

    fn on_viewport_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((btn, prev)) = self.drag_active {
            if event.pressed_button.is_none() {
                self.drag_active = None;
                return;
            }
            let dx = f32::from(event.position.x - prev.x);
            let dy = f32::from(event.position.y - prev.y);
            self.drag_active = Some((btn, event.position));
            if self.state.view_3d {
                self.state.camera_3d.auto_walk = false;
                self.state
                    .camera_3d
                    .orbit_drag(dx, dy, btn == MouseButton::Right);
                self.last_3d_interaction_at = Instant::now();
                cx.notify();
                return;
            }
            if let Some(pin_idx) = self.state.dragging_pin
                && let Some(bounds) = self.last_viewport_bounds
                && let Some((min, max)) = self.state.map_bounds()
            {
                let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
                self.state
                    .move_pinned_room(pin_idx, xf.to_world(event.position));
                cx.notify();
                return;
            }
            if self.state.map_tool == MapTool::ForbiddenZone {
                cx.notify();
                return;
            }
            if let Some(bounds) = self.last_viewport_bounds
                && let Some((min, max)) = self.state.map_bounds()
            {
                let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
                let scale = f64::from(xf.scale).max(1e-6);
                self.state.pan[0] -= f64::from(dx) / scale;
                self.state.pan[1] -= f64::from(dy) / scale;
                cx.notify();
            }
            return;
        }
        if !self.state.view_3d
            && self.state.map_tool == MapTool::Inspect
            && !self.state.showing_building()
            && let (Some(bounds), Some((min, max)), Some(gen_map)) = (
                self.last_viewport_bounds,
                self.state.map_bounds(),
                &self.state.generated,
            )
        {
            let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
            let info = map_object_at(&gen_map.floor, xf.to_world(event.position), self.state.zoom);
            if info != self.state.hover_info {
                self.state.hover_info = info;
                cx.notify();
            }
        }
    }

    fn on_viewport_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_active = None;
        if self.state.dragging_pin.is_some() {
            self.state.finish_drag_pinned_room();
            self.sync_all_inputs(window, cx);
            cx.notify();
            return;
        }
        if !self.state.view_3d
            && self.state.map_tool == MapTool::ForbiddenZone
            && let Some(start) = self.state.forbid_drag.take()
            && let Some(bounds) = self.last_viewport_bounds
            && let Some((min, max)) = self.state.map_bounds()
        {
            let xf = Xf::new(bounds, min, max, self.state.zoom, self.state.pan);
            self.state
                .add_forbidden_zone(start, xf.to_world(event.position));
            self.sync_all_inputs(window, cx);
            cx.notify();
        }
    }

    fn on_viewport_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta_y = f32::from(event.delta.pixel_delta(px(24.0)).y);
        if self.state.view_3d {
            self.state.camera_3d.zoom_wheel(delta_y);
            self.last_3d_interaction_at = Instant::now();
        } else {
            let factor = f64::from((delta_y * 0.002).exp());
            self.zoom_at(event.position, factor);
        }
        cx.notify();
    }

    fn build_preset_popover(&self, cx: &Context<Self>) -> Popover {
        let preset_name = self
            .state
            .preset
            .as_deref()
            .and_then(tapiti_schema::preset_by_slug)
            .map_or("Custom", |p| p.name);
        let entity = cx.entity().downgrade();
        Popover::new("preset-popover")
            .trigger(
                Button::new("preset-btn")
                    .small()
                    .label(format!("Preset: {preset_name} ▾")),
            )
            .content(move |_, _, _| {
                let mut col = div().flex().flex_col().gap(px(4.0)).min_w(px(200.0));
                for preset in tapiti_schema::presets() {
                    let slug = preset.slug;
                    let ent = entity.clone();
                    col = col.child(
                        Button::new(SharedString::from(format!("preset-{slug}")))
                            .ghost()
                            .small()
                            .label(preset.name)
                            .on_click(move |_, window, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    this.state.apply_preset(slug);
                                    this.sync_all_inputs(window, cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                col
            })
    }

    fn build_export_popover(&self, cx: &Context<Self>) -> Popover {
        let entity = cx.entity().downgrade();
        let has_floor = self.state.generated.is_some();
        Popover::new("export-popover")
            .trigger(Button::new("export-btn").small().label("Export ▾"))
            .content(move |_, _, _| {
                let mut col = div().flex().flex_col().gap(px(4.0)).min_w(px(210.0));
                for kind in ExportKind::ALL {
                    let ent = entity.clone();
                    col = col.child(
                        Button::new(SharedString::from(format!("exp-{}", kind.file_suffix())))
                            .ghost()
                            .small()
                            .disabled(!has_floor)
                            .label(kind.label())
                            .on_click(move |_, _, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    this.state.export_floor(kind);
                                    cx.notify();
                                });
                            }),
                    );
                }
                let ent_json = entity.clone();
                let ent_svg = entity.clone();
                let ent_link = entity.clone();
                let ent_open = entity.clone();
                col.child(div().h(px(1.0)).bg(rgba(0x8888_8844)).my(px(2.0)))
                    .child(
                        Button::new("act-copy-json")
                            .ghost()
                            .small()
                            .label("Copy Λ JSON")
                            .on_click(move |_, _, cx| {
                                let _ = ent_json.update(cx, |this, cx| {
                                    let txt = this.state.export_params_json();
                                    cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                    this.state.status = "Parameters copied as JSON.".into();
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("act-copy-svg")
                            .ghost()
                            .small()
                            .disabled(!has_floor)
                            .label("Copy SVG")
                            .on_click(move |_, _, cx| {
                                let _ = ent_svg.update(cx, |this, cx| {
                                    if let Some(svg) = this.state.export_svg_string() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(svg));
                                        this.state.status = "Floor copied as SVG.".into();
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("act-copy-link")
                            .ghost()
                            .small()
                            .label("Copy /lab permalink")
                            .on_click(move |_, _, cx| {
                                let _ = ent_link.update(cx, |this, cx| {
                                    let url = this.state.permalink_url();
                                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                                    this.state.status = "Shareable /lab permalink copied.".into();
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("act-open-json")
                            .ghost()
                            .small()
                            .label("Import / Edit Λ…")
                            .on_click(move |_, window, cx| {
                                let _ = ent_open.update(cx, |this, cx| {
                                    this.sync_all_inputs(window, cx);
                                    this.state.modal = ActiveModal::JsonEditor;
                                    cx.notify();
                                });
                            }),
                    )
            })
    }

    fn build_more_popover(cx: &Context<Self>) -> Popover {
        let entity = cx.entity().downgrade();
        Popover::new("more-popover")
            .trigger(Button::new("more-btn").ghost().small().label("⋯"))
            .content(move |_, _, _| {
                let mut col = div().flex().flex_col().gap(px(4.0)).min_w(px(190.0));
                for (exp, label) in [
                    (Experiment::Shapes, "Exp: Shapes & diagonals"),
                    (Experiment::Cycles, "Exp: More routes"),
                    (Experiment::Junctions, "Exp: T/X junctions"),
                    (Experiment::CircularRooms, "Exp: Circular rooms"),
                ] {
                    let ent = entity.clone();
                    col = col.child(
                        Button::new(SharedString::from(format!("exp-menu-{label}")))
                            .ghost()
                            .small()
                            .label(label)
                            .on_click(move |_, window, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    this.state.apply_experiment(exp);
                                    this.sync_all_inputs(window, cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                let ent_hist = entity.clone();
                let ent_keys = entity.clone();
                let ent_theme = entity.clone();
                col.child(div().h(px(1.0)).bg(rgba(0x8888_8844)).my(px(2.0)))
                    .child(
                        Button::new("menu-history")
                            .ghost()
                            .small()
                            .label("History & Favorites…")
                            .on_click(move |_, _, cx| {
                                let _ = ent_hist.update(cx, |this, cx| {
                                    this.state.modal = ActiveModal::History;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("menu-shortcuts")
                            .ghost()
                            .small()
                            .label("Keyboard Shortcuts…")
                            .on_click(move |_, _, cx| {
                                let _ = ent_keys.update(cx, |this, cx| {
                                    this.state.modal = ActiveModal::Shortcuts;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("menu-theme")
                            .ghost()
                            .small()
                            .label("Toggle Dark / Light")
                            .on_click(move |_, window, cx| {
                                let _ = ent_theme.update(cx, |this, cx| {
                                    this.toggle_theme(window, cx);
                                });
                            }),
                    )
            })
    }

    fn render_layout_size_controls(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        let mut row = div().flex().items_center().gap(px(4.0));
        if self.state.host.is_web() {
            row = row.child(
                Button::new("back-docs")
                    .ghost()
                    .small()
                    .label("← Docs")
                    .on_click(cx.listener(|this, _, _, _| {
                        this.state.host.navigate("/docs");
                    })),
            );
        }
        row = row
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .text_color(pal.ink)
                    .pr(px(4.0))
                    .child("Tapiti"),
            )
            .child(
                Button::new("layout-grid")
                    .small()
                    .selected(self.state.params.layout == Layout::Grid)
                    .label("Grid")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.set_layout(Layout::Grid);
                        this.sync_all_inputs(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("layout-growth")
                    .small()
                    .selected(self.state.params.layout == Layout::Growth)
                    .label("Growth")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.set_layout(Layout::Growth);
                        this.sync_all_inputs(window, cx);
                        cx.notify();
                    })),
            );
        for s in Size::ALL {
            row = row.child(
                Button::new(SharedString::from(format!("size-{}", size_label(s))))
                    .small()
                    .selected(self.state.size == s)
                    .label(size_label(s))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_size_and_sync(s, window, cx);
                    })),
            );
        }
        row
    }

    fn render_seed_controls(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(self.build_preset_popover(cx))
            .child(
                Button::new("seed-prev")
                    .small()
                    .label("<")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.set_seed(this.state.seed.saturating_sub(1));
                        this.sync_seed_input(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(86.0))
                    .child(Input::new(&self.seed_input).small()),
            )
            .child(
                Button::new("seed-next")
                    .small()
                    .label(">")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.set_seed(this.state.seed.saturating_add(1));
                        this.sync_seed_input(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("seed-rand")
                    .small()
                    .label("Random")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.random_seed();
                        this.sync_seed_input(window, cx);
                        cx.notify();
                    })),
            )
    }

    fn render_action_controls(&self, cx: &Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                Button::new("open-explorer")
                    .small()
                    .label("Explore")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.modal = ActiveModal::Explorer;
                        if this.state.explorer_cards.is_empty() && !this.state.explorer_busy {
                            let seed = this.state.seed;
                            this.state.launch_explorer(seed);
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("save-fav")
                    .small()
                    .label("★")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.save_favorite();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("undo-btn")
                    .small()
                    .disabled(!self.state.history.can_undo())
                    .label("↶")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.undo();
                        this.sync_all_inputs(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("redo-btn")
                    .small()
                    .disabled(!self.state.history.can_redo())
                    .label("↷")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.redo();
                        this.sync_all_inputs(window, cx);
                        cx.notify();
                    })),
            )
            .child(self.build_export_popover(cx))
            .child(Self::build_more_popover(cx))
            .child(
                Button::new("toggle-sidebar")
                    .ghost()
                    .small()
                    .selected(self.state.sidebar_open)
                    .label(if self.state.sidebar_open {
                        "◧"
                    } else {
                        "▢"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.sidebar_open = !this.state.sidebar_open;
                        cx.notify();
                    })),
            );
        if self.state.busy {
            row = row.child(
                Button::new("cancel-gen")
                    .danger()
                    .small()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.cancel_generation();
                        cx.notify();
                    })),
            );
        } else {
            row = row.child(
                Button::new("run-gen")
                    .primary()
                    .small()
                    .label("Generate")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.request_generate();
                        cx.notify();
                    })),
            );
        }
        row
    }

    fn render_top_bar(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(pal.surface)
            .border_b_1()
            .border_color(pal.grid)
            .child(self.render_layout_size_controls(pal, cx))
            .child(self.render_seed_controls(cx))
            .child(self.render_action_controls(cx))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "interactive 2D/3D viewport container wiring pointer events and overlays"
    )]
    fn render_viewport(
        &mut self,
        pal: &MapPalette,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let entity = cx.entity().downgrade();
        let pal_copy = *pal;

        let interactive_area = if self.state.view_3d {
            let modal_open = self.state.modal != ActiveModal::None;
            if modal_open && self.state.host.is_web() {
                self.viewport_3d.hide();
            }
            let latest_img = self.viewport_3d.latest_image(self.state.mesh_revision);
            let mesh = self.state.generated.as_ref().map(|g| g.mesh.clone());
            let revision = self.state.mesh_revision;
            let time_s = self.state.started_at.elapsed().as_secs_f32();
            let dark = self.state.theme == ThemeChoice::Dark;
            let scale_factor = window.scale_factor();
            let is_web = self.state.host.is_web();
            let ent = entity;

            let mut host_3d = div().relative().flex_1().size_full().bg(if is_web {
                transparent_black()
            } else {
                pal.background
            });

            if let Some(frame) = latest_img {
                host_3d = host_3d.child(img(frame).size_full());
            }

            host_3d.child(
                canvas(
                    move |bounds, _, cx| {
                        let _ = ent.update(cx, |this, _| {
                            this.last_viewport_bounds = Some(bounds);
                            if modal_open && is_web {
                                return;
                            }
                            if let Some(m) = &mesh {
                                if this.state.camera_3d.initialized_for_revision == 0 {
                                    this.state.camera_3d.fit_mesh(m, revision);
                                }
                                let render_bounds = bounds;
                                let w = f32::from(render_bounds.size.width).max(1.0);
                                let h = f32::from(render_bounds.size.height).max(1.0);
                                #[expect(
                                    clippy::cast_possible_truncation,
                                    clippy::cast_sign_loss,
                                    reason = "viewport dimensions are positive"
                                )]
                                let (w_px, h_px) = (
                                    (w * scale_factor).round().max(1.0) as u32,
                                    (h * scale_factor).round().max(1.0) as u32,
                                );
                                let (fog, clear) = if dark {
                                    ([0.075, 0.08, 0.11], [0.075, 0.08, 0.11])
                                } else {
                                    ([0.82, 0.84, 0.87], [0.82, 0.84, 0.87])
                                };
                                let tint_strength = if this.state.tint_3d { 0.35 } else { 0.0 };
                                let interacting = this.walk_input.is_moving()
                                    || this.drag_active.is_some()
                                    || this.last_3d_interaction_at.elapsed().as_millis() < 160;
                                let uniforms = pack_uniforms(
                                    &this.state.camera_3d,
                                    m,
                                    w / h,
                                    time_s,
                                    fog,
                                    tint_strength,
                                    this.state.biome,
                                );
                                this.viewport_3d.submit(FrameRequest {
                                    mesh: m.clone(),
                                    revision,
                                    biome: this.state.biome,
                                    tex_resolution: this.state.tex_resolution,
                                    show_ceiling: this.state.camera_3d.show_ceiling,
                                    interacting,
                                    bounds: render_bounds,
                                    width_px: w_px,
                                    height_px: h_px,
                                    uniform_bytes: uniforms,
                                    clear_color: clear,
                                });
                            }
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
        } else {
            self.viewport_3d.hide();
            if let Some(gen_map) = &self.state.generated {
                self.viewport_3d.prewarm(
                    gen_map.mesh.clone(),
                    self.state.mesh_revision,
                    self.state.biome,
                    self.state.tex_resolution,
                );
            }
            let generated = self.state.generated.clone();
            let building = self.state.building.clone();
            let showing_building = self.state.showing_building();
            let bounds_world = self.state.map_bounds();
            let zoom = self.state.zoom;
            let pan = self.state.pan;
            let overlays = self.state.overlays;
            let forbid_drag = self.state.forbid_drag;
            let drag_pos = self.drag_active.map(|(_, p)| p);
            let ent = entity;

            div()
                .relative()
                .flex_1()
                .size_full()
                .bg(pal.background)
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            let _ = ent.update(cx, |this, _| {
                                this.last_viewport_bounds = Some(bounds);
                            });
                            bounds
                        },
                        move |bounds, _, window, cx| {
                            let Some((min, max)) = bounds_world else {
                                return;
                            };
                            let xf = Xf::new(bounds, min, max, zoom, pan);
                            if showing_building {
                                map2d::paint_building(window, &xf, &building, overlays, &pal_copy);
                            } else if let Some(gen_map) = &generated {
                                map2d::paint_floor(
                                    window,
                                    cx,
                                    &xf,
                                    &gen_map.floor,
                                    overlays,
                                    &pal_copy,
                                );
                            }
                            if let (Some(start), Some(cur_px)) = (forbid_drag, drag_pos) {
                                map2d::paint_forbid_preview(
                                    window,
                                    &xf,
                                    start,
                                    xf.to_world(cur_px),
                                    &pal_copy,
                                );
                            }
                        },
                    )
                    .size_full(),
                )
        };

        let mut container = div()
            .id("viewport-container")
            .relative()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_viewport_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::on_viewport_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::on_viewport_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_viewport_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_viewport_mouse_up))
            .on_scroll(cx.listener(Self::on_viewport_wheel))
            .child(interactive_area)
            .child(self.render_viewport_hud(pal, cx));

        if !self.state.view_3d
            && self.state.overlays.legend
            && let Some(gen_map) = &self.state.generated
        {
            container = container.child(render_legend(&gen_map.floor, pal));
        }

        if self.state.view_3d {
            let hint = match self.state.camera_3d.mode {
                CameraMode::Orbit => "Orbit: drag to rotate · right-drag to pan · scroll to zoom",
                CameraMode::Walk => {
                    "Walk: drag to look · WASD / arrows to move · Shift to sprint · click minimap to jump"
                }
            };
            container = container.child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .bottom(px(12.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(pal.surface)
                    .text_xs()
                    .text_color(pal.muted)
                    .child(hint),
            );
            if let Some(minimap) = self.render_3d_minimap(pal, cx) {
                container = container.child(minimap);
            }
        } else {
            self.last_minimap_bounds = None;
            container = container.child(self.render_zoom_hud(pal, cx));
        }

        container
    }

    #[expect(
        clippy::too_many_lines,
        reason = "floating HUD combining layers, 2D/3D mode, camera/tools, and campaign floor switcher"
    )]
    fn render_viewport_hud(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        type LayerToggle = (&'static str, bool, fn(&mut map2d::Overlays) -> &mut bool);
        let entity = cx.entity().downgrade();
        let mut bar = div()
            .absolute()
            .left(px(10.0))
            .top(px(10.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.grid);

        if !self.state.view_3d {
            let o = self.state.overlays;
            bar = bar.child(
                Popover::new("layers-pop")
                    .trigger(Button::new("layers-btn").xsmall().label("Layers ▾"))
                    .content(move |_, _, _| {
                        let items: [LayerToggle; 6] = [
                            ("Grid", o.cells, |ov| &mut ov.cells),
                            ("Labels", o.labels, |ov| &mut ov.labels),
                            ("Doors", o.ports, |ov| &mut ov.ports),
                            ("Pairs", o.pairs, |ov| &mut ov.pairs),
                            ("Routes", o.candidates, |ov| &mut ov.candidates),
                            ("Legend", o.legend, |ov| &mut ov.legend),
                        ];
                        let mut col = div().flex().flex_col().gap(px(6.0)).min_w(px(140.0));
                        for (name, checked, accessor) in items {
                            let ent = entity.clone();
                            col = col.child(
                                Checkbox::new(SharedString::from(format!("layer-{name}")))
                                    .label(name)
                                    .checked(checked)
                                    .on_click(move |next, _, cx| {
                                        let val = *next;
                                        let _ = ent.update(cx, |this, cx| {
                                            *accessor(&mut this.state.overlays) = val;
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        col
                    }),
            );
        }

        bar = bar
            .child(
                Button::new("mode-2d")
                    .xsmall()
                    .selected(!self.state.view_3d)
                    .label("2D Plan")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.view_3d = false;
                        this.walk_input.clear();
                        this.state.sync_permalink();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("mode-3d")
                    .xsmall()
                    .selected(self.state.view_3d)
                    .label("3D View")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.view_3d = true;
                        window.focus(&this.focus_handle, cx);
                        this.state.sync_permalink();
                        cx.notify();
                    })),
            );

        if self.state.view_3d {
            bar = bar
                .child(
                    Button::new("cam-orbit")
                        .xsmall()
                        .selected(self.state.camera_3d.mode == CameraMode::Orbit)
                        .label("Orbit")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.camera_3d.mode = CameraMode::Orbit;
                            this.state.camera_3d.auto_walk = false;
                            this.walk_input.clear();
                            this.state.sync_permalink();
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cam-walk")
                        .xsmall()
                        .selected(self.state.camera_3d.mode == CameraMode::Walk)
                        .label("Walk")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.camera_3d.mode = CameraMode::Walk;
                            this.walk_input.clear();
                            this.state.sync_permalink();
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cam-tour")
                        .xsmall()
                        .selected(self.state.camera_3d.auto_walk)
                        .label("Tour")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.camera_3d.auto_walk = !this.state.camera_3d.auto_walk;
                            if this.state.camera_3d.auto_walk {
                                this.state.camera_3d.mode = CameraMode::Walk;
                            }
                            this.walk_input.clear();
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cam-ceiling")
                        .xsmall()
                        .selected(self.state.camera_3d.show_ceiling)
                        .label("Ceiling")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.camera_3d.show_ceiling = !this.state.camera_3d.show_ceiling;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cam-fit")
                        .xsmall()
                        .label("Fit")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.camera_3d.auto_walk = false;
                            if let Some(gen_map) = &this.state.generated {
                                this.state
                                    .camera_3d
                                    .fit_mesh(&gen_map.mesh, this.state.mesh_revision);
                            }
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(self.render_3d_material_hud(cx));
        } else {
            for (tool, label) in [
                (MapTool::Inspect, "Inspect"),
                (MapTool::PinRoom, "Pin"),
                (MapTool::ForbiddenZone, "Forbid"),
            ] {
                bar = bar.child(
                    Button::new(SharedString::from(format!("tool-{label}")))
                        .xsmall()
                        .selected(self.state.map_tool == tool)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.map_tool = tool;
                            cx.notify();
                        })),
                );
            }
            if !self.state.params.constraints.is_empty() {
                bar = bar.child(
                    Button::new("clear-constraints")
                        .xsmall()
                        .label("Clear")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.clear_constraints();
                            this.sync_all_inputs(window, cx);
                            cx.notify();
                        })),
                );
            }
        }

        if let Some(gen_map) = &self.state.generated
            && let Some(campaign) = &gen_map.campaign
            && campaign.floors.len() > 1
        {
            for idx in 0..campaign.floors.len() {
                bar = bar.child(
                    Button::new(("floor-btn", idx))
                        .xsmall()
                        .selected(self.state.floor_index == idx)
                        .label(format!("F{}", idx + 1))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.select_campaign_floor(idx);
                            cx.notify();
                        })),
                );
            }
        }
        bar
    }

    fn render_3d_material_hud(&self, cx: &Context<Self>) -> Div {
        let ent_biome = cx.entity().downgrade();
        let ent_res = cx.entity().downgrade();
        let active_biome = self.state.biome;
        let active_res = self.state.tex_resolution;

        let biome_pop = Popover::new("biome-pop")
            .trigger(
                Button::new("biome-btn")
                    .xsmall()
                    .label(format!("Material: {} ▾", active_biome.label())),
            )
            .content(move |_, _, _| {
                let mut col = div().flex().flex_col().gap(px(4.0)).min_w(px(160.0));
                for biome in MaterialBiome::ALL {
                    let ent = ent_biome.clone();
                    col = col.child(
                        Button::new(SharedString::from(format!("biome-{}", biome.slug())))
                            .ghost()
                            .xsmall()
                            .selected(active_biome == biome)
                            .label(biome.label())
                            .on_click(move |_, window, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    this.state.biome = biome;
                                    this.state.sync_permalink();
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                col
            });

        let res_pop = Popover::new("texres-pop")
            .trigger(
                Button::new("texres-btn")
                    .xsmall()
                    .label(format!("Tex: {} ▾", active_res.label())),
            )
            .content(move |_, _, _| {
                let mut col = div().flex().flex_col().gap(px(4.0)).min_w(px(110.0));
                for res in TextureResolution::ALL {
                    let ent = ent_res.clone();
                    col = col.child(
                        Button::new(SharedString::from(format!("texres-{}", res.px())))
                            .ghost()
                            .xsmall()
                            .selected(active_res == res)
                            .label(res.label())
                            .on_click(move |_, window, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    this.state.tex_resolution = res;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                col
            });

        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(biome_pop)
            .child(res_pop)
            .child(
                Button::new("toggle-tint-3d")
                    .xsmall()
                    .selected(self.state.tint_3d)
                    .label(if self.state.tint_3d {
                        "Tinted"
                    } else {
                        "Realistic"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.tint_3d = !this.state.tint_3d;
                        this.state.sync_permalink();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
            )
    }

    fn render_3d_minimap(&self, pal: &MapPalette, cx: &Context<Self>) -> Option<Div> {
        let gen_map = self.state.generated.as_ref()?;
        let bounds_world = self.state.map_bounds()?;
        let floor = gen_map.floor.clone();
        let inv_s = 1.0 / f64::from(gen_map.mesh.scale.max(1e-4));
        let eye = self.state.camera_3d.eye_pos();
        let cam_world = [f64::from(eye[0]) * inv_s, f64::from(eye[2]) * inv_s];
        let is_walk = self.state.camera_3d.mode == CameraMode::Walk;
        let yaw = if is_walk {
            self.state.camera_3d.walk_yaw
        } else {
            self.state.camera_3d.orbit_yaw
        };
        let pal_copy = *pal;
        let ent = cx.entity().downgrade();

        Some(
            div()
                .absolute()
                .right(px(12.0))
                .bottom(px(12.0))
                .w(px(176.0))
                .h(px(176.0))
                .rounded(px(8.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.grid)
                .overflow_hidden()
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            let _ = ent.update(cx, |this, _| {
                                this.last_minimap_bounds = Some(bounds);
                            });
                            bounds
                        },
                        move |bounds, _, window, _| {
                            let (min, max) = bounds_world;
                            let xf = Xf::new(bounds, min, max, 1.0, [0.0, 0.0]);
                            map2d::paint_minimap(
                                window, &xf, &floor, cam_world, yaw, is_walk, &pal_copy,
                            );
                        },
                    )
                    .size_full(),
                ),
        )
    }

    fn render_zoom_hud(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "zoom is clamped to 0.3..=20.0"
        )]
        let pct = (self.state.zoom * 100.0).round() as u32;
        div()
            .absolute()
            .right(px(10.0))
            .bottom(px(10.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.grid)
            .child(
                Button::new("zoom-out")
                    .xsmall()
                    .label("−")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.zoom = (this.state.zoom * 0.8).max(0.3);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(pal.ink)
                    .px(px(4.0))
                    .child(format!("{pct}%")),
            )
            .child(
                Button::new("zoom-in")
                    .xsmall()
                    .label("+")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.zoom = (this.state.zoom * 1.25).min(20.0);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("zoom-fit")
                    .xsmall()
                    .label("Fit")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.zoom = 1.0;
                        this.state.pan = [0.0, 0.0];
                        cx.notify();
                    })),
            )
    }

    fn render_side_panel(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        let selected_idx = match self.state.tab {
            Tab::Settings => 0,
            Tab::Analysis => 1,
        };
        let tabs = TabBar::new("side-tabs")
            .segmented()
            .selected_index(selected_idx)
            .child(UiTab::new().label("Parameters"))
            .child(UiTab::new().label("Analysis"))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.state.tab = if *ix == 0 {
                    Tab::Settings
                } else {
                    Tab::Analysis
                };
                cx.notify();
            }));

        let mut panel = div()
            .flex()
            .flex_col()
            .w(px(390.0))
            .h_full()
            .bg(pal.background)
            .border_l_1()
            .border_color(pal.grid)
            .p(px(10.0))
            .gap(px(8.0))
            .child(tabs);

        if self.state.tab == Tab::Settings {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("tier-simple")
                            .xsmall()
                            .selected(self.state.simple_mode)
                            .label("Simple")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.simple_mode = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tier-adv")
                            .xsmall()
                            .selected(!self.state.simple_mode)
                            .label("Advanced")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.simple_mode = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search_input).small().cleanable(true)),
                    ),
            );
        }

        let body = match self.state.tab {
            Tab::Settings => self.render_settings(pal, cx),
            Tab::Analysis => {
                render_analysis(&self.state, pal, self.show_all_numbers, self.show_log, cx)
            }
        };

        panel.child(
            div()
                .id("side-scroll")
                .flex_1()
                .overflow_y_scroll()
                .pr(px(4.0))
                .child(body),
        )
    }

    #[expect(
        clippy::too_many_lines,
        reason = "collapsible parameter group list generated from tapiti-schema"
    )]
    fn render_settings(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        let current = serde_json::to_value(&self.state.params).unwrap_or(Value::Null);
        let needle = self.state.filter.trim().to_ascii_lowercase();
        let layout = self.state.params.layout;
        let mut root = div().flex().flex_col().gap(px(8.0)).w_full();
        let mut shown = 0usize;

        for group in self
            .state
            .groups
            .iter()
            .filter(|g| g.id != "growth" || layout == Layout::Growth)
        {
            let fields: Vec<&ParamField> = group
                .fields
                .iter()
                .filter(|f| f.path != "layout")
                .filter(|f| {
                    !self.state.simple_mode || !needle.is_empty() || f.tier == FieldTier::Basic
                })
                .filter(|f| {
                    needle.is_empty()
                        || f.label.to_ascii_lowercase().contains(&needle)
                        || f.path.to_ascii_lowercase().contains(&needle)
                })
                .collect();
            if fields.is_empty() {
                continue;
            }
            shown += 1;
            let changed = group
                .fields
                .iter()
                .filter(|f| f.path != "layout" && self.state.changed.contains(&f.path))
                .count();
            let is_open = !needle.is_empty() || self.state.open_groups.contains(&group.id);
            let gid = group.id.clone();
            let title = if changed > 0 {
                format!(
                    "{} {} · {changed}",
                    if is_open { "▾" } else { "▸" },
                    group.title
                )
            } else {
                format!("{} {}", if is_open { "▾" } else { "▸" }, group.title)
            };

            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.grid)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            Button::new(SharedString::from(format!("grp-toggle-{gid}")))
                                .ghost()
                                .small()
                                .label(title)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.state.open_groups.remove(&gid) {
                                        this.state.open_groups.insert(gid.clone());
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(changed > 0, |el| {
                            let reset_id = group.id.clone();
                            el.child(
                                Button::new(SharedString::from(format!("grp-reset-{reset_id}")))
                                    .ghost()
                                    .xsmall()
                                    .label("Reset")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.state.reset_group(&reset_id);
                                        this.sync_all_inputs(window, cx);
                                        cx.notify();
                                    })),
                            )
                        }),
                );

            if is_open {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(group.intro.clone()),
                );
                for field in fields {
                    let val = get_path(&current, &field.path)
                        .cloned()
                        .unwrap_or(Value::Null);
                    let def = get_path(&self.state.defaults, &field.path);
                    card = card.child(self.render_field_row(field, &val, def, pal, cx));
                }
            }
            root = root.child(card);
        }

        if shown == 0 {
            root = root.child(
                div()
                    .text_sm()
                    .text_color(pal.muted)
                    .child("No parameter matches the search."),
            );
        }
        root
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatches schema FieldKind variants into gpui-component controls"
    )]
    fn render_field_row(
        &self,
        field: &ParamField,
        current: &Value,
        default: Option<&Value>,
        pal: &MapPalette,
        cx: &Context<Self>,
    ) -> Div {
        let differs = default.is_some_and(|d| d != current);
        let path = field.path.clone();
        let label_color = if differs { pal.accent } else { pal.ink };

        let control = match &field.kind {
            FieldKind::Number { .. } => {
                let mut row = div().flex().items_center().gap(px(6.0));
                if let Some(slider) = self.param_sliders.get(&field.path) {
                    row = row.child(div().w(px(96.0)).child(Slider::new(slider)));
                }
                if let Some(inp) = self.param_inputs.get(&field.path) {
                    row = row.child(div().w(px(74.0)).child(Input::new(inp).small()));
                }
                row
            }
            FieldKind::OptionalNumber { .. } => {
                let is_finite = current.as_f64().is_some();
                let p_toggle = path.clone();
                let mut row = div().flex().items_center().gap(px(6.0)).child(
                    Checkbox::new(SharedString::from(format!("opt-inf-{path}")))
                        .label(if is_finite { "" } else { "∞" })
                        .checked(is_finite)
                        .on_click(cx.listener(move |this, next, window, cx| {
                            let val = if *next { json!(1.0) } else { Value::Null };
                            let _ = this.state.change_param(&p_toggle, val);
                            this.sync_all_inputs(window, cx);
                            cx.notify();
                        })),
                );
                if is_finite && let Some(inp) = self.param_inputs.get(&field.path) {
                    row = row.child(div().w(px(86.0)).child(Input::new(inp).small()));
                }
                row
            }
            FieldKind::Boolean => {
                let checked = current.as_bool().unwrap_or(false);
                let p_bool = path.clone();
                div().child(
                    Checkbox::new(SharedString::from(format!("bool-{path}")))
                        .checked(checked)
                        .on_click(cx.listener(move |this, next, window, cx| {
                            let _ = this.state.change_param(&p_bool, json!(*next));
                            this.sync_all_inputs(window, cx);
                            cx.notify();
                        })),
                )
            }
            FieldKind::Choice(options) => {
                let text = json_value_text(current);
                let mut row = div().flex().flex_wrap().gap(px(4.0)).justify_end();
                for (opt_val, opt_name) in options {
                    let is_sel = *opt_val == text;
                    let p_choice = path.clone();
                    let next_val = if matches!(field.path.as_str(), "m" | "discPorts" | "maxBends")
                    {
                        opt_val.parse::<i64>().map_or(Value::Null, Value::from)
                    } else {
                        Value::String(opt_val.clone())
                    };
                    row = row.child(
                        Button::new(SharedString::from(format!(
                            "choice-{}:{opt_val}",
                            field.path
                        )))
                        .xsmall()
                        .selected(is_sel)
                        .label(opt_name.clone())
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                let _ = this.state.change_param(&p_choice, next_val.clone());
                                this.sync_all_inputs(window, cx);
                                cx.notify();
                            },
                        )),
                    );
                }
                row
            }
        };

        let mut row = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(label_color)
                        .child(field.label.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(control)
                        .when(differs, |el| {
                            let p_reset = path.clone();
                            el.child(
                                Button::new(SharedString::from(format!("rst-fld-{p_reset}")))
                                    .ghost()
                                    .xsmall()
                                    .label("↺")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.state.reset_param(&p_reset);
                                        this.sync_all_inputs(window, cx);
                                        cx.notify();
                                    })),
                            )
                        }),
                ),
        );
        if let Some(err) = self.state.field_errors.get(&field.path) {
            row = row.child(div().text_xs().text_color(pal.danger).child(err.clone()));
        }
        row
    }

    fn render_bottom_bar(&self, pal: &MapPalette, cx: &Context<Self>) -> Div {
        let left_text = if self.state.hover_info.is_empty() {
            self.state.status.clone()
        } else {
            self.state.hover_info.clone()
        };
        let mut right = div().flex().items_center().gap(px(8.0));
        if !self.state.changed.is_empty() {
            right = right
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(format!("{} changed", self.state.changed.len())),
                )
                .child(
                    Button::new("reset-all-btn")
                        .ghost()
                        .xsmall()
                        .label("Reset")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_size_and_sync(this.state.size, window, cx);
                        })),
                );
        }
        right = right.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .child(format!("{} thread(s)", self.state.host.worker_threads())),
        );
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(4.0))
            .bg(pal.surface)
            .border_t_1()
            .border_color(pal.grid)
            .child(div().text_xs().text_color(pal.muted).child(left_text))
            .child(right)
    }
}

impl Render for WorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame_at)
            .as_secs_f32();
        self.last_frame_at = now;

        if self.state.view_3d && self.state.modal == ActiveModal::None {
            let mesh_ref = self.state.generated.as_ref().map(|g| g.mesh.clone());
            if self.state.camera_3d.auto_walk {
                if let Some(m) = &mesh_ref
                    && self.state.camera_3d.advance_auto_walk(dt, m)
                {
                    self.last_3d_interaction_at = now;
                }
            } else if self.state.camera_3d.mode == CameraMode::Walk {
                if self
                    .state
                    .camera_3d
                    .integrate_walk(&self.walk_input, dt, mesh_ref.as_deref())
                {
                    self.last_3d_interaction_at = now;
                }
            } else {
                self.walk_input.clear();
            }
        } else {
            self.walk_input.clear();
        }

        let changed = self.state.poll_host();
        if changed {
            self.sync_all_inputs(window, cx);
        }
        if self.state.busy
            || self.state.explorer_busy
            || self.state.apply_at.is_some()
            || self.state.view_3d
        {
            window.request_animation_frame();
        }

        let pal = MapPalette::new(self.state.theme == ThemeChoice::Dark);
        let top = self.render_top_bar(&pal, cx);
        let bottom = self.render_bottom_bar(&pal, cx);
        let side = self
            .state
            .sidebar_open
            .then(|| self.render_side_panel(&pal, cx));
        let viewport = self.render_viewport(&pal, window, cx);
        let modal = render_modal(self, &pal, cx);

        let mut body_row = div()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(viewport);
        if let Some(s) = side {
            body_row = body_row.child(s);
        }

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(if self.state.view_3d && self.state.host.is_web() {
                transparent_black()
            } else {
                pal.background
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_modifiers_changed(cx.listener(Self::handle_modifiers_changed))
            .child(top)
            .child(body_row)
            .child(bottom);

        if let Some(m) = modal {
            root = root.child(m);
        }
        root
    }
}

fn render_legend(floor: &tapiti_core::generate::Floor, pal: &MapPalette) -> Div {
    let present: Vec<&str> = floor
        .rooms
        .iter()
        .filter(|r| r.alive)
        .map(|r| r.cls.name())
        .collect();
    let mut box_div = div()
        .absolute()
        .left(px(10.0))
        .bottom(px(10.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(8.0))
        .rounded(px(8.0))
        .bg(pal.surface)
        .border_1()
        .border_color(pal.grid);
    for cls in SHAPE_CLASSES {
        if present.contains(&cls) {
            box_div = box_div.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().size(px(10.0)).rounded(px(2.0)).bg(pal.shape(cls)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.ink)
                            .child(crate::format::class_label(cls)),
                    ),
            );
        }
    }
    box_div.child(
        div()
            .text_xs()
            .text_color(pal.muted)
            .child("outline = role · gold = pin/lock"),
    )
}

fn format_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn apply_gpui_theme(choice: ThemeChoice, window: &mut Window, cx: &mut App) {
    let mode = match choice {
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::Light => ThemeMode::Light,
    };
    Theme::change(mode, Some(window), cx);
}
