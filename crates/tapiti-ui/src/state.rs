//! Reactive workbench state shared identically across Desktop and Web `/lab`.

use crate::format::{get_path, set_path, size_from_name, size_label};
use crate::history::{FavoriteEntry, HistoryState, Snapshot};
use crate::host::{
    BenchmarkKind, ExplorerCard, ExportKind, GeneratedPayload, HostEvent, WorkbenchHost,
    export_bytes,
};
use crate::map2d::{BuildingMap, MapTool, Overlays};
use crate::permalink::{PermalinkState, encode_url};
use crate::view3d::{Camera3d, CameraMode};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tapiti_core::constraints::{PinnedRoom, Rect as WorldRect};
use tapiti_core::generate::{GenerationEvent, Role};
use tapiti_core::metrics::metrics_of;
use tapiti_core::params::{Layout, Params, Size, params_of_size};
use tapiti_mesh::{MaterialBiome, MeshOptions, TextureResolution, build_floor_mesh};
use tapiti_schema::{ParamGroup, groups};
use web_time::{Duration, Instant};

const APPLY_DELAY: Duration = Duration::from_millis(180);
const PREVIEW_AFTER: Duration = Duration::from_millis(120);
pub const EXPLORER_BATCH_SIZE: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Settings,
    Analysis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModal {
    None,
    Explorer,
    History,
    JsonEditor,
    Shortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Experiment {
    Shapes,
    Cycles,
    Junctions,
    CircularRooms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    Dark,
    Light,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "workbench UI toggles and workflow flags"
)]
pub struct WorkbenchState {
    pub host: Arc<dyn WorkbenchHost>,
    pub tab: Tab,
    pub modal: ActiveModal,
    pub theme: ThemeChoice,
    pub size: Size,
    pub preset: Option<String>,
    pub simple_mode: bool,
    pub seed: u32,
    pub params: Params,
    pub defaults: Value,
    pub changed: HashSet<String>,
    pub groups: Vec<ParamGroup>,
    pub open_groups: HashSet<String>,
    pub filter: String,
    pub json_text: String,
    pub json_error: Option<String>,
    pub overlays: Overlays,
    pub zoom: f64,
    pub pan: [f64; 2],
    pub view_3d: bool,
    pub camera_3d: Camera3d,
    pub biome: MaterialBiome,
    pub tex_resolution: TextureResolution,
    pub tint_3d: bool,
    pub sidebar_open: bool,
    pub mesh_revision: u64,
    pub map_tool: MapTool,
    pub dragging_pin: Option<usize>,
    pub forbid_drag: Option<[f64; 2]>,
    pub hover_info: String,
    pub floor_index: usize,
    pub history: HistoryState,
    pub busy: bool,
    pub queued: bool,
    pub work_id: u64,
    pub launched_at: Instant,
    pub started_at: Instant,
    pub show_building: bool,
    pub apply_at: Option<Instant>,
    pub status: String,
    pub performance_status: Option<String>,
    pub generated: Option<GeneratedPayload>,
    pub building: BuildingMap,
    pub explorer_busy: bool,
    pub explorer_batch_id: u64,
    pub explorer_cursor: u32,
    pub explorer_min_routes: usize,
    pub explorer_min_hops: u32,
    pub explorer_min_beta: i32,
    pub explorer_cards: Vec<ExplorerCard>,
    pub field_errors: HashMap<String, String>,
}

impl std::fmt::Debug for WorkbenchState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkbenchState")
            .field("size", &self.size)
            .field("seed", &self.seed)
            .field("preset", &self.preset)
            .field("view_3d", &self.view_3d)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

