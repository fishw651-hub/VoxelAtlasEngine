//! The Blockbench-informed model workbench.
//!
//! UI state and transient gestures live in `Session`. The model itself remains
//! in `Entry::model`; every committed change goes through one undo entry.

mod io;

use super::model_viewport::OrbitCamera;
use super::*;
use crate::model::{
    face_name, face_texture_coordinate, profile_for_kind, validate_model, CubeNode, ModelConfig,
    ModelEvaluator, ModelNode, ModelProfile, NodeKind, NodePose, PoseMap, Severity, CUBE_ANGLES,
    FACE_LABELS, MAX_MODEL_CUBES,
};
use eframe::egui::Pos2;
use glam::{Mat4, Vec2 as GlamVec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

const SIDE_PANEL: Color32 = Color32::from_rgb(21, 22, 26);
const SIDE_LINE: Color32 = Color32::from_rgb(43, 45, 52);
const SIDE_ACTIVE: Color32 = Color32::from_rgb(31, 44, 34);
const ACCENT: Color32 = Color32::from_rgb(183, 230, 132);
const ACCENT_LINE: Color32 = Color32::from_rgb(76, 110, 70);
const AXIS_X: Color32 = Color32::from_rgb(235, 104, 111);
const AXIS_Y: Color32 = Color32::from_rgb(145, 211, 120);
const AXIS_Z: Color32 = Color32::from_rgb(104, 153, 238);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Model,
    Paint,
    Animate,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Model => "建模",
            Self::Paint => "绘制",
            Self::Animate => "动画",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Move,
    Resize,
    Rotate,
    Pivot,
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Self::Move => "移动",
            Self::Resize => "缩放",
            Self::Rotate => "旋转",
            Self::Pivot => "轴心",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Move => "V",
            Self::Resize => "S",
            Self::Rotate => "R",
            Self::Pivot => "P",
        }
    }

    fn alternate(self) -> Self {
        match self {
            Self::Move => Self::Resize,
            Self::Resize => Self::Move,
            Self::Rotate => Self::Pivot,
            Self::Pivot => Self::Rotate,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Move => "✥",
            Self::Resize => "⤢",
            Self::Rotate => "↻",
            Self::Pivot => "⌖",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PaintTool {
    #[default]
    Brush,
    Erase,
    Pick,
    Fill,
}

#[derive(Clone)]
struct UndoEntry {
    label: String,
    before: ModelConfig,
    after: ModelConfig,
    sequence: u64,
}

#[derive(Clone)]
struct AnimationUndo {
    label: String,
    before: Vec<project::AnimationPreset>,
    after: Vec<project::AnimationPreset>,
    sequence: u64,
}

struct KeyDrag {
    track: Uuid,
    original_tick: u32,
    start_x: f32,
    before: Vec<project::AnimationPreset>,
    changed: bool,
}

enum GestureKind {
    Camera,
    Transform,
    Uv,
    Paint,
    Inspector,
}

struct Gesture {
    label: String,
    before: ModelConfig,
    kind: GestureKind,
    changed: bool,
    drag: Option<DragAction>,
}

#[derive(Clone)]
enum DragAction {
    Move {
        axis: Option<usize>,
        start: Pos2,
        pivot: Vec3,
        plane: bool,
    },
    Resize {
        node: Uuid,
        axis: usize,
        max_side: bool,
        start: Pos2,
    },
    Rotate {
        node: Uuid,
        axis: usize,
        start: Pos2,
        start_angle: f32,
        start_rotation: [f32; 3],
        pivot: Vec3,
    },
    Pivot {
        axis: Option<usize>,
        start: Pos2,
        pivot: Vec3,
    },
    Uv {
        face: usize,
        resize: bool,
        start: Pos2,
        original: [f32; 4],
    },
    Paint {
        last: Option<[u32; 2]>,
        pick_only: bool,
        /// 3D strokes are continuous only within one model face.
        surface: Option<(Uuid, usize)>,
    },
}

#[derive(Default)]
struct PaintState {
    tool: PaintTool,
    color: [u8; 4],
    brush_size: u32,
    recent: Vec<[u8; 4]>,
}

pub struct Session {
    model_id: Option<Uuid>,
    mode: Mode,
    tool: Tool,
    selected: Vec<Uuid>,
    hover: Option<Uuid>,
    active_face: usize,
    camera: OrbitCamera,
    gpu: Option<model_viewport::ModelGpu>,
    texture_revision: u64,
    texture_handle: Option<egui::TextureHandle>,
    ui_texture_revision: u64,
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    gesture: Option<Gesture>,
    paint: PaintState,
    texture_zoom: f32,
    texture_pan: GlamVec2,
    current_viewport: Option<(Rect, Mat4, f32)>,
    need_frame: bool,
    frame_selection: bool,
    rename: Option<(Uuid, String)>,
    notice: Option<(String, f64)>,
    collapsed: HashSet<Uuid>,
    pub(super) helper_open: bool,
    pub(super) export_report: Option<io::ImportReport>,
    animation_preview_preset: Option<Uuid>,
    animation_track: Option<Uuid>,
    tick: u32,
    playing_since: Option<f64>,
    animation_undo: Vec<AnimationUndo>,
    animation_redo: Vec<AnimationUndo>,
    history_sequence: u64,
    key_drag: Option<KeyDrag>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            model_id: None,
            mode: Mode::Model,
            tool: Tool::Move,
            selected: Vec::new(),
            hover: None,
            active_face: 0,
            camera: OrbitCamera::default(),
            gpu: None,
            texture_revision: 1,
            texture_handle: None,
            ui_texture_revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            paint: PaintState {
                tool: PaintTool::Brush,
                color: [255, 255, 255, 255],
                brush_size: 1,
                recent: Vec::new(),
            },
            texture_zoom: 1.0,
            texture_pan: GlamVec2::ZERO,
            current_viewport: None,
            need_frame: true,
            frame_selection: false,
            rename: None,
            notice: None,
            collapsed: HashSet::new(),
            helper_open: false,
            export_report: None,
            animation_preview_preset: None,
            animation_track: None,
            tick: 0,
            playing_since: None,
            animation_undo: Vec::new(),
            animation_redo: Vec::new(),
            history_sequence: 0,
            key_drag: None,
        }
    }
}

impl Session {
    fn reset_for(&mut self, id: Uuid, model: &ModelConfig, profile: ModelProfile) {
        if self.model_id == Some(id) {
            return;
        }
        let gpu = self.gpu.take();
        let texture_handle = self.texture_handle.take();
        *self = Self {
            gpu,
            texture_handle,
            texture_revision: self.texture_revision.wrapping_add(1),
            ..Self::default()
        };
        self.model_id = Some(id);
        self.selected = model
            .nodes
            .iter()
            .find(|node| node.export && node.visible && node.kind.cube().is_some())
            .or_else(|| model.nodes.first())
            .map(|node| node.id)
            .into_iter()
            .collect();
        let _ = profile;
        self.need_frame = true;
    }

    fn selection_primary(&self) -> Option<Uuid> {
        self.selected.last().copied()
    }

    fn retain_valid_selection(&mut self, model: &ModelConfig) {
        let ids: HashSet<_> = model.nodes.iter().map(|node| node.id).collect();
        self.selected.retain(|id| ids.contains(id));
        if self.selected.is_empty() {
            self.selected = model
                .nodes
                .iter()
                .find(|node| node.kind.cube().is_some())
                .map(|node| node.id)
                .into_iter()
                .collect();
        }
    }