impl WorkbenchState {
    #[must_use]
    pub fn new(host: Arc<dyn WorkbenchHost>) -> Self {
        let initial = host.read_initial_permalink();
        let (size, seed, preset, params, view_3d, biome, tint_3d, walk) = if let Some(p) = initial {
            (
                p.size, p.seed, p.preset, p.params, p.view_3d, p.biome, p.tint_3d, p.walk,
            )
        } else {
            (
                Size::Small,
                1,
                None,
                params_of_size(Size::Small),
                false,
                MaterialBiome::StoneDungeon,
                false,
                false,
            )
        };
        let defaults = serde_json::to_value(params_of_size(size)).unwrap_or(Value::Null);
        let favorites = host.load_favorites();
        let mut open_groups = HashSet::new();
        open_groups.insert("scaffold".into());
        open_groups.insert("shapes".into());

        let mut camera_3d = Camera3d::default();
        if walk {
            camera_3d.mode = CameraMode::Walk;
        }
        let mut state = Self {
            host,
            tab: Tab::Settings,
            modal: ActiveModal::None,
            theme: ThemeChoice::Dark,
            size,
            preset,
            simple_mode: true,
            seed,
            params,
            defaults,
            changed: HashSet::new(),
            groups: groups(),
            open_groups,
            filter: String::new(),
            json_text: String::new(),
            json_error: None,
            overlays: Overlays::default(),
            zoom: 1.0,
            pan: [0.0, 0.0],
            view_3d,
            camera_3d,
            biome,
            tex_resolution: TextureResolution::Medium512,
            tint_3d,
            sidebar_open: true,
            mesh_revision: 0,
            map_tool: MapTool::Inspect,
            dragging_pin: None,
            forbid_drag: None,
            hover_info: String::new(),
            floor_index: 0,
            history: HistoryState::with_favorites(favorites),
            busy: false,
            queued: false,
            work_id: 0,
            launched_at: Instant::now(),
            started_at: Instant::now(),
            show_building: false,
            apply_at: None,
            status: "Preparing the generator…".into(),
            performance_status: None,
            generated: None,
            building: BuildingMap::default(),
            explorer_busy: false,
            explorer_batch_id: 0,
            explorer_cursor: seed,
            explorer_min_routes: 0,
            explorer_min_hops: 0,
            explorer_min_beta: 0,
            explorer_cards: Vec::new(),
            field_errors: HashMap::new(),
        };
        state.refresh_changed();
        state.sync_json();
        state.launch_generate();
        state
    }

    pub fn poll_host(&mut self) -> bool {
        let mut dirty = if let Some(at) = self.apply_at
            && Instant::now() >= at
        {
            self.apply_at = None;
            self.request_generate();
            true
        } else {
            false
        };
        let events = self.host.poll_events();
        if !events.is_empty() {
            dirty = true;
        }
        for event in events {
            self.handle_host_event(event);
        }
        dirty
    }

    fn handle_host_event(&mut self, event: HostEvent) {
        match event {
            HostEvent::Progress { work_id, events } => {
                if work_id == self.work_id {
                    self.apply_progress(events);
                }
            }
            HostEvent::Generated { work_id, result } => {
                if work_id != self.work_id {
                    return;
                }
                self.busy = false;
                self.show_building = false;
                self.building = BuildingMap::default();
                match result {
                    Ok(map) => {
                        let floor_note = map
                            .campaign
                            .as_ref()
                            .map_or_else(String::new, |c| format!(" · {} floors", c.floors.len()));
                        self.status = format!(
                            "Floor ready in {total:.0} ms (generation {generation:.0} · metrics {metrics:.0} · 3D mesh {mesh:.0}) · {draws} attempt(s){floor_note}.",
                            total = map.timings.total(),
                            generation = map.timings.generation,
                            metrics = map.timings.metrics,
                            mesh = map.timings.mesh,
                            draws = map.draws
                        );
                        self.history.record_seed(map.seed);
                        self.floor_index = 0;
                        self.mesh_revision = self.mesh_revision.wrapping_add(1);
                        if self.camera_3d.initialized_for_revision == 0 {
                            self.camera_3d.fit_mesh(&map.mesh, self.mesh_revision);
                        }
                        self.generated = Some(*map);
                    }
                    Err(error) => {
                        self.status = format!("Generation failed: {error}");
                    }
                }
                if self.queued {
                    self.launch_generate();
                }
            }
            HostEvent::Cancelled { work_id } => {
                if work_id != self.work_id {
                    return;
                }
                self.busy = false;
                self.show_building = false;
                self.building = BuildingMap::default();
                self.status = "Generation cancelled; previous floor retained.".into();
                if self.queued {
                    self.launch_generate();
                }
            }
            HostEvent::ExplorerBatch { batch_id, cards } => {
                if batch_id == self.explorer_batch_id {
                    self.explorer_cards = cards;
                    self.explorer_busy = false;
                }
            }
            HostEvent::Benchmark { work_id, summary } => {
                if work_id == self.work_id {
                    self.busy = false;
                    self.performance_status = Some(summary);
                    self.status = format!(
                        "Benchmark complete · {} thread(s)",
                        self.host.worker_threads()
                    );
                }
            }
            HostEvent::FileOpened { name, text } => {
                self.import_json_str(&text, Some(&name));
            }
            HostEvent::Status(msg) => {
                self.status = msg;
            }
        }
    }