    fn select_only(&mut self, id: Option<Uuid>) {
        self.selected.clear();
        if let Some(id) = id {
            self.selected.push(id);
        }
        self.rename = None;
    }

    fn toggle_selected(&mut self, id: Uuid) {
        if let Some(index) = self.selected.iter().position(|selected| *selected == id) {
            self.selected.remove(index);
        } else {
            self.selected.push(id);
        }
    }

    fn begin_gesture(&mut self, label: &str, model: &ModelConfig, kind: GestureKind) {
        if self.gesture.is_some() {
            return;
        }
        self.gesture = Some(Gesture {
            label: label.to_owned(),
            before: model.clone(),
            kind,
            changed: false,
            drag: None,
        });
    }

    fn restore_gesture_before(&mut self, model: &mut ModelConfig) {
        if let Some(gesture) = &self.gesture {
            *model = gesture.before.clone();
        }
    }

    fn finish_gesture(&mut self, model: &mut ModelConfig) -> bool {
        let Some(gesture) = self.gesture.take() else {
            return false;
        };
        if gesture.changed {
            self.need_frame = true;
            self.push_undo(UndoEntry {
                label: gesture.label,
                before: gesture.before,
                after: model.clone(),
                sequence: 0,
            });
            true
        } else {
            false
        }
    }

    fn cancel_gesture(&mut self, model: &mut ModelConfig) {
        if let Some(gesture) = self.gesture.take() {
            *model = gesture.before;
        }
    }

    fn push_undo(&mut self, mut entry: UndoEntry) {
        if entry.before.nodes == entry.after.nodes
            && entry.before.texture == entry.after.texture
            && entry.before.texture_width == entry.after.texture_width
            && entry.before.texture_height == entry.after.texture_height
        {
            return;
        }
        let texture_changed = entry.before.texture != entry.after.texture
            || entry.before.texture_width != entry.after.texture_width
            || entry.before.texture_height != entry.after.texture_height;
        self.history_sequence += 1;
        entry.sequence = self.history_sequence;
        self.undo.push(entry);
        if self.undo.len() > 96 {
            self.undo.remove(0);
        }
        self.redo.clear();
        if texture_changed {
            self.texture_revision = self.texture_revision.wrapping_add(1);
        }
    }

    fn undo(&mut self, model: &mut ModelConfig) -> Option<String> {
        let entry = self.undo.pop()?;
        let label = entry.label.clone();
        let texture_changed = model.texture != entry.before.texture
            || model.texture_width != entry.before.texture_width
            || model.texture_height != entry.before.texture_height;
        *model = entry.before.clone();
        self.redo.push(UndoEntry {
            label: entry.label,
            before: entry.before,
            after: entry.after,
            sequence: entry.sequence,
        });
        if texture_changed {
            self.texture_revision = self.texture_revision.wrapping_add(1);
        }
        self.retain_valid_selection(model);
        self.need_frame = true;
        Some(label)
    }

    fn redo(&mut self, model: &mut ModelConfig) -> Option<String> {
        let entry = self.redo.pop()?;
        let label = entry.label.clone();
        let texture_changed = model.texture != entry.after.texture
            || model.texture_width != entry.after.texture_width
            || model.texture_height != entry.after.texture_height;
        *model = entry.after.clone();
        self.undo.push(UndoEntry {
            label: entry.label,
            before: entry.before,
            after: entry.after,
            sequence: entry.sequence,
        });
        if texture_changed {
            self.texture_revision = self.texture_revision.wrapping_add(1);
        }
        self.retain_valid_selection(model);
        self.need_frame = true;
        Some(label)
    }

    fn push_animation_undo(&mut self, mut entry: AnimationUndo) {
        self.history_sequence += 1;
        entry.sequence = self.history_sequence;
        self.animation_undo.push(entry);
        if self.animation_undo.len() > 64 {
            self.animation_undo.remove(0);
        }
        self.animation_redo.clear();
    }

    fn undo_animation(&mut self, presets: &mut Vec<project::AnimationPreset>) -> Option<String> {
        let entry = self.animation_undo.pop()?;
        let label = entry.label.clone();
        *presets = entry.before.clone();
        self.animation_redo.push(AnimationUndo {
            label: entry.label,
            before: entry.before,
            after: entry.after,
            sequence: entry.sequence,
        });
        self.key_drag = None;
        Some(label)
    }

    fn redo_animation(&mut self, presets: &mut Vec<project::AnimationPreset>) -> Option<String> {
        let entry = self.animation_redo.pop()?;
        let label = entry.label.clone();
        *presets = entry.after.clone();
        self.animation_undo.push(AnimationUndo {
            label: entry.label,
            before: entry.before,
            after: entry.after,
            sequence: entry.sequence,
        });
        self.key_drag = None;
        Some(label)
    }

    /// One chronological history across geometry, pixels and animation poses.
    /// The two stacks keep their own snapshots, but the sequence number on
    /// each entry decides which edit is actually the most recent.
    fn undo_unified(
        &mut self,
        model: &mut ModelConfig,
        presets: &mut Vec<project::AnimationPreset>,
    ) -> Option<String> {
        let geometry = self.undo.last().map_or(0, |entry| entry.sequence);
        let animation = self.animation_undo.last().map_or(0, |entry| entry.sequence);
        if geometry == 0 && animation == 0 {
            return None;
        }
        if animation > geometry {
            self.undo_animation(presets)
        } else {
            self.undo(model)
        }
    }

    fn redo_unified(
        &mut self,
        model: &mut ModelConfig,
        presets: &mut Vec<project::AnimationPreset>,
    ) -> Option<String> {
        let geometry = self.redo.last().map_or(0, |entry| entry.sequence);
        let animation = self.animation_redo.last().map_or(0, |entry| entry.sequence);
        if geometry == 0 && animation == 0 {
            return None;
        }
        // Redo walks the undone edits in the reverse order: the smallest
        // original sequence is the earliest edit that has to be restored.
        if animation != 0 && (geometry == 0 || animation < geometry) {
            self.redo_animation(presets)
        } else {
            self.redo(model)
        }
    }

    fn note(&mut self, ctx: &Context, text: impl Into<String>) {
        self.notice = Some((text.into(), ctx.input(|input| input.time) + 2.5));
    }
}

/// Edit a model immediately and record exactly one undo entry when `edit`
/// reports a real change.
fn immediate_edit(
    session: &mut Session,
    model: &mut ModelConfig,
    label: &str,
    edit: impl FnOnce(&mut ModelConfig) -> bool,
) -> bool {
    let before = model.clone();
    let changed = edit(model);
    if changed {
        session.push_undo(UndoEntry {
            label: label.into(),
            before,
            after: model.clone(),
            sequence: 0,
        });
        session.need_frame = true;
    }
    changed
}

fn animation_edit(
    session: &mut Session,
    presets: &mut Vec<project::AnimationPreset>,
    label: &str,
    edit: impl FnOnce(&mut Vec<project::AnimationPreset>) -> bool,
) -> bool {
    let before = presets.clone();
    let changed = edit(presets);
    if changed {
        session.push_animation_undo(AnimationUndo {
            label: label.into(),
            before,
            after: presets.clone(),
            sequence: 0,
        });
    }
    changed
}