    fn apply_progress(&mut self, events: Vec<GenerationEvent>) {
        if self.launched_at.elapsed() >= PREVIEW_AFTER {
            self.show_building = true;
        }
        for event in events {
            match event {
                GenerationEvent::AttemptStarted { draw, seed } => {
                    self.building = BuildingMap {
                        seed,
                        draw,
                        ..BuildingMap::default()
                    };
                }
                GenerationEvent::Layout {
                    grid_x,
                    grid_y,
                    corridor_width,
                } => {
                    self.building.grid_x = grid_x;
                    self.building.grid_y = grid_y;
                    self.building.corridor_width = corridor_width;
                }
                GenerationEvent::RoomAdded(shape) => self.building.rooms.push(shape),
                GenerationEvent::EdgeUpdated { id, pts } => {
                    if self.building.edges.len() <= id {
                        self.building.edges.resize_with(id + 1, Vec::new);
                    }
                    if self.building.edges[id].is_empty() {
                        self.building.connections += 1;
                    }
                    self.building.edges[id] = pts;
                }
            }
        }
        self.status = format!(
            "Attempt {draw} · seed {seed} · {rooms} rooms · {links} connections",
            draw = self.building.draw,
            seed = self.building.seed,
            rooms = self.building.rooms.len(),
            links = self.building.connections
        );
    }

    pub fn request_generate(&mut self) {
        self.sync_permalink();
        if self.busy {
            self.queued = true;
        } else {
            self.launch_generate();
        }
    }

    fn launch_generate(&mut self) {
        self.busy = true;
        self.queued = false;
        self.work_id = self.work_id.wrapping_add(1);
        self.launched_at = Instant::now();
        self.show_building = false;
        self.building = BuildingMap::default();
        self.status = "Generating the map…".into();
        self.host
            .start_generate(self.work_id, self.size, self.seed, self.params.clone());
    }

    pub fn cancel_generation(&mut self) {
        self.queued = false;
        self.apply_at = None;
        if self.busy {
            self.host.cancel_generate();
            self.status = "Cancelling generation…".into();
        }
    }