impl App {
    pub(super) fn draw_model_window(&mut self, ctx: &Context, index: usize, project_id: Uuid) {
        if let Some(animation::Target::Preset(entry, preset)) =
            self.tabs[index].open_animation.take()
        {
            self.tabs[index].model_window = Some(entry);
            self.tabs[index].model_focus_preset = Some(preset);
        }
        let Some(id) = self.tabs[index].model_window else {
            return;
        };
        let Some(entry) = self.tabs[index].doc.meta.entry(id) else {
            self.tabs[index].model_window = None;
            return;
        };
        let title = format!("模型工作室 · {}", project::plain(&entry.name));
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([1200., 780.])
            .with_min_inner_size([1040., 700.]);
        let wgpu_state = self.wgpu.clone();
        let mut save_after = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of((project_id, "model studio")),
            builder,
            |ctx, _class| {
                let mut close = ctx.input(|input| input.viewport().close_requested());
                let mut save = ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
                let editor = &mut self.tabs[index];
                let Some(entry) = editor.doc.meta.entry_mut(id) else {
                    close = true;
                    editor.model_window = None;
                    return;
                };
                // Seed models that have not been created yet. These functions
                // only touch a model once, so their effect is persisted below.
                let mut seeded = false;
                if entry.kind == project::Kind::Creature
                    && entry.creature.kind == project::CreatureKind::Animal
                    && seed_animal_model_and_walk(entry)
                {
                    seeded = true;
                }
                if entry.kind == project::Kind::Creature
                    && entry.creature.kind == project::CreatureKind::Humanoid
                    && !entry.model.enabled
                    && entry.creature.skin.pixels.len() == 4096
                {
                    seeded |= seed_humanoid_model(entry);
                }
                let profile = profile_for_kind(entry.kind);
                let session = &mut editor.model_session;
                session.reset_for(id, &entry.model, profile);
                session.retain_valid_selection(&entry.model);
                if let Some(preset) = editor.model_focus_preset.take() {
                    if entry.animation_presets.iter().any(|item| item.id == preset) {
                        session.mode = Mode::Animate;
                        session.animation_preview_preset = Some(preset);
                        session.animation_track = None;
                        session.tick = 0;
                        session.playing_since = None;
                        session.need_frame = true;
                    } else {
                        editor.model_focus_preset = None;
                    }
                }
                let mut changed = seeded;
                let mut delete_after = false;
                let mut export_requested = false;
                let mut import_requested = false;
                let mut undo_requested = false;
                let mut redo_requested = false;

                let panel_frame = Frame::new().fill(SIDE_PANEL).inner_margin(Margin::same(10));
                let top = egui::TopBottomPanel::top("model studio top")
                    .exact_height(46.0)
                    .frame(
                        Frame::new()
                            .fill(HEADER)
                            .inner_margin(Margin::symmetric(12, 0)),
                    )
                    .show(ctx, |ui| {
                        model_top_bar(
                            ui,
                            entry,
                            session,
                            profile,
                            &mut close,
                            &mut save,
                            &mut export_requested,
                            &mut import_requested,
                            &mut delete_after,
                            &mut changed,
                        );
                    });
                let _ = top;

                egui::TopBottomPanel::bottom("model studio status")
                    .exact_height(26.0)
                    .frame(
                        Frame::new()
                            .fill(HEADER)
                            .inner_margin(Margin::symmetric(12, 0)),
                    )
                    .show(ctx, |ui| {
                        model_status_bar(ui, entry, session, profile);
                    });
                if session.mode == Mode::Animate
                    && matches!(entry.kind, project::Kind::Block | project::Kind::Creature)
                {
                    egui::TopBottomPanel::bottom("model animation preview")
                        .resizable(true)
                        .default_height(252.0)
                        .min_height(190.0)
                        .max_height(420.0)
                        .frame(
                            Frame::new()
                                .fill(SIDE_PANEL)
                                .inner_margin(Margin::symmetric(12, 8)),
                        )
                        .show(ctx, |ui| {
                            changed |= animation_preview_panel(ui, ctx, session, entry);
                        });
                }

                egui::SidePanel::left("model studio side left")
                    .default_width(244.0)
                    .min_width(214.0)
                    .max_width(390.0)
                    .resizable(true)
                    .frame(panel_frame)
                    .show(ctx, |ui| {
                        changed |= model_left_panel(ui, ctx, entry, session, profile);
                    });

                egui::SidePanel::right("model studio side right")
                    .default_width(276.0)
                    .min_width(244.0)
                    .max_width(430.0)
                    .resizable(true)
                    .frame(panel_frame)
                    .show(ctx, |ui| {
                        changed |= model_right_panel(ui, ctx, entry, session, profile);
                    });

                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG).inner_margin(Margin::same(0)))
                    .show(ctx, |ui| {
                        changed |=
                            model_center(ui, ctx, wgpu_state.as_ref(), entry, session, profile);
                    });

                // Local model shortcuts are handled only when no text field is
                // editing, so typing a name never triggers tool changes.
                if !ctx.wants_keyboard_input() {
                    let idle = session.gesture.is_none();
                    let plain = ctx.input(|input| {
                        !input.modifiers.command && !input.modifiers.ctrl && !input.modifiers.alt
                    });
                    let keys = ctx.input(|input| {
                        (
                            input.key_pressed(egui::Key::V),
                            input.key_pressed(egui::Key::S),
                            input.key_pressed(egui::Key::R),
                            input.key_pressed(egui::Key::P),
                            input.key_pressed(egui::Key::Z)
                                && !input.modifiers.command
                                && !input.modifiers.ctrl,
                            input.key_pressed(egui::Key::Space),
                            input.key_pressed(egui::Key::F),
                            input.key_pressed(egui::Key::Delete),
                            input.key_pressed(egui::Key::Escape),
                        )
                    });
                    if idle && plain && session.mode == Mode::Model && keys.0 {
                        session.tool = Tool::Move;
                    }
                    if idle && plain && session.mode == Mode::Model && keys.1 {
                        session.tool = Tool::Resize;
                    }
                    if idle && plain && session.mode == Mode::Model && keys.2 {
                        session.tool = Tool::Rotate;
                    }
                    if idle && plain && session.mode == Mode::Model && keys.3 {
                        session.tool = Tool::Pivot;
                    }
                    if idle && plain && keys.4 {
                        session.need_frame = true;
                    }
                    if idle && plain && session.mode == Mode::Model && keys.5 {
                        session.tool = session.tool.alternate();
                    }
                    if idle && plain && keys.6 {
                        session.need_frame = true;
                        session.frame_selection = true;
                    }
                    if idle && plain && keys.7 && session.mode == Mode::Model {
                        delete_selected(session, &mut entry.model);
                        changed = true;
                    }
                    if idle && plain && session.mode == Mode::Paint {
                        if ctx.input(|input| input.key_pressed(egui::Key::B)) {
                            session.paint.tool = PaintTool::Brush;
                        }
                        if ctx.input(|input| input.key_pressed(egui::Key::E)) {
                            session.paint.tool = PaintTool::Erase;
                        }
                        if ctx.input(|input| input.key_pressed(egui::Key::I)) {
                            session.paint.tool = PaintTool::Pick;
                        }
                        if ctx.input(|input| input.key_pressed(egui::Key::G)) {
                            session.paint.tool = PaintTool::Fill;
                        }
                    }
                    if idle
                        && ctx.input(|input| {
                            input.modifiers.command
                                && !input.modifiers.shift
                                && input.key_pressed(egui::Key::D)
                        })
                        && session.mode == Mode::Model
                    {
                        changed |= panels::duplicate_selected(session, &mut entry.model);
                    }
                    if idle && session.mode == Mode::Animate {
                        if let Some(preset_id) = session
                            .animation_preview_preset
                            .or_else(|| entry.animation_presets.first().map(|preset| preset.id))
                        {
                            if ctx.input(|input| input.key_pressed(egui::Key::Space)) {
                                let now = ctx.input(|input| input.time);
                                session.playing_since = if session.playing_since.is_some() {
                                    None
                                } else {
                                    Some(now - f64::from(session.tick) / 20.0)
                                };
                            }
                            if let Some(track) =
                                panels::active_animation_track(session, entry, preset_id)
                            {
                                if ctx.input(|input| input.key_pressed(egui::Key::K)) {
                                    let tick = session.tick;
                                    changed |= animation_edit(
                                        session,
                                        &mut entry.animation_presets,
                                        "插入关键帧",
                                        |presets| {
                                            panels::insert_animation_keyframe(
                                                presets, preset_id, track, tick,
                                            )
                                        },
                                    );
                                }
                                if ctx.input(|input| input.key_pressed(egui::Key::Delete)) {
                                    let tick = session.tick;
                                    changed |= animation_edit(
                                        session,
                                        &mut entry.animation_presets,
                                        "删除关键帧",
                                        |presets| {
                                            let Some(config) = presets
                                                .iter_mut()
                                                .find(|preset| preset.id == preset_id)
                                                .map(|preset| &mut preset.animation)
                                            else {
                                                return false;
                                            };
                                            let before = config.keyframes.len();
                                            config.keyframes.retain(|frame| {
                                                !(frame.actor == Some(track) && frame.tick == tick)
                                            });
                                            config.keyframes.len() != before
                                        },
                                    );
                                }
                            }
                        }
                    }
                    if keys.8 {
                        if session.gesture.is_some() {
                            session.cancel_gesture(&mut entry.model);
                        } else {
                            session.select_only(None);
                        }
                    }
                }
                if !ctx.wants_keyboard_input() {
                    let (undo, redo) = ctx.input_mut(|input| {
                        let redo = input.consume_key(
                            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                            egui::Key::Z,
                        ) || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y);
                        let undo = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z);
                        (undo, redo)
                    });
                    undo_requested |= undo;
                    redo_requested |= redo;
                }
                if undo_requested && session.gesture.is_none() {
                    let undone =
                        session.undo_unified(&mut entry.model, &mut entry.animation_presets);
                    if let Some(label) = undone {
                        changed = true;
                        session.note(ctx, format!("撤销：{label}"));
                    }
                } else if redo_requested && session.gesture.is_none() {
                    let redone =
                        session.redo_unified(&mut entry.model, &mut entry.animation_presets);
                    if let Some(label) = redone {
                        changed = true;
                        session.note(ctx, format!("重做：{label}"));
                    }
                }
                if export_requested {
                    match io::export_bbmodel(entry) {
                        Ok(bytes) => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Blockbench 模型", &["bbmodel"])
                                .set_file_name(format!("{}.bbmodel", io::file_stem(&entry.name)))
                                .save_file()
                            {
                                match std::fs::write(&path, bytes) {
                                    Ok(()) => {
                                        session.note(ctx, format!("已导出 {}", path.display()))
                                    }
                                    Err(error) => session.note(ctx, format!("导出失败：{error}")),
                                }
                            }
                        }
                        Err(error) => session.note(ctx, format!("无法导出：{error}")),
                    }
                }
                if import_requested {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Blockbench 模型", &["bbmodel"])
                        .pick_file()
                    {
                        match io::read_bbmodel(&path) {
                            Ok(report) => {
                                session.export_report = Some(report);
                                session.mode = Mode::Model;
                            }
                            Err(error) => session.note(ctx, format!("无法导入：{error}")),
                        }
                    }
                }
                changed |= io::import_report_ui(ctx, session, &mut entry.model);
                if changed {
                    entry.model.enabled = true;
                    editor.doc.dirty = true;
                }
                if session.gesture.is_some()
                    && !ctx.input(|input| input.viewport().focused.unwrap_or(true))
                {
                    session.cancel_gesture(&mut entry.model);
                }
                if save && session.gesture.is_none() {
                    save_after = true;
                }
                if session.gesture.is_some()
                    && !ctx.input(|input| input.pointer.primary_down())
                    && session.mode != Mode::Paint
                {
                    // Pointer release outside the viewport still commits a
                    // transform once; paint finishes from its own canvas.
                    changed |= session.finish_gesture(&mut entry.model);
                }
                if session.gesture.is_some()
                    && !ctx.input(|input| input.pointer.primary_down())
                    && session.mode == Mode::Paint
                {
                    changed |= session.finish_gesture(&mut entry.model);
                }
                if changed {
                    editor.doc.dirty = true;
                }
                if delete_after {
                    editor.doc.meta.entries.retain(|item| item.id != id);
                    editor.model_window = None;
                } else if close && session.gesture.is_none() {
                    editor.model_window = None;
                }
            },
        );
        if save_after {
            self.save(project_id);
        }
    }
}

fn model_top_bar(
    ui: &mut Ui,
    entry: &mut project::Entry,
    session: &mut Session,
    profile: ModelProfile,
    close: &mut bool,
    save: &mut bool,
    export_requested: &mut bool,
    import_requested: &mut bool,
    delete_after: &mut bool,
    changed: &mut bool,
) {
    ui.horizontal_centered(|ui| {
        ui.label(
            RichText::new("VOXEL ATLAS")
                .size(10.5)
                .strong()
                .color(ACCENT),
        );
        ui.add_space(5.0);
        ui.label(RichText::new("模型工作室").size(13.0).color(MUTED));
        ui.separator();
        let name = ui.add(
            egui::TextEdit::singleline(&mut entry.name)
                .frame(false)
                .desired_width(150.0)
                .font(FontId::proportional(13.0)),
        );
        if name.changed() {
            *changed = true;
        }
        ui.add_space(10.0);
        let modes: &[Mode] = if matches!(entry.kind, project::Kind::Block | project::Kind::Creature)
        {
            &[Mode::Model, Mode::Paint, Mode::Animate]
        } else {
            &[Mode::Model, Mode::Paint]
        };
        for mode in modes {
            let selected = session.mode == *mode;
            let button =
                egui::Button::new(RichText::new(mode.label()).size(12.5).color(if selected {
                    ACCENT
                } else {
                    TEXT
                }))
                .selected(selected)
                .corner_radius(5.0)
                .min_size(vec2(54.0, 26.0));
            let button = if selected {
                button
                    .fill(SIDE_ACTIVE)
                    .stroke(Stroke::new(1.0, ACCENT_LINE))
            } else {
                button.fill(Color32::TRANSPARENT)
            };
            if ui.add(button).clicked() && session.mode != *mode {
                if session.gesture.is_some() {
                    session.cancel_gesture(&mut entry.model);
                }
                session.mode = *mode;
                session.playing_since = None;
                if session.mode == Mode::Animate && session.animation_preview_preset.is_none() {
                    session.animation_preview_preset =
                        entry.animation_presets.first().map(|preset| preset.id);
                }
                session.need_frame = true;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("关闭").clicked() {
                *close = true;
            }
            if ui.button("保存").on_hover_text("Ctrl+S").clicked() {
                *save = true;
            }
            ui.menu_button("更多", |ui| {
                if ui.button("导入 .bbmodel…").clicked() {
                    *import_requested = true;
                    ui.close_menu();
                }
                if ui.button("导出 .bbmodel…").clicked() {
                    *export_requested = true;
                    ui.close_menu();
                }
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "目标：{}",
                        if profile.is_rigged() {
                            "带骨骼生物"
                        } else {
                            "静态方块／物品"
                        }
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                if ui
                    .button(RichText::new("删除模型资源").color(RED))
                    .clicked()
                {
                    *delete_after = true;
                    ui.close_menu();
                }
            });
            ui.add_space(8.0);
        });
    });
}