    pub fn start_benchmark(&mut self, kind: BenchmarkKind) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.work_id = self.work_id.wrapping_add(1);
        self.performance_status = Some("Measuring generator throughput…".into());
        self.host.start_benchmark(self.work_id, self.size, kind);
    }

    pub fn launch_explorer(&mut self, from: u32) {
        self.explorer_cursor = from;
        self.explorer_busy = true;
        self.explorer_batch_id = self.explorer_batch_id.wrapping_add(1);
        self.host.start_explorer(
            self.explorer_batch_id,
            self.params.clone(),
            from,
            EXPLORER_BATCH_SIZE,
        );
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            size: self.size,
            seed: self.seed,
            preset: self.preset.clone(),
            params: self.params.clone(),
        }
    }

    fn push_undo(&mut self) {
        let snap = self.snapshot();
        self.history.push_undo(snap);
    }

    fn apply_snapshot(&mut self, snap: Snapshot) {
        self.size = snap.size;
        self.defaults = serde_json::to_value(params_of_size(self.size)).unwrap_or(Value::Null);
        self.seed = snap.seed;
        self.preset = snap.preset;
        self.params = snap.params;
        self.field_errors.clear();
        self.refresh_changed();
        self.sync_json();
        self.request_generate();
    }

    pub fn undo(&mut self) {
        let cur = self.snapshot();
        if let Some(prev) = self.history.pop_undo(cur) {
            self.apply_snapshot(prev);
            self.status = "Undid last change.".into();
        }
    }

    pub fn redo(&mut self) {
        let cur = self.snapshot();
        if let Some(next) = self.history.pop_redo(cur) {
            self.apply_snapshot(next);
            self.status = "Redid change.".into();
        }
    }

    pub fn sync_json(&mut self) {
        self.json_text = serde_json::to_string_pretty(&self.params).unwrap_or_default();
        self.json_error = None;
    }

    fn refresh_changed(&mut self) {
        let current = serde_json::to_value(&self.params).unwrap_or(Value::Null);
        self.changed = self
            .groups
            .iter()
            .flat_map(|group| &group.fields)
            .filter(|field| {
                get_path(&current, &field.path) != get_path(&self.defaults, &field.path)
            })
            .map(|field| field.path.clone())
            .collect();
    }

    fn params_edited(&mut self) {
        self.refresh_changed();
        self.sync_json();
        self.sync_permalink();
        self.apply_at = Some(Instant::now() + APPLY_DELAY);
    }

    pub fn set_size(&mut self, size: Size) {
        self.push_undo();
        self.size = size;
        self.preset = None;
        self.params = params_of_size(size);
        self.defaults = serde_json::to_value(&self.params).unwrap_or(Value::Null);
        self.field_errors.clear();
        self.refresh_changed();
        self.sync_json();
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.camera_3d.initialized_for_revision = 0;
        self.request_generate();
    }

    pub fn set_seed(&mut self, seed: u32) {
        if seed != self.seed {
            self.push_undo();
        }
        self.seed = seed;
        self.request_generate();
    }

    pub fn random_seed(&mut self) {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "nanoseconds low 32 bits used purely as an interactive random seed"
        )]
        let mixed = (self.started_at.elapsed().as_nanos() as u32).wrapping_mul(0x9e37_79b9)
            ^ self.seed.wrapping_mul(0x85eb_ca6b).wrapping_add(1);
        self.set_seed(mixed);
    }

    pub fn set_layout(&mut self, layout: Layout) {
        if self.params.layout == layout {
            return;
        }
        self.push_undo();
        self.params.layout = layout;
        self.params_edited();
    }

    pub fn apply_preset(&mut self, slug: &str) {
        let Some(preset) = tapiti_schema::preset_by_slug(slug) else {
            return;
        };
        let size = size_from_name(preset.default_size).unwrap_or(Size::Medium);
        let Some(params) = tapiti_schema::preset_params(slug, size) else {
            return;
        };
        self.push_undo();
        self.size = size;
        self.defaults = serde_json::to_value(params_of_size(size)).unwrap_or(Value::Null);
        self.preset = Some(slug.to_string());
        self.biome = MaterialBiome::for_preset(Some(slug));
        self.params = params;
        self.field_errors.clear();
        self.refresh_changed();
        self.sync_json();
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.camera_3d.initialized_for_revision = 0;
        self.status = format!("Preset applied: {}.", preset.name);
        self.request_generate();
    }

    pub fn apply_experiment(&mut self, exp: Experiment) {
        self.push_undo();
        let note = match exp {
            Experiment::Shapes => {
                self.params.weights.rect = 1.0;
                self.params.weights.disc = 1.0;
                self.params.weights.oct = 1.0;
                self.params.weights.l = 1.0;
                self.params.weights.star = 1.0;
                self.params.m = 8;
                "varied shapes and diagonal directions"
            }
            Experiment::Cycles => {
                self.params.delta = 0.8;
                "high cycle density"
            }
            Experiment::Junctions => {
                self.params.p_t = self.params.p_t.max(0.25);
                self.params.p_x = self.params.p_x.max(0.15);
                "T and X junctions favored"
            }
            Experiment::CircularRooms => {
                self.params.weights.rect = 0.0;
                self.params.weights.disc = 1.0;
                self.params.weights.oct = 0.0;
                self.params.weights.l = 0.0;
                self.params.weights.star = 0.0;
                "preference for circular rooms"
            }
        };
        self.params_edited();
        self.status = format!("Experiment applied: {note}.");
    }

    /// Updates a single Λ field by dot-path and schedules regeneration.
    ///
    /// # Errors
    /// Returns a validation or deserialization error string if the new value is invalid.
    pub fn change_param(&mut self, path: &str, value: Value) -> Result<(), String> {
        let mut raw = serde_json::to_value(&self.params).unwrap_or(Value::Null);
        set_path(&mut raw, path, value);
        let parsed =
            serde_json::from_value::<Params>(raw).map_err(|e| format!("Invalid value: {e}"))?;
        parsed.validate().map_err(|e| e.to_string())?;
        self.push_undo();
        self.params = parsed;
        self.field_errors.remove(path);
        self.params_edited();
        Ok(())
    }

    pub fn reset_param(&mut self, path: &str) {
        if let Some(def) = get_path(&self.defaults, path).cloned() {
            let _ = self.change_param(path, def);
        }
    }

    pub fn reset_group(&mut self, id: &str) {
        let Some(group) = self.groups.iter().find(|g| g.id == id) else {
            return;
        };
        let mut value = serde_json::to_value(&self.params).unwrap_or(Value::Null);
        for field in group.fields.iter().filter(|f| f.path != "layout") {
            if let Some(def) = get_path(&self.defaults, &field.path).cloned() {
                set_path(&mut value, &field.path, def);
            }
        }
        let title = group.title.clone();
        if let Ok(params) = serde_json::from_value::<Params>(value) {
            self.push_undo();
            self.params = params;
            self.field_errors.clear();
            self.params_edited();
            self.status = format!("{title} parameters restored.");
        }
    }

    pub fn import_json_str(&mut self, text: &str, source: Option<&str>) -> bool {
        let parsed = serde_json::from_str::<Value>(text)
            .map_err(|e| e.to_string())
            .and_then(|value| {
                let raw_params = value.get("params").unwrap_or(&value).clone();
                let params =
                    serde_json::from_value::<Params>(raw_params).map_err(|e| e.to_string())?;
                params.validate().map_err(|e| e.to_string())?;
                Ok((value, params))
            });
        match parsed {
            Ok((value, params)) => {
                self.push_undo();
                self.preset = None;
                if let Some(size) = value
                    .get("size")
                    .and_then(Value::as_str)
                    .and_then(size_from_name)
                {
                    self.size = size;
                    self.defaults =
                        serde_json::to_value(params_of_size(size)).unwrap_or(Value::Null);
                }
                if let Some(seed) = value
                    .get("seed")
                    .and_then(Value::as_u64)
                    .and_then(|s| u32::try_from(s).ok())
                {
                    self.seed = seed;
                }
                self.params = params;
                self.json_error = None;
                self.field_errors.clear();
                self.refresh_changed();
                self.sync_json();
                self.status = source.map_or_else(
                    || "Applied Λ from JSON editor.".into(),
                    |n| format!("Opened {n}."),
                );
                self.request_generate();
                true
            }
            Err(err) => {
                self.json_error = Some(err.clone());
                self.status = format!("Invalid Λ JSON: {err}");
                false
            }
        }
    }

    pub fn save_favorite(&mut self) {
        let name = match &self.preset {
            Some(slug) => format!("{slug} · seed {}", self.seed),
            None => format!("{} · seed {}", size_label(self.size), self.seed),
        };
        self.history.add_favorite(FavoriteEntry {
            name: name.clone(),
            size: size_label(self.size).to_ascii_lowercase(),
            seed: self.seed,
            preset: self.preset.clone(),
            params: self.params.clone(),
        });
        self.host.save_favorites(&self.history.favorites);
        self.status = format!("Saved favorite: {name}.");
    }

    pub fn remove_favorite(&mut self, index: usize) {
        self.history.remove_favorite(index);
        self.host.save_favorites(&self.history.favorites);
    }

    pub fn apply_favorite(&mut self, fav: &FavoriteEntry) {
        self.push_undo();
        let size = size_from_name(&fav.size).unwrap_or(self.size);
        self.size = size;
        self.defaults = serde_json::to_value(params_of_size(size)).unwrap_or(Value::Null);
        self.seed = fav.seed;
        self.preset.clone_from(&fav.preset);
        self.params = fav.params.clone();
        self.field_errors.clear();
        self.refresh_changed();
        self.sync_json();
        self.status = format!("Loaded favorite: {}.", fav.name);
        self.request_generate();
    }

    pub fn select_campaign_floor(&mut self, idx: usize) {
        let Some(map) = &mut self.generated else {
            return;
        };
        let Some(campaign) = &map.campaign else {
            return;
        };
        let Some(floor) = campaign.floors.get(idx).cloned() else {
            return;
        };
        self.floor_index = idx;
        let mesh = Arc::new(build_floor_mesh(&floor, &MeshOptions::default()));
        map.metrics = metrics_of(&floor);
        map.floor = Arc::new(floor);
        map.mesh = mesh;
        self.mesh_revision = self.mesh_revision.wrapping_add(1);
        self.camera_3d.fit_mesh(&map.mesh, self.mesh_revision);
        self.status = format!("Viewing campaign floor F{}.", idx + 1);
    }

    pub fn pin_room_at(&mut self, world: [f64; 2]) {
        // Only pin an existing room under the cursor; never invent a new room in empty space.
        let existing = self
            .generated
            .as_ref()
            .and_then(|map| crate::pick::room_at(&map.floor, world))
            .map(|r| {
                (
                    r.id,
                    r.cls,
                    r.rect,
                    r.shape.clone(),
                    (r.role != Role::Plain).then_some(r.role),
                )
            });
        let Some((room_id, cls, rect, shape, role)) = existing else {
            self.status = "Click an existing room to pin it.".into();
            return;
        };
        if self.pinned_room_at(world).is_some() {
            return;
        }
        self.push_undo();
        self.params.constraints.pinned_rooms.push(PinnedRoom {
            label: Some(format!("Room #{room_id}")),
            cls,
            rect,
            shape: Some(shape),
            role,
        });
        self.params_edited();
        self.status = format!("Pinned Room #{room_id} ({}) in place.", cls.name());
    }

    #[must_use]
    pub fn pinned_room_at(&self, world: [f64; 2]) -> Option<usize> {
        self.params
            .constraints
            .pinned_rooms
            .iter()
            .enumerate()
            .rev()
            .find(|(_, p)| {
                p.shape.as_ref().map_or_else(
                    || {
                        world[0] >= p.rect.x0
                            && world[0] <= p.rect.x1
                            && world[1] >= p.rect.y0
                            && world[1] <= p.rect.y1
                    },
                    |s| crate::pick::point_in_shape(s, world),
                )
            })
            .map(|(i, _)| i)
    }

    #[must_use]
    pub fn forbidden_zone_at(&self, world: [f64; 2]) -> Option<usize> {
        self.params
            .constraints
            .forbidden_zones
            .iter()
            .enumerate()
            .rev()
            .find(|(_, z)| {
                world[0] >= z.x0 && world[0] <= z.x1 && world[1] >= z.y0 && world[1] <= z.y1
            })
            .map(|(i, _)| i)
    }

    pub fn begin_drag_pinned_room(&mut self, idx: usize) {
        if idx < self.params.constraints.pinned_rooms.len() {
            self.push_undo();
            self.dragging_pin = Some(idx);
        }
    }

    pub fn move_pinned_room(&mut self, idx: usize, world: [f64; 2]) {
        let Some(pin) = self.params.constraints.pinned_rooms.get_mut(idx) else {
            return;
        };
        let cx = f64::midpoint(pin.rect.x0, pin.rect.x1);
        let cy = f64::midpoint(pin.rect.y0, pin.rect.y1);
        pin.translate(world[0] - cx, world[1] - cy);
    }

    pub fn finish_drag_pinned_room(&mut self) {
        if let Some(idx) = self.dragging_pin.take() {
            self.params_edited();
            self.status = format!("Moved pinned room #{}.", idx + 1);
        }
    }

    pub fn remove_constraint_at(&mut self, world: [f64; 2]) -> bool {
        if let Some(idx) = self.pinned_room_at(world) {
            self.push_undo();
            self.params.constraints.pinned_rooms.remove(idx);
            self.params_edited();
            self.status = format!("Removed pinned room #{}.", idx + 1);
            return true;
        }
        if let Some(idx) = self.forbidden_zone_at(world) {
            self.push_undo();
            self.params.constraints.forbidden_zones.remove(idx);
            self.params_edited();
            self.status = format!("Removed forbidden zone #{}.", idx + 1);
            return true;
        }
        false
    }

    pub fn add_forbidden_zone(&mut self, a: [f64; 2], b: [f64; 2]) {
        let (x0, x1) = if a[0] <= b[0] {
            (a[0], b[0])
        } else {
            (b[0], a[0])
        };
        let (y0, y1) = if a[1] <= b[1] {
            (a[1], b[1])
        } else {
            (b[1], a[1])
        };
        if (x1 - x0) < 16.0 || (y1 - y0) < 16.0 {
            return;
        }
        self.push_undo();
        self.params
            .constraints
            .forbidden_zones
            .push(WorldRect { x0, y0, x1, y1 });
        self.params_edited();
        self.status = format!("Added forbidden zone ({:.0}×{:.0}).", x1 - x0, y1 - y0);
    }

    pub fn clear_constraints(&mut self) {
        if self.params.constraints.is_empty() {
            return;
        }
        self.push_undo();
        self.params.constraints.pinned_rooms.clear();
        self.params.constraints.forbidden_zones.clear();
        self.params_edited();
        self.status = "Cleared pinned rooms and forbidden zones.".into();
    }

    #[must_use]
    pub fn export_params_json(&self) -> String {
        let export = json!({
            "size": size_label(self.size).to_ascii_lowercase(),
            "seed": self.seed,
            "params": self.params,
        });
        serde_json::to_string_pretty(&export).unwrap_or_default()
    }

    #[must_use]
    pub fn permalink_state(&self) -> PermalinkState {
        PermalinkState {
            size: self.size,
            seed: self.seed,
            preset: self.preset.clone(),
            params: self.params.clone(),
            view_3d: self.view_3d,
            biome: self.biome,
            tint_3d: self.tint_3d,
            walk: self.camera_3d.mode == CameraMode::Walk,
        }
    }

    pub fn sync_permalink(&self) {
        self.host.sync_permalink(&self.permalink_state());
    }

    #[must_use]
    pub fn permalink_url(&self) -> String {
        encode_url(&self.host.lab_base_url(), &self.permalink_state())
    }

    pub fn export_floor(&mut self, kind: ExportKind) {
        let Some(map) = &self.generated else {
            return;
        };
        let dark = self.theme == ThemeChoice::Dark;
        match export_bytes(
            map,
            self.overlays.cells,
            self.overlays.labels,
            dark,
            self.biome,
            self.tex_resolution,
            kind,
        ) {
            Ok(bytes) => {
                let suggested = format!("tapiti-seed-{}-{}", map.seed, kind.file_suffix());
                self.host
                    .request_save_file(&suggested, kind.mime(), kind.extension(), bytes);
                self.status = format!("Exported {}.", kind.label());
            }
            Err(err) => {
                self.status = format!("Export failed: {err}");
            }
        }
    }

    #[must_use]
    pub fn export_svg_string(&self) -> Option<String> {
        let map = self.generated.as_ref()?;
        let style = tapiti_render::Style {
            theme: if self.theme == ThemeChoice::Dark {
                tapiti_render::Theme::Dark
            } else {
                tapiti_render::Theme::Light
            },
            grid: self.overlays.cells,
            labels: self.overlays.labels,
            ..tapiti_render::Style::default()
        };
        Some(tapiti_render::floor_svg(&map.floor, &style))
    }

    #[must_use]
    pub fn map_bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        if let (Some(map), false) = (&self.generated, self.show_building) {
            Some((
                [*map.floor.grid_x.first()?, *map.floor.grid_y.first()?],
                [*map.floor.grid_x.last()?, *map.floor.grid_y.last()?],
            ))
        } else {
            self.building.bounds().or_else(|| {
                let d = &self.generated.as_ref()?.floor;
                Some((
                    [*d.grid_x.first()?, *d.grid_y.first()?],
                    [*d.grid_x.last()?, *d.grid_y.last()?],
                ))
            })
        }
    }

    #[must_use]
    pub const fn showing_building(&self) -> bool {
        (self.show_building || self.generated.is_none()) && self.building.has_layout()
    }
}