fn model_status_bar(
    ui: &mut Ui,
    _entry: &project::Entry,
    session: &mut Session,
    profile: ModelProfile,
) {
    ui.horizontal_centered(|ui| {
        let (text, color) = if let Some((notice, until)) = &session.notice {
            if ui.input(|input| input.time) < *until {
                (notice.as_str(), ACCENT)
            } else {
                ("", MUTED)
            }
        } else {
            ("", MUTED)
        };
        if !text.is_empty() {
            ui.label(RichText::new(text).size(11.0).color(color));
        } else {
            let hint = match session.mode {
                Mode::Model => match session.tool {
                    Tool::Move => {
                        "V 移动 · 右键旋转视角 · 中键平移 · 滚轮缩放 · Ctrl 暂停吸附 · Esc 取消"
                    }
                    Tool::Resize => "S 缩放 · 拖动所选立方体的边 · Alt 对称 · Ctrl 暂停吸附",
                    Tool::Rotate => "R 旋转 · 骨骼 15° 步进 · 立方体只用合法档位 · Ctrl 暂停吸附",
                    Tool::Pivot => "P 轴心 · 只移动旋转中心 · Esc 取消",
                },
                Mode::Paint => "B 画笔 · E 橡皮 · I 取色 · G 填充 · 3D 和二维图集写入同一像素",
                Mode::Animate => {
                    "动画编辑 · 菱形移动整帧 · 位置／旋转关键帧 · 数据包逐帧指令（1.19.4 服务端已验证）"
                }
            };
            ui.label(RichText::new(hint).size(10.5).color(MUTED));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let issues: Vec<_> = validate_model(&_entry.model, profile)
                .into_iter()
                .filter(|issue| issue.severity == Severity::Error)
                .collect();
            if issues.is_empty() {
                ui.label(RichText::new("可以导出").size(10.5).color(MUTED));
            } else {
                ui.label(
                    RichText::new(format!("{} 个导出问题", issues.len()))
                        .size(10.5)
                        .color(RED),
                )
                .on_hover_text(
                    issues
                        .iter()
                        .take(5)
                        .map(|issue| issue.message.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            if !session.selected.is_empty() {
                ui.label(
                    RichText::new(format!("已选 {}", session.selected.len()))
                        .size(10.5)
                        .color(MUTED),
                );
                ui.separator();
            }
            let tool_label = match session.mode {
                Mode::Model => session.tool.label(),
                Mode::Paint => match session.paint.tool {
                    PaintTool::Brush => "画笔",
                    PaintTool::Erase => "橡皮",
                    PaintTool::Pick => "取色",
                    PaintTool::Fill => "填充",
                },
                Mode::Animate => "动画",
            };
            ui.label(
                RichText::new(format!("{} · {}", tool_label, session.camera_label()))
                    .size(10.5)
                    .color(MUTED),
            );
        });
    });
}

impl Session {
    fn camera_label(&self) -> &'static str {
        if self.camera.orthographic {
            "正交"
        } else {
            "透视"
        }
    }
}

fn model_center(
    ui: &mut Ui,
    ctx: &Context,
    wgpu: Option<&egui_wgpu::RenderState>,
    entry: &mut project::Entry,
    session: &mut Session,
    profile: ModelProfile,
) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            model_toolbar(ui, entry, session, profile, &mut changed);
        });
        ui.add_space(4.0);
        ui.separator();
        let rect = ui.available_rect_before_wrap();
        let rect = Rect::from_min_max(rect.min, rect.max);
        changed |= model_viewport_ui(ui, ctx, wgpu, entry, session, profile, rect);
    });
    changed
}

fn model_toolbar(
    ui: &mut Ui,
    entry: &mut project::Entry,
    session: &mut Session,
    profile: ModelProfile,
    changed: &mut bool,
) {
    match session.mode {
        Mode::Model => {
            for tool in [Tool::Move, Tool::Resize, Tool::Rotate, Tool::Pivot] {
                if tool == Tool::Pivot
                    && !profile.is_rigged()
                    && session
                        .selection_primary()
                        .and_then(|id| entry.model.node(id))
                        .is_some_and(|node| node.kind.is_group())
                {
                    continue;
                }
                if tool_button(
                    ui,
                    tool.icon(),
                    tool.label(),
                    tool.key(),
                    session.tool == tool,
                )
                .clicked()
                {
                    session.tool = tool;
                }
            }
            ui.separator();
            if ui.button("＋ 方块").on_hover_text("新建立方体").clicked() {
                let parent = parent_for_new(session, &entry.model);
                let id = add_cube(&mut entry.model, parent);
                session.select_only(Some(id));
                *changed = true;
                session.need_frame = true;
            }
            if ui.button("＋ 组").clicked() {
                let parent = session
                    .selection_primary()
                    .and_then(|id| entry.model.node(id))
                    .filter(|node| node.kind.is_group())
                    .map(|node| node.id);
                let mut group =
                    ModelNode::group(format!("组 {}", entry.model.nodes.len() + 1), parent);
                if !profile.is_rigged() {
                    if let Some(data) = group.kind.group_mut() {
                        data.origin = [8.0, 8.0, 8.0];
                    }
                } else if let Some(data) = group.kind.group_mut() {
                    data.origin = selection_pivot(&entry.model, session)
                        .map(|point| point.to_array())
                        .unwrap_or([8.0, 8.0, 8.0]);
                }
                let id = group.id;
                entry.model.nodes.push(group);
                session.select_only(Some(id));
                *changed = true;
                session.need_frame = true;
            }
            ui.separator();
            if ui
                .selectable_label(session.camera.orthographic, "正交")
                .on_hover_text("切换透视／正交；正交适合对齐和正面检查")
                .clicked()
            {
                session.camera.orthographic = !session.camera.orthographic;
                session.need_frame = true;
            }
            ui.menu_button("视角", |ui| {
                for (label, yaw, pitch) in [
                    ("前", 0.0, 0.0),
                    ("后", std::f32::consts::PI, 0.0),
                    ("右", std::f32::consts::FRAC_PI_2, 0.0),
                    ("左", -std::f32::consts::FRAC_PI_2, 0.0),
                    ("上", 0.0, 1.47),
                    ("下", 0.0, -1.47),
                ] {
                    if ui.button(label).clicked() {
                        session.camera.set_view(yaw, pitch);
                        session.need_frame = true;
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button("聚焦所选  F").clicked() {
                    session.need_frame = true;
                    session.frame_selection = true;
                    ui.close_menu();
                }
                if ui.button("聚焦全部").clicked() {
                    session.need_frame = true;
                    session.frame_selection = false;
                    ui.close_menu();
                }
            });
        }
        Mode::Paint => {
            for (tool, label, key) in [
                (PaintTool::Brush, "画笔", "B"),
                (PaintTool::Erase, "橡皮", "E"),
                (PaintTool::Pick, "取色", "I"),
                (PaintTool::Fill, "填充", "G"),
            ] {
                if tool_button(ui, "●", label, key, session.paint.tool == tool).clicked() {
                    session.paint.tool = tool;
                }
            }
            ui.separator();
            ui.label("笔刷");
            ui.add(
                egui::DragValue::new(&mut session.paint.brush_size)
                    .range(1..=16)
                    .suffix(" px"),
            );
            ui.separator();
            ui.label("颜色");
            if ui
                .color_edit_button_srgba_unmultiplied(&mut session.paint.color)
                .changed()
            {
                remember_color(session);
            }
        }
        Mode::Animate => {
            ui.label(
                RichText::new("关键帧编辑与 GPU 预览 · 分部件逐帧指令已在 1.19.4 专用服务器验证，客户端画面未验收。")
                    .size(11.0)
                    .color(MUTED),
            );
        }
    }
}

fn tool_button(ui: &mut Ui, icon: &str, label: &str, key: &str, selected: bool) -> egui::Response {
    let text = format!("{icon}  {label}");
    let button = egui::Button::new(RichText::new(text).size(12.0).color(if selected {
        ACCENT
    } else {
        TEXT
    }))
    .selected(selected)
    .corner_radius(5.0)
    .min_size(vec2(66.0, 28.0));
    let button = if selected {
        button
            .fill(SIDE_ACTIVE)
            .stroke(Stroke::new(1.0, ACCENT_LINE))
    } else {
        button.fill(CONTROL)
    };
    ui.add(button).on_hover_text(format!("{label} · {key}"))
}

fn parent_for_new(session: &Session, model: &ModelConfig) -> Option<Uuid> {
    session.selection_primary().and_then(|id| {
        let node = model.node(id)?;
        if node.kind.is_group() {
            Some(id)
        } else {
            node.parent
        }
    })
}

fn add_cube(model: &mut ModelConfig, parent: Option<Uuid>) -> Uuid {
    let count = model
        .nodes
        .iter()
        .filter(|node| node.kind.cube().is_some())
        .count();
    let offset = (count % 5) as f32;
    let mut cube = CubeNode::default();
    cube.from = [3.0 + offset, 0.0, 3.0 + offset];
    cube.to = [11.0 + offset, 8.0, 11.0 + offset];
    cube.origin = [7.0 + offset, 4.0, 7.0 + offset];
    let mut uvs = [[
        0.0,
        0.0,
        model.texture_width as f32,
        model.texture_height as f32,
    ]; 6];
    let _ = &mut uvs;
    let node = ModelNode::cube(format!("立方体 {}", count + 1), cube, parent);
    let id = node.id;
    model.nodes.push(node);
    id
}

fn delete_selected(session: &mut Session, model: &mut ModelConfig) {
    if session.selected.is_empty() {
        return;
    }
    let mut remove = HashSet::new();
    for id in &session.selected {
        remove.insert(*id);
        for child in model.descendants(*id) {
            remove.insert(child);
        }
    }
    immediate_edit(session, model, "删除部件", |model| {
        let before = model.nodes.len();
        model.nodes.retain(|node| !remove.contains(&node.id));
        model.nodes.len() != before
    });
    session.selected.clear();
}

fn remember_color(session: &mut Session) {
    let color = session.paint.color;
    session.paint.recent.retain(|item| *item != color);
    session.paint.recent.insert(0, color);
    session.paint.recent.truncate(10);
}

fn selection_pivot(model: &ModelConfig, session: &Session) -> Option<Vec3> {
    let mut positions = Vec::new();
    let poses = PoseMap::new();
    let profile = ModelProfile::Rigged;
    let mut evaluator = ModelEvaluator::new(model, profile, &poses);
    for id in top_level_selection(model, &session.selected) {
        let node = model.node(id)?;
        match &node.kind {
            NodeKind::Group(group) => {
                positions.push(
                    evaluator
                        .node_world_matrix(id)
                        .transform_point3(Vec3::from_array(group.origin)),
                );
            }
            NodeKind::Cube(_) => {
                let matrix = evaluator.node_world_matrix(id);
                positions.push(matrix.transform_point3(Vec3::from_array(match &node.kind {
                    NodeKind::Cube(cube) => cube.origin,
                    NodeKind::Group(_) => unreachable!(),
                })));
            }
        }
    }
    (!positions.is_empty())
        .then(|| positions.iter().copied().sum::<Vec3>() / positions.len() as f32)
}

fn top_level_selection(model: &ModelConfig, selected: &[Uuid]) -> Vec<Uuid> {
    let selected_set: HashSet<_> = selected.iter().copied().collect();
    selected
        .iter()
        .copied()
        .filter(|id| {
            !model
                .ancestors(*id)
                .into_iter()
                .any(|ancestor| selected_set.contains(&ancestor))
        })
        .collect()
}

/// Convert the already-existing keyframe sampler into the same additive node
/// poses consumed by `ModelEvaluator`. Both the preview viewport and, later,
/// the data-pack rig compiler must use this conversion.
fn preview_pose_map(entry: &project::Entry, preset_id: Option<Uuid>, tick: u32) -> PoseMap {
    let Some(preset) = entry
        .animation_presets
        .iter()
        .find(|preset| Some(preset.id) == preset_id)
        .or_else(|| entry.animation_presets.first())
    else {
        return PoseMap::new();
    };
    let Some(sampler) = project::AnimationSampler::new(&preset.animation) else {
        return PoseMap::new();
    };
    let Some(timeline) = &preset.animation.timeline else {
        return PoseMap::new();
    };
    let mut poses = PoseMap::new();
    for track in &timeline.tracks {
        let Some(node) = track.model_part else {
            continue;
        };
        let Some(pose) = sampler.local(track.id, tick as f32) else {
            continue;
        };
        let (x, y, z) = pose.rotation.to_euler(glam::EulerRot::XYZ);
        poses.insert(
            node,
            NodePose {
                rotation: [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                position: (pose.position * 16.0).to_array(),
            },
        );
    }
    poses
}

// The panels and viewport are defined in the child modules below. Keeping the
// window shell here makes it easy to verify that every mode shares selection,
// camera and history.
mod panels;
mod viewport_ui;
use panels::*;
use viewport_ui::*;

// Bootstrap functions retained from the original studio. They create an
// editable starting rig once for older creature projects.
fn seed_animal_model_and_walk(entry: &mut project::Entry) -> bool {
    let mut changed = false;
    if !entry.model.enabled {
        entry.model = io::quadruped_model();
        entry.model.enabled = true;
        changed = true;
    }
    if entry
        .animation_presets
        .iter()
        .any(|preset| preset.name.eq_ignore_ascii_case("walk"))
        || entry.animation_presets.len() >= project::ANIMATION_PRESET_LIMIT
    {
        return changed;
    }
    let mut animation = project::AnimationConfig {
        duration: 20,
        ..Default::default()
    };
    let root = project::AnimationTrack::new(
        &entry.name,
        project::AnimationSubject::Project(entry.id),
        None,
    );
    let root_id = root.id;
    let mut tracks = vec![root];
    let mut part_tracks = HashMap::new();
    for node in &entry.model.nodes {
        let parent = node
            .parent
            .and_then(|parent| part_tracks.get(&parent).copied())
            .or(Some(root_id));
        let mut track = project::AnimationTrack::new(
            &node.name,
            project::AnimationSubject::Project(entry.id),
            parent,
        );
        track.model_part = Some(node.id);
        track.offset = panels::model_track_offset(&entry.model, node);
        part_tracks.insert(node.id, track.id);
        tracks.push(track);
    }
    animation.timeline = Some(project::AnimationTimeline {
        tracks,
        easing: project::AnimationEasing::Linear,
        ..Default::default()
    });
    animation.keyframes = [
        (0, [0.0, 0.0, 0.0], [0.0, 0.0]),
        (5, [0.0, 0.04, 0.0], [0.0, -5.0]),
        (10, [0.0, 0.0, 0.0], [0.0, 0.0]),
        (15, [0.0, 0.04, 0.0], [0.0, 5.0]),
        (20, [0.0, 0.0, 0.0], [0.0, 0.0]),
    ]
    .into_iter()
    .map(|(tick, position, rotation)| project::Keyframe {
        actor: Some(root_id),
        tick,
        position,
        rotation,
        ..Default::default()
    })
    .collect();
    for node in &entry.model.nodes {
        let lower = node.name.to_lowercase();
        let Some(actor) = part_tracks.get(&node.id).copied() else {
            continue;
        };
        if lower.contains("leg") || lower.contains("腿") {
            let left = lower.contains("left") || lower.contains("左");
            let front = lower.contains("front") || lower.contains("前");
            let direction = if left == front { 1.0 } else { -1.0 };
            for (tick, swing) in [(0, 28.0), (5, 0.0), (10, -28.0), (15, 0.0), (20, 28.0)] {
                let mut frame = project::Keyframe {
                    actor: Some(actor),
                    tick,
                    ..Default::default()
                };
                frame.roll = direction * swing;
                animation.keyframes.push(frame);
            }
        } else if lower.contains("tail") || lower.contains("尾") {
            for (tick, angle) in [(0, -8.0), (5, 0.0), (10, 8.0), (15, 0.0), (20, -8.0)] {
                animation.keyframes.push(project::Keyframe {
                    actor: Some(actor),
                    tick,
                    rotation: [angle, 0.0],
                    ..Default::default()
                });
            }
        }
    }
    entry.animation_presets.push(project::AnimationPreset {
        id: Uuid::new_v4(),
        name: "walk".into(),
        animation,
    });
    true
}

fn seed_humanoid_model(entry: &mut project::Entry) -> bool {
    if entry.kind == project::Kind::Creature
        && entry.creature.kind == project::CreatureKind::Humanoid
        && !entry.model.enabled
        && entry.creature.skin.pixels.len() == 4096
    {
        let skin = &entry.creature.skin.pixels;
        let mut texture = Vec::with_capacity(256);
        for y in 0..16 {
            for x in 0..16 {
                texture.push(skin[(y * 4) * 64 + x * 4]);
            }
        }
        entry.model.texture = texture;
        entry.model.texture_width = 16;
        entry.model.texture_height = 16;
        entry.model.enabled = true;
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_edit_is_one_undoable_action_and_redo_restores_it() {
        let mut model = ModelConfig::default();
        let mut session = Session::default();
        let original = model.nodes[0].name.clone();
        assert!(immediate_edit(
            &mut session,
            &mut model,
            "重命名",
            |model| {
                model.nodes[0].name = "头部".into();
                true
            }
        ));
        assert_eq!(session.undo.len(), 1);
        assert_eq!(session.redo.len(), 0);
        assert_eq!(session.undo(&mut model).as_deref(), Some("重命名"));
        assert_eq!(model.nodes[0].name, original);
        assert_eq!(session.undo.len(), 0);
        assert_eq!(session.redo.len(), 1);
        assert_eq!(session.redo(&mut model).as_deref(), Some("重命名"));
        assert_eq!(model.nodes[0].name, "头部");
    }

    #[test]
    fn geometry_edits_do_not_reupload_the_atlas_but_pixel_edits_do() {
        let mut model = ModelConfig::default();
        let mut session = Session::default();
        let before = session.texture_revision;
        assert!(immediate_edit(
            &mut session,
            &mut model,
            "移动轴心",
            |model| {
                if let Some(cube) = model.nodes[0].kind.cube_mut() {
                    cube.origin[1] += 1.0;
                    true
                } else {
                    false
                }
            }
        ));
        assert_eq!(session.texture_revision, before);
        assert!(immediate_edit(&mut session, &mut model, "绘制", |model| {
            model.texture[0] = [250, 1, 2, 255];
            true
        }));
        assert_eq!(session.texture_revision, before.wrapping_add(1));
        session.undo(&mut model);
        assert_eq!(session.texture_revision, before.wrapping_add(2));
        let before_shape_undo = session.texture_revision;
        session.undo(&mut model);
        assert_eq!(
            session.texture_revision, before_shape_undo,
            "undoing a geometry-only edit must not upload the atlas"
        );
    }

    #[test]
    fn deleting_a_group_can_be_undone_as_a_whole_subtree() {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        let group = ModelNode::group("躯干".into(), None);
        let group_id = group.id;
        let mut cube = CubeNode::default();
        cube.from = [2.0, 2.0, 2.0];
        cube.to = [5.0, 5.0, 5.0];
        model.nodes.push(group);
        model
            .nodes
            .push(ModelNode::cube("手臂".into(), cube, Some(group_id)));
        let mut session = Session::default();
        session.select_only(Some(group_id));
        delete_selected(&mut session, &mut model);
        assert!(model.nodes.is_empty());
        assert_eq!(session.undo.len(), 1);
        session.undo(&mut model);
        assert_eq!(model.nodes.len(), 2);
        assert_eq!(model.node(group_id).unwrap().name, "躯干");
        assert_eq!(model.cube_count(), 1);
    }

    #[test]
    fn duplicating_a_selected_subtree_gets_new_ids_and_keeps_its_parent() {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        let group = ModelNode::group("组".into(), None);
        let group_id = group.id;
        model.nodes.push(group);
        let cube = ModelNode::cube("立方体".into(), CubeNode::default(), Some(group_id));
        let cube_id = cube.id;
        model.nodes.push(cube);
        let mut session = Session::default();
        session.select_only(Some(cube_id));
        assert!(panels::duplicate_selected(&mut session, &mut model));
        assert_eq!(model.cube_count(), 2);
        let copy_id = session.selection_primary().unwrap();
        assert_ne!(copy_id, cube_id);
        assert_eq!(model.node(copy_id).unwrap().parent, Some(group_id));
        assert_eq!(model.node(copy_id).unwrap().name, "立方体 副本");
        assert_eq!(session.undo.len(), 1);
    }

    #[test]
    fn quadruped_seed_creates_one_walk_preset_and_is_idempotent() {
        let mut entry = project::Entry::new(
            project::Kind::Creature,
            "四足测试",
            "voxel_atlas:quadruped_test",
        );
        assert!(seed_animal_model_and_walk(&mut entry));
        assert_eq!(entry.model.cube_count(), 7);
        assert_eq!(entry.animation_presets.len(), 1);
        assert_eq!(entry.animation_presets[0].name, "walk");
        let timeline = entry.animation_presets[0]
            .animation
            .timeline
            .as_ref()
            .unwrap();
        assert_eq!(timeline.tracks.len(), entry.model.nodes.len() + 1);
        assert!(!seed_animal_model_and_walk(&mut entry));
        assert_eq!(entry.animation_presets.len(), 1);
    }

    #[test]
    fn walk_keyframes_evaluate_to_additive_poses_without_rewriting_the_rig() {
        let mut entry =
            project::Entry::new(project::Kind::Creature, "步态测试", "voxel_atlas:gait_test");
        assert!(seed_animal_model_and_walk(&mut entry));
        let preset = &entry.animation_presets[0];
        let leg = entry
            .model
            .nodes
            .iter()
            .find(|node| node.name.contains("左前腿"))
            .unwrap();
        let poses = preview_pose_map(&entry, Some(preset.id), 0);
        let pose = poses.get(&leg.id).expect("leg has a pose at tick zero");
        assert!(pose.rotation.iter().any(|value| value.abs() > 0.1));
        let neutral = preview_pose_map(&entry, Some(preset.id), 5);
        let neutral_pose = neutral.get(&leg.id).unwrap();
        assert!(neutral_pose
            .rotation
            .iter()
            .all(|value| value.abs() < 0.001));
        // The document remains the rest pose; only the evaluator receives the
        // additive animation pose.
        assert_eq!(leg.kind.cube().unwrap().rotation, [0.0; 3]);
    }

    #[test]
    fn seeded_walk_tracks_carry_joint_offsets_for_runtime_world_poses() {
        let mut entry = project::Entry::new(
            project::Kind::Creature,
            "运行时枢轴测试",
            "voxel_atlas:runtime_pivot_test",
        );
        assert!(seed_animal_model_and_walk(&mut entry));
        let preset = &entry.animation_presets[0];
        let leg = entry
            .model
            .nodes
            .iter()
            .find(|node| node.name.contains("左前腿"))
            .unwrap();
        let track = preset
            .animation
            .timeline
            .as_ref()
            .unwrap()
            .tracks
            .iter()
            .find(|track| track.model_part == Some(leg.id))
            .unwrap();
        let sampler = project::AnimationSampler::new(&preset.animation).unwrap();
        let pose = sampler.sample(0.0).remove(&track.id).unwrap();
        let pivot = leg.kind.cube().unwrap().origin;
        let expected = Vec3::new(pivot[0] / 16.0, pivot[1] / 16.0, pivot[2] / 16.0);
        assert!(
            (pose.position - expected).length() < 0.001,
            "runtime world pivot: {:?}, expected {:?}",
            pose.position,
            expected
        );
    }

    #[test]
    fn animation_edits_insert_pose_keyframes_and_undo_as_one_action() {
        let mut entry = project::Entry::new(
            project::Kind::Creature,
            "关键帧测试",
            "voxel_atlas:keyframe_test",
        );
        assert!(seed_animal_model_and_walk(&mut entry));
        let mut session = Session::default();
        let preset_id = entry.animation_presets[0].id;
        let leg = entry
            .model
            .nodes
            .iter()
            .find(|node| node.name.contains("左前腿"))
            .unwrap()
            .id;
        let timeline = entry.animation_presets[0]
            .animation
            .timeline
            .as_ref()
            .unwrap();
        let track = timeline
            .tracks
            .iter()
            .find(|track| track.model_part == Some(leg))
            .unwrap()
            .id;
        let before = entry.animation_presets[0].animation.keyframes.len();
        let expected = entry.animation_presets[0]
            .animation
            .sampled_key(track, 3)
            .expect("the visible pose can be sampled");
        let insert = |presets: &mut Vec<project::AnimationPreset>| {
            panels::insert_animation_keyframe(presets, preset_id, track, 3)
        };
        assert!(animation_edit(
            &mut session,
            &mut entry.animation_presets,
            "插入关键帧",
            insert
        ));
        let config = &entry.animation_presets[0].animation;
        let frame = config
            .keyframes
            .iter()
            .find(|frame| frame.actor == Some(track) && frame.tick == 3)
            .expect("key inserted at playhead");
        assert_eq!(frame.position, expected.position);
        assert_eq!(frame.rotation, expected.rotation);
        assert_eq!(frame.roll, expected.roll);
        assert_eq!(session.animation_undo.len(), 1);
        assert_eq!(
            session
                .undo_animation(&mut entry.animation_presets)
                .as_deref(),
            Some("插入关键帧")
        );
        assert_eq!(entry.animation_presets[0].animation.keyframes.len(), before);
        assert_eq!(
            session
                .redo_animation(&mut entry.animation_presets)
                .as_deref(),
            Some("插入关键帧")
        );
        assert_eq!(
            entry.animation_presets[0].animation.keyframes.len(),
            before + 1
        );
    }

    #[test]
    fn history_undoes_and_redoes_geometry_and_keys_in_chronological_order() {
        let mut entry = project::Entry::new(
            project::Kind::Creature,
            "统一历史",
            "voxel_atlas:history_test",
        );
        assert!(seed_animal_model_and_walk(&mut entry));
        let mut session = Session::default();
        let original_name = entry.model.nodes[0].name.clone();
        assert!(immediate_edit(
            &mut session,
            &mut entry.model,
            "重命名",
            |model| {
                model.nodes[0].name = "改名后的身体".into();
                true
            }
        ));
        let preset = entry.animation_presets[0].id;
        let track = entry.animation_presets[0]
            .animation
            .timeline
            .as_ref()
            .unwrap()
            .tracks
            .iter()
            .find(|track| track.model_part.is_some())
            .unwrap()
            .id;
        let original_frames = entry.animation_presets[0].animation.keyframes.len();
        assert!(animation_edit(
            &mut session,
            &mut entry.animation_presets,
            "插入关键帧",
            |presets| insert_animation_keyframe(presets, preset, track, 3)
        ));
        assert_eq!(
            session
                .undo_unified(&mut entry.model, &mut entry.animation_presets)
                .as_deref(),
            Some("插入关键帧")
        );
        assert_eq!(
            entry.animation_presets[0].animation.keyframes.len(),
            original_frames
        );
        assert_ne!(entry.model.nodes[0].name, original_name);
        assert_eq!(
            session
                .undo_unified(&mut entry.model, &mut entry.animation_presets)
                .as_deref(),
            Some("重命名")
        );
        assert_eq!(entry.model.nodes[0].name, original_name);
        assert_eq!(
            session
                .redo_unified(&mut entry.model, &mut entry.animation_presets)
                .as_deref(),
            Some("重命名")
        );
        assert_eq!(
            session
                .redo_unified(&mut entry.model, &mut entry.animation_presets)
                .as_deref(),
            Some("插入关键帧")
        );
        assert_eq!(
            entry.animation_presets[0].animation.keyframes.len(),
            original_frames + 1
        );
        assert!(session
            .redo_unified(&mut entry.model, &mut entry.animation_presets)
            .is_none());
    }

    /// Manual release-mode sampling on the documented upper cube count.
    #[test]
    #[ignore = "性能采样"]
    fn bench_model_evaluator_256_cubes() {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        for index in 0..MAX_MODEL_CUBES {
            let offset = (index % 16) as f32;
            let mut cube = CubeNode {
                from: [-12.0 + offset, -4.0, -12.0 + offset],
                to: [-8.0 + offset, 0.0, -8.0 + offset],
                origin: [-10.0 + offset, -2.0, -10.0 + offset],
                ..Default::default()
            };
            cube.rotation[index % 3] = CUBE_ANGLES[index % CUBE_ANGLES.len()];
            model
                .nodes
                .push(ModelNode::cube(format!("cube-{index}"), cube, None));
        }
        let poses = PoseMap::new();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            let evaluator = ModelEvaluator::new(&model, ModelProfile::Static, &poses);
            let scene = evaluator.scene();
            assert_eq!(scene.cubes.len(), MAX_MODEL_CUBES);
            std::hint::black_box(scene);
        }
        println!(
            "PERF evaluator {} cubes x20: {:?}",
            MAX_MODEL_CUBES,
            started.elapsed()
        );
    }
}
