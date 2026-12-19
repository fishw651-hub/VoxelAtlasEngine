use super::{actions::field, *};
use crate::project::{
    AnimationConfig, AnimationCue, AnimationEasing, AnimationMotion, AnimationOperation,
    AnimationPreset, AnimationRoute, AnimationRouteMode, AnimationSubject, AnimationTrack,
    Keyframe, RouteCurve, SoundSource, StageChunks, ANIMATION_PRESET_LIMIT,
};
use eframe::egui::Pos2;
use std::collections::HashSet;

type FrameId = (Option<Uuid>, u32);

#[derive(Clone)]
struct WorldTopMap {
    min_chunk: [i32; 2],
    max_chunk: [i32; 2],
    cells: Vec<String>,
}

#[derive(Clone)]
struct StageScene {
    mesh: std::sync::Arc<Vec<terrain::Vertex>>,
    anchor: [f64; 3],
    origin: glam::IVec3,
    skins: std::sync::Arc<terrain::SkinAtlas>,
    key: ([i32; 2], [i32; 2], i32, u64),
}

impl WorldTopMap {
    fn width(&self) -> usize {
        (self.max_chunk[0] - self.min_chunk[0] + 1) as usize * 16
    }

    fn height(&self) -> usize {
        (self.max_chunk[1] - self.min_chunk[1] + 1) as usize * 16
    }

    fn block(&self, world_x: i32, world_z: i32) -> &str {
        let x = world_x - self.min_chunk[0] * 16;
        let z = world_z - self.min_chunk[1] * 16;
        if x < 0 || z < 0 || x >= self.width() as i32 || z >= self.height() as i32 {
            return "minecraft:air";
        }
        &self.cells[z as usize * self.width() + x as usize]
    }

    fn texture(&self, filter: Option<StageChunks>) -> egui::ColorImage {
        let (x0, z0, w, h) = if let Some(chunks) = filter {
            (
                (chunks.min[0] - self.min_chunk[0]).max(0) as usize * 16,
                (chunks.min[1] - self.min_chunk[1]).max(0) as usize * 16,
                (chunks.max[0] - chunks.min[0] + 1).max(0) as usize * 16,
                (chunks.max[1] - chunks.min[1] + 1).max(0) as usize * 16,
            )
        } else {
            (0, 0, self.width(), self.height())
        };
        let full_w = self.width();
        let mut pixels = Vec::with_capacity(w * h);
        for z in z0..(z0 + h).min(self.height()) {
            for x in x0..(x0 + w).min(full_w) {
                pixels.push(block_map_color(&self.cells[z * full_w + x]));
            }
        }
        let mut image = egui::ColorImage::new([w, h], Color32::TRANSPARENT);
        image.pixels = pixels;
        image
    }
}

fn block_map_color(block: &str) -> Color32 {
    let id = block.split('[').next().unwrap_or(block);
    let color = if id.contains("water") {
        [55, 103, 187]
    } else if id.contains("lava") {
        [219, 105, 35]
    } else if id.contains("grass") || id.contains("moss") {
        [93, 156, 70]
    } else if id.contains("leaves") || id.contains("vine") {
        [54, 117, 54]
    } else if id.contains("sand") || id.contains("sandstone") {
        [214, 200, 145]
    } else if id.contains("gravel") || id.contains("cobble") || id.contains("stone") {
        [137, 141, 148]
    } else if id.contains("dirt") || id.contains("mud") {
        [122, 86, 57]
    } else if id.contains("planks") || id.contains("log") || id.contains("wood") {
        [157, 119, 75]
    } else if id.contains("snow") || id.contains("white") || id.contains("quartz") {
        [230, 234, 236]
    } else if id.contains("brick") || id.contains("nether") {
        [130, 63, 57]
    } else if id.contains("glass") || id.contains("air") {
        [30, 37, 44]
    } else {
        let hash = id.bytes().fold(0u32, |acc, byte| {
            acc.wrapping_mul(31).wrapping_add(u32::from(byte))
        });
        [
            95 + (hash & 63) as u8,
            95 + ((hash >> 6) & 63) as u8,
            95 + ((hash >> 12) & 63) as u8,
        ]
    };
    Color32::from_rgb(color[0], color[1], color[2])
}

#[derive(Clone, Copy, Debug, Hash)]
pub(super) enum Target {
    File(Uuid),
    Preset(Uuid, Uuid),
}

#[derive(Clone, Default)]
struct State {
    tab: usize,
    track: Option<Uuid>,
    tick: u32,
    playing_since: Option<f64>,
    route: Option<Uuid>,
    motion: Option<Uuid>,
    cue: Option<Uuid>,
    route_tool: bool,
    route_speed: f32,
    image: Option<egui::TextureHandle>,
    stage_map_image: Option<egui::TextureHandle>,
    auto_key: bool,
    selected_only: bool,
    frames: HashSet<FrameId>,
    frame_drag: Option<(FrameId, i64)>,
    posing: bool,
    layout_tool: bool,
    drag_track: Option<Uuid>,
    drag_ground: Option<[f32; 3]>,
    drag_offset: Option<[f32; 3]>,
    actor_search: String,
    map_drag_start: Option<[i32; 2]>,
    stage_camera: Option<terrain::Camera>,
    stage_camera_key: Option<([i32; 2], [i32; 2], i32)>,
    playback_speed: f32,
    playback_anchor: u32,
    preview_loop: bool,
    loop_in: Option<u32>,
    loop_out: Option<u32>,
    show_boundary: bool,
    show_routes: bool,
    show_labels: bool,
    follow_selected: bool,
    view_defaults: bool,
    gizmo_axis: Option<usize>,
    gizmo_start_s: Option<f32>,
    gizmo_start_position: Option<[f32; 3]>,
    gizmo_original_offset: Option<[f32; 3]>,
    gizmo_key: Option<Keyframe>,
    gizmo_start_angle: Option<f32>,
    gizmo_last_angle: Option<f32>,
    gizmo_accum_angle: f32,
    gizmo_start_scale: Option<f32>,
    gizmo_start_yaw: Option<f32>,
    motion_drag: Option<(Uuid, u8, f32, f32, u32, u32)>,
}

impl App {
    pub(super) fn draw_animation_window(&mut self, ctx: &Context, index: usize, project_id: Uuid) {
        let Some(target) = self.tabs[index].open_animation else {
            return;
        };
        let top_map = if let Target::File(id) = target {
            let doc = &self.tabs[index].doc;
            doc.meta.entry(id).and_then(|entry| {
                let chunks = entry.animation.stage.chunks.unwrap_or_else(|| {
                    let cx = doc.world.focus[0].div_euclid(16);
                    let cz = doc.world.focus[2].div_euclid(16);
                    StageChunks {
                        min: [cx - 2, cz - 2],
                        max: [cx + 2, cz + 2],
                    }
                });
                let min = [chunks.min[0] - 2, chunks.min[1] - 2];
                let max = [chunks.max[0] + 2, chunks.max[1] + 2];
                doc.world
                    .snapshot_top_blocks(min, max)
                    .ok()
                    .map(|cells| WorldTopMap {
                        min_chunk: min,
                        max_chunk: max,
                        cells,
                    })
            })
        } else {
            None
        };
        let atlas = self.atlas.clone();
        let entities = self.entities.clone();
        let stage_scene = if let Target::File(id) = target {
            let doc = &self.tabs[index].doc;
            doc.meta.entry(id).map(|entry| {
                let stage = entry.animation.stage;
                let empty = entry
                    .animation
                    .timeline
                    .as_ref()
                    .is_none_or(|timeline| timeline.tracks.is_empty());
                let chunks = stage.chunks.unwrap_or_else(|| {
                    if empty {
                        let cx = doc.world.focus[0].div_euclid(16);
                        let cz = doc.world.focus[2].div_euclid(16);
                        StageChunks {
                            min: [cx - 2, cz - 2],
                            max: [cx + 2, cz + 2],
                        }
                    } else {
                        StageChunks {
                            min: [-1, -1],
                            max: [0, 0],
                        }
                    }
                });
                let anchor = if stage.chunks.is_some() {
                    stage.anchor()
                } else if empty {
                    [
                        (chunks.min[0] as f64 + chunks.max[0] as f64 + 1.) * 8.,
                        stage.floor_y.unwrap_or(0) as f64,
                        (chunks.min[1] as f64 + chunks.max[1] as f64 + 1.) * 8.,
                    ]
                } else {
                    stage.anchor()
                };
                let key = (
                    chunks.min,
                    chunks.max,
                    stage.floor_y.unwrap_or(0),
                    doc.world.revision,
                );
                let cache_id = egui::Id::new((project_id, target, "stage-scene"));
                let cached = ctx
                    .data(|data| data.get_temp::<StageScene>(cache_id))
                    .filter(|scene| scene.key == key);
                if let Some(scene) = cached {
                    return scene;
                }
                let origin = glam::IVec3::new(
                    anchor[0].floor() as i32,
                    anchor[1].floor() as i32,
                    anchor[2].floor() as i32,
                );
                let scene = doc
                    .world
                    .view_at(origin.x, origin.z)
                    .map(|view| StageScene {
                        mesh: terrain::mesh(&view, origin, &atlas),
                        anchor,
                        origin,
                        skins: self.tabs[index].skin_atlas.clone(),
                        key,
                    })
                    .unwrap_or_else(|_| StageScene {
                        mesh: std::sync::Arc::new(Vec::new()),
                        anchor,
                        origin,
                        skins: self.tabs[index].skin_atlas.clone(),
                        key,
                    });
                ctx.data_mut(|data| data.insert_temp(cache_id, scene.clone()));
                scene
            })
        } else {
            None
        };
        let builder = egui::ViewportBuilder::default()
            .with_title("动画编辑器")
            .with_inner_size([1360., 880.])
            .with_min_inner_size([960., 660.]);
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of((project_id, "animations")),
            builder,
            |ctx, class| {
                let history = self.tabs[index].begin_history(ctx);
                let mut close = class != egui::ViewportClass::Embedded
                    && ctx.input(|input| input.viewport().close_requested());
                let mut save = ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
                let mut draw = |ui: &mut Ui| {
                    let editor = &mut self.tabs[index];
                    if editor.back_button(ui) {
                        return;
                    }
                    let reference = match target {
                        Target::File(id) | Target::Preset(_, id) => id,
                    };
                    if let Some(destination) =
                        navigation::references(ui, &editor.doc.meta, reference)
                    {
                        editor.jump(ctx, navigation::Location::Animation(target), destination);
                        return;
                    }
                    let assets = editor.doc.meta.entries.clone();
                    let (name, config, file) = match target {
                        Target::File(id) => {
                            let Some(entry) = editor.doc.meta.entry_mut(id) else {
                                close = true;
                                return;
                            };
                            (&mut entry.name, &mut entry.animation, true)
                        }
                        Target::Preset(entry, id) => {
                            let Some(preset) = editor.doc.meta.entry_mut(entry).and_then(|entry| {
                                entry
                                    .animation_presets
                                    .iter_mut()
                                    .find(|preset| preset.id == id)
                            }) else {
                                close = true;
                                return;
                            };
                            (&mut preset.name, &mut preset.animation, false)
                        }
                    };
                    editor.doc.dirty |= config.timeline.is_none();
                    config.upgrade(&assets);
                    if let Target::Preset(owner, _) = target {
                        if let Some(entry) = assets.iter().find(|entry| entry.id == owner) {
                            let track = config
                                .timeline
                                .as_ref()
                                .unwrap()
                                .tracks
                                .iter()
                                .find(|track| track.subject == AnimationSubject::Project(owner))
                                .map(|track| track.id);
                            if let Some(track) = track {
                                editor.doc.dirty |= config.add_humanoid_joints(track, entry);
                            }
                        }
                    }
                    let key = egui::Id::new((project_id, target, "timeline"));
                    let mut state = ctx
                        .data(|data| data.get_temp::<State>(key))
                        .unwrap_or_default();
                    ui.horizontal(|ui| {
                        editor.doc.dirty |= ui.add(field(name).desired_width(175.)).changed();
                        save |= ui.button("保存项目").clicked();
                        close |= ui.button("关闭").clicked();
                        if ui.button("复制播放命令").clicked() {
                            let command = match target {
                                Target::File(id) => {
                                    format!("/function voxel_atlas:animations/{id}/play")
                                }
                                Target::Preset(_, id) => {
                                    format!("/function voxel_atlas:animations/{id}/play")
                                }
                            };
                            ctx.copy_text(command);
                        }
                    });
                    if editor.status.1 {
                        ui.colored_label(RED, &editor.status.0);
                    }
                    editor.doc.dirty |= workspace(
                        ui,
                        &assets,
                        config,
                        file,
                        &mut state,
                        &atlas,
                        &entities,
                        top_map.as_ref(),
                        stage_scene.as_ref(),
                    );
                    ctx.data_mut(|data| data.insert_temp(key, state));
                };
                if class == egui::ViewportClass::Embedded {
                    egui::Window::new("动画编辑器")
                        .default_size([850., 640.])
                        .show(ctx, draw);
                } else {
                    egui::CentralPanel::default().show(ctx, &mut draw);
                }
                self.tabs[index].end_history(ctx, history);
                if close {
                    self.tabs[index].open_animation = None;
                }
                if save {
                    self.save(project_id);
                }
            },
        );
    }
}

pub(super) fn presets(ui: &mut Ui, entry: &mut Entry, request: &mut Option<Target>) -> bool {
    ui.separator();
    ui.strong("动画预设");
    let mut remove = None;
    for preset in &entry.animation_presets {
        ui.horizontal(|ui| {
            if ui.button(&preset.name).clicked() {
                *request = Some(Target::Preset(entry.id, preset.id));
            }
            if ui.small_button("删除").clicked() {
                remove = Some(preset.id);
            }
        });
    }
    if let Some(id) = remove {
        entry.animation_presets.retain(|preset| preset.id != id);
        return true;
    }
    if ui
        .add_enabled(
            entry.animation_presets.len() < ANIMATION_PRESET_LIMIT,
            egui::Button::new("＋ 新建动画预设"),
        )
        .clicked()
    {
        let id = new_preset(entry);
        *request = Some(Target::Preset(entry.id, id));
        return true;
    }
    false
}

pub(super) fn new_preset(entry: &mut Entry) -> Uuid {
    let id = Uuid::new_v4();
    let track = AnimationTrack::new(&entry.name, AnimationSubject::Project(entry.id), None);
    let mut animation = AnimationConfig::default();
    animation.add_object(track, std::slice::from_ref(entry));
    entry.animation_presets.push(AnimationPreset {
        id,
        name: format!("动作 {}", entry.animation_presets.len() + 1),
        animation,
    });
    id
}

fn workspace(
    ui: &mut Ui,
    entries: &[Entry],
    config: &mut AnimationConfig,
    file: bool,
    state: &mut State,
    atlas: &std::sync::Arc<Atlas>,
    entities: &std::sync::Arc<terrain::EntityAtlas>,
    top_map: Option<&WorldTopMap>,
    stage_scene: Option<&StageScene>,
) -> bool {
    let now = ui.input(|input| input.time);
    if state.playback_speed <= 0. {
        state.playback_speed = 1.;
    }
    if !state.view_defaults {
        state.view_defaults = true;
        state.show_boundary = true;
        state.show_routes = true;
        state.show_labels = true;
    }
    let mut loop_a = state.loop_in.unwrap_or(0).min(config.duration);
    let mut loop_b = state
        .loop_out
        .unwrap_or(config.duration)
        .min(config.duration);
    if loop_a >= loop_b {
        loop_a = 0;
        loop_b = config.duration;
    }
    if let Some(start) = state.playing_since {
        let elapsed = ((now - start) * 20. * f64::from(state.playback_speed)).max(0.);
        let raw = f64::from(state.playback_anchor) + elapsed;
        if state.preview_loop && loop_b > loop_a {
            let span = f64::from(loop_b - loop_a);
            state.tick = loop_a + (raw - f64::from(loop_a)).rem_euclid(span).floor() as u32;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(25));
        } else if raw >= f64::from(config.duration) {
            state.tick = config.duration;
            state.playing_since = None;
        } else {
            state.tick = raw.floor() as u32;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(25));
        }
    }
    state.tick = state.tick.min(config.duration);
    if !ui.ctx().wants_keyboard_input() {
        let key = |ui: &Ui, key: egui::Key, modifiers: egui::Modifiers| {
            ui.input_mut(|input| input.consume_key(modifiers, key))
        };
        if key(ui, egui::Key::Space, egui::Modifiers::NONE) {
            state.playing_since = match state.playing_since {
                Some(_) => None,
                None => {
                    state.playback_anchor = if state.tick >= config.duration {
                        0
                    } else {
                        state.tick
                    };
                    Some(
                        now - f64::from(state.tick - state.playback_anchor)
                            / (20. * f64::from(state.playback_speed)),
                    )
                }
            };
        }
        let step = if key(ui, egui::Key::ArrowRight, egui::Modifiers::SHIFT) {
            Some(5i64)
        } else if key(ui, egui::Key::ArrowRight, egui::Modifiers::NONE) {
            Some(1)
        } else if key(ui, egui::Key::ArrowLeft, egui::Modifiers::SHIFT) {
            Some(-5)
        } else if key(ui, egui::Key::ArrowLeft, egui::Modifiers::NONE) {
            Some(-1)
        } else {
            None
        };
        if let Some(step) = step {
            state.playing_since = None;
            state.tick = (i64::from(state.tick) + step).clamp(0, i64::from(config.duration)) as u32;
        }
        if key(ui, egui::Key::Home, egui::Modifiers::NONE) {
            state.playing_since = None;
            state.tick = 0;
        }
        if key(ui, egui::Key::End, egui::Modifiers::NONE) {
            state.playing_since = None;
            state.tick = config.duration;
        }
        if key(ui, egui::Key::L, egui::Modifiers::NONE) {
            state.preview_loop = !state.preview_loop;
        }
    }
    state.frames.retain(|&(actor, tick)| {
        config
            .keyframes
            .iter()
            .any(|frame| frame.actor == actor && frame.tick == tick)
    });
    let height = (ui.available_height() - 205.).max(200.);
    let mut changed = false;
    ui.columns(2, |columns| {
        columns[0].vertical(|ui| {
            transport_bar(ui, config, state, now);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut state.auto_key, "自动关键帧");
                ui.checkbox(&mut state.show_boundary, "边界");
                ui.checkbox(&mut state.show_routes, "路线");
                ui.checkbox(&mut state.show_labels, "标签");
                ui.checkbox(&mut state.follow_selected, "跟随所选")
                    .on_hover_text("镜头目标跟随选中演员；仍可自由环绕并改回全舞台取景");
                if file {
                    if ui
                        .selectable_label(!state.layout_tool, "拖动姿势")
                        .on_hover_text("拖动选中的演员调整当前姿势；开启自动关键帧会写入关键帧。")
                        .clicked()
                    {
                        state.layout_tool = false;
                    }
                    if ui
                        .selectable_label(state.layout_tool, "拖动摆放")
                        .on_hover_text("在舞台地面上移动演员的固定位置，整个演出一起移动。")
                        .clicked()
                    {
                        state.layout_tool = true;
                        state.route_tool = false;
                    }
                }
                if let Some(track) = state.track {
                    if ui.small_button("复制上一帧姿势").clicked() {
                        changed |= copy_pose(config, track, state.tick, false);
                    }
                    if ui.small_button("镜像到对侧").clicked() {
                        changed |= copy_pose(config, track, state.tick, true);
                    }
                }
            });
            changed |= preview(
                ui,
                entries,
                config,
                state,
                height - 58.,
                atlas,
                entities,
                top_map,
                stage_scene,
            );
        });
        columns[1].vertical(|ui| {
            ui.horizontal(|ui| {
                let tabs: &[&str] = if file {
                    &["属性", "演员", "舞台", "片段与操作", "精细调整"]
                } else {
                    &["属性", "父子级", "路线与操作", "精细调整"]
                };
                for (index, name) in tabs.iter().enumerate() {
                    ui.selectable_value(&mut state.tab, index, *name);
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("animation controls")
                .max_height(height - 30.)
                .show(ui, |ui| {
                    changed |= match state.tab {
                        0 => properties(ui, config, state),
                        1 if file => actors_panel(ui, config, entries, state),
                        1 => hierarchy(ui, config, entries, state),
                        2 if file => stage_settings(ui, config, state, top_map),
                        2 => routes_and_cues(ui, config, state),
                        3 if file => routes_and_cues(ui, config, state),
                        3 => settings(ui, config, file),
                        _ => settings(ui, config, file),
                    };
                });
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("关键帧");
        ui.checkbox(&mut state.selected_only, "只看选中轨道");
    });
    let duration = config.duration;
    egui::ScrollArea::vertical()
        .id_salt("keyframe timeline")
        .max_height(172.)
        .show(ui, |ui| {
            let rows: Vec<(Uuid, String, bool)> = config
                .timeline
                .as_ref()
                .unwrap()
                .tracks
                .iter()
                .map(|track| (track.id, track.name.clone(), track.parent.is_none()))
                .collect();
            for (id, name, root) in rows {
                if !state.selected_only || state.track == Some(id) {
                    timeline_row(ui, config, state, Some(id), &name, duration);
                    if root {
                        changed |= actor_motion_row(ui, config, state, id, duration);
                    }
                }
            }
            cue_timeline_row(ui, config, state, duration);
            if !state.selected_only || state.track.is_none() {
                timeline_row(ui, config, state, None, "全局事件", duration);
            }
        });
    if ui.input(|input| input.pointer.primary_released()) {
        if let Some((_, delta)) = state.frame_drag.take() {
            changed |= move_frames(config, state, delta);
        }
    }
    changed
}

fn transport_seek(state: &mut State, tick: u32, pause: bool, now: f64, duration: u32) {
    state.tick = tick.min(duration);
    state.playback_anchor = state.tick;
    state.playing_since = if pause { None } else { Some(now) };
}

fn transport_bar(ui: &mut Ui, config: &AnimationConfig, state: &mut State, now: f64) {
    let was_playing = state.playing_since.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui.button("⏮").on_hover_text("回到开头").clicked() {
            transport_seek(state, 0, true, now, config.duration);
        }
        if ui.button("◀").on_hover_text("上一 tick（,）").clicked() {
            transport_seek(
                state,
                state.tick.saturating_sub(1),
                true,
                now,
                config.duration,
            );
        }
        let playing = state.playing_since.is_some();
        if ui
            .add(egui::Button::new(if playing {
                "⏸ 暂停"
            } else {
                "▶ 播放"
            }))
            .on_hover_text("空格 播放/暂停")
            .clicked()
        {
            if playing {
                state.playing_since = None;
            } else {
                let a = state.loop_in.unwrap_or(0).min(config.duration);
                let b = state
                    .loop_out
                    .unwrap_or(config.duration)
                    .min(config.duration);
                if state.preview_loop && a < b && (state.tick < a || state.tick >= b) {
                    state.tick = a;
                } else if state.tick >= config.duration {
                    state.tick = if state.preview_loop && a < b { a } else { 0 };
                }
                state.playback_anchor = state.tick;
                state.playing_since = Some(now);
            }
            ui.ctx().request_repaint();
        }
        if ui.button("▶").on_hover_text("下一 tick（.）").clicked() {
            transport_seek(
                state,
                state.tick.saturating_add(1),
                true,
                now,
                config.duration,
            );
        }
        if ui.button("⏭").on_hover_text("到终点").clicked() {
            transport_seek(state, config.duration, true, now, config.duration);
        }
        if ui.button("⏹").on_hover_text("停止并回到范围起点").clicked() {
            let start = if state.preview_loop {
                state.loop_in.unwrap_or(0)
            } else {
                0
            };
            transport_seek(state, start, true, now, config.duration);
        }
        let speed_changed = ui
            .add(
                egui::DragValue::new(&mut state.playback_speed)
                    .speed(0.05)
                    .range(0.1..=4.0)
                    .prefix("速度 ")
                    .suffix("×"),
            )
            .changed();
        if speed_changed && was_playing {
            state.playback_anchor = state.tick;
            state.playing_since = Some(now);
        }
        ui.checkbox(&mut state.preview_loop, "预览循环")
            .on_hover_text("只影响编辑器回放，不改变动画文件的保持/循环导出设置");
        if ui.button("设入点").clicked() {
            state.loop_in = Some(state.tick);
        }
        if ui.button("设出点").clicked() {
            state.loop_out = Some(state.tick);
        }
        if ui.button("清除区间").clicked() {
            state.loop_in = None;
            state.loop_out = None;
        }
        if ui
            .add(egui::Slider::new(&mut state.tick, 0..=config.duration).suffix(" tick"))
            .changed()
        {
            state.playing_since = None;
            state.playback_anchor = state.tick;
        }
    });
    ui.horizontal_wrapped(|ui| {
        let a = state.loop_in.unwrap_or(0).min(config.duration);
        let b = state
            .loop_out
            .unwrap_or(config.duration)
            .min(config.duration);
        ui.label(format!(
            "tick {} / {}  ·  {:.2} 秒  ·  20 tick/秒  ·  {:.0}%",
            state.tick,
            config.duration,
            state.tick as f32 / 20.,
            if config.duration == 0 {
                0.
            } else {
                state.tick as f32 * 100. / config.duration as f32
            }
        ));
        if state.loop_in.is_some() || state.loop_out.is_some() {
            ui.label(format!("预览区间 {a}..{b}"));
        }
        if state.preview_loop {
            ui.colored_label(
                Color32::from_rgb(120, 195, 235),
                "循环预览开启（不修改导出）",
            );
        }
    });
}

fn actor_motion_row(
    ui: &mut Ui,
    config: &mut AnimationConfig,
    state: &mut State,
    track_id: Uuid,
    duration: u32,
) -> bool {
    let Some(timeline) = config.timeline.as_ref() else {
        return false;
    };
    let motion_ids: Vec<Uuid> = timeline
        .motions
        .iter()
        .filter(|motion| motion.track == track_id)
        .map(|motion| motion.id)
        .collect();
    let mut create = false;
    let mut selected = None;
    ui.horizontal(|ui| {
        ui.small("└ 移动轨");
        if ui
            .small_button("＋片段")
            .on_hover_text("在这个演员的轨道上新建移动片段")
            .clicked()
        {
            create = true;
        }
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 21.), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3., INSET);
        let x = |tick: u32| rect.left() + rect.width() * tick as f32 / duration.max(1) as f32;
        for motion in timeline
            .motions
            .iter()
            .filter(|motion| motion.track == track_id)
        {
            let left = x(motion.start);
            let right = x(motion.start.saturating_add(motion.duration)).max(left + 3.);
            let bar =
                Rect::from_min_max(pos2(left, rect.top() + 4.), pos2(right, rect.bottom() - 4.));
            let color = if state.motion == Some(motion.id) {
                Color32::from_rgb(255, 194, 92)
            } else {
                Color32::from_rgb(83, 155, 193)
            };
            painter.rect_filled(bar, 2., color);
            let label = timeline
                .routes
                .iter()
                .find(|route| route.id == motion.route)
                .map_or("移动", |route| route.name.as_str());
            painter.text(
                bar.left_top() + vec2(4., 1.),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(10.),
                Color32::from_black_alpha(220),
            );
            let response = ui.interact(
                bar,
                ui.id().with(("animation motion bar", motion.id)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() {
                selected = Some((motion.id, motion.start));
                state.route = Some(motion.route);
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let kind = if (pointer.x - bar.left()).abs() <= 7. {
                        1
                    } else if (pointer.x - bar.right()).abs() <= 7. {
                        2
                    } else {
                        0
                    };
                    state.motion_drag = Some((
                        motion.id,
                        kind,
                        pointer.x,
                        rect.width() / duration.max(1) as f32,
                        motion.start,
                        motion.duration,
                    ));
                }
            }
        }
    });
    let mut changed = false;
    if let Some((id, kind, start_x, tick_width, original_start, original_duration)) =
        state.motion_drag
    {
        if ui.input(|input| input.pointer.primary_down()) {
            if let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) {
                let delta = ((pointer.x - start_x) / tick_width.max(0.01)).round() as i64;
                let timeline = config.timeline.as_mut().unwrap();
                let Some(index) = timeline.motions.iter().position(|m| m.id == id) else {
                    state.motion_drag = None;
                    return changed;
                };
                let track = timeline.motions[index].track;
                let overlap = |start: u32, duration: u32| {
                    timeline.motions.iter().any(|other| {
                        other.id != id
                            && other.track == track
                            && start < other.start.saturating_add(other.duration)
                            && other.start < start.saturating_add(duration)
                    })
                };
                let original_end = original_start.saturating_add(original_duration);
                let (new_start, new_duration) = match kind {
                    1 => {
                        let start = (i64::from(original_start) + delta)
                            .clamp(0, i64::from(original_end.saturating_sub(1)))
                            as u32;
                        (start, original_end.saturating_sub(start).max(1))
                    }
                    2 => {
                        let end = (i64::from(original_end) + delta)
                            .clamp(i64::from(original_start + 1), i64::from(config.duration))
                            as u32;
                        (original_start, end.saturating_sub(original_start).max(1))
                    }
                    _ => {
                        let start = (i64::from(original_start) + delta).clamp(
                            0,
                            i64::from(config.duration.saturating_sub(original_duration)),
                        ) as u32;
                        (start, original_duration)
                    }
                };
                if (new_start, new_duration) != (original_start, original_duration)
                    && !overlap(new_start, new_duration)
                {
                    let motion = &mut timeline.motions[index];
                    motion.start = new_start;
                    motion.duration =
                        new_duration.clamp(1, config.duration.saturating_sub(new_start).max(1));
                    changed = true;
                }
            }
        } else {
            state.motion_drag = None;
        }
    }
    if let Some((motion, start)) = selected {
        state.motion = Some(motion);
        state.track = Some(track_id);
        state.tick = start.min(duration);
        state.playing_since = None;
        state.tab = 3;
    }
    if create {
        if let Some(track) = config
            .timeline
            .as_ref()
            .and_then(|timeline| timeline.tracks.iter().find(|track| track.id == track_id))
            .cloned()
        {
            let yaw = track
                .scene
                .as_ref()
                .map_or(0., |scene| scene.base_yaw)
                .to_radians();
            let start = glam::Vec3::from_array(track.offset);
            let forward = glam::Vec3::new(-yaw.sin(), 0., yaw.cos());
            let route = AnimationRoute {
                name: format!("{} 移动 {}", track.name, motion_ids.len() + 1),
                points: vec![start.to_array(), (start + forward * 2.).to_array()],
                ..Default::default()
            };
            let route_id = route.id;
            let length = RouteCurve::new(&route).length();
            if let Some(timeline) = config.timeline.as_mut() {
                timeline.routes.push(route);
            }
            if let Some(motion_id) = config.add_motion(track_id, route_id) {
                let wanted = (length / state.route_speed.max(0.25) * 20.).ceil() as u32;
                if let Some(timeline) = config.timeline.as_mut() {
                    if let Some(motion) = timeline.motions.iter_mut().find(|m| m.id == motion_id) {
                        motion.start = state.tick.min(config.duration.saturating_sub(1));
                        motion.duration = wanted
                            .max(1)
                            .min(config.duration.saturating_sub(motion.start).max(1));
                        state.route = Some(route_id);
                    }
                }
                state.motion = Some(motion_id);
                state.track = Some(track_id);
                state.tab = 3;
                state.playing_since = None;
                changed = true;
            }
        }
    }
    changed
}

fn cue_timeline_row(ui: &mut Ui, config: &AnimationConfig, state: &mut State, duration: u32) {
    let Some(timeline) = config.timeline.as_ref() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.selectable_label(false, "操作");
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 19.), egui::Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3., INSET);
        let x = |tick| rect.left() + rect.width() * tick as f32 / duration.max(1) as f32;
        for cue in &timeline.cues {
            let selected = state.cue == Some(cue.id);
            painter.circle_filled(
                pos2(x(cue.tick), rect.center().y),
                if selected { 5. } else { 4. },
                if selected {
                    Color32::from_rgb(255, 193, 92)
                } else {
                    Color32::from_rgb(239, 148, 62)
                },
            );
        }
        painter.vline(
            x(state.tick),
            rect.y_range(),
            Stroke::new(1_f32, Color32::LIGHT_BLUE),
        );
        if response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                state.playing_since = None;
                let nearest = timeline
                    .cues
                    .iter()
                    .min_by(|a, b| {
                        (x(a.tick) - pointer.x)
                            .abs()
                            .total_cmp(&(x(b.tick) - pointer.x).abs())
                    })
                    .filter(|cue| (x(cue.tick) - pointer.x).abs() <= 7.);
                if let Some(cue) = nearest {
                    state.cue = Some(cue.id);
                    state.tick = cue.tick;
                } else {
                    state.tick = (((pointer.x - rect.left()) / rect.width()).clamp(0., 1.)
                        * duration as f32)
                        .round() as u32;
                }
            }
        }
    });
}

fn timeline_row(
    ui: &mut Ui,
    config: &AnimationConfig,
    state: &mut State,
    id: Option<Uuid>,
    name: &str,
    duration: u32,
) {
    ui.horizontal(|ui| {
        if ui.selectable_label(state.track == id, name).clicked() {
            state.track = id;
        }
        let (rect, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), 19.),
            egui::Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3., INSET);
        let x = |tick| rect.left() + rect.width() * tick as f32 / duration.max(1) as f32;
        for frame in config.keyframes.iter().filter(|frame| frame.actor == id) {
            let selected = state.frames.contains(&(id, frame.tick));
            let delta = state
                .frame_drag
                .filter(|_| selected)
                .map_or(0, |(_, delta)| delta);
            let shown = (i64::from(frame.tick) + delta).clamp(0, i64::from(duration)) as u32;
            painter.circle_filled(
                pos2(x(shown), rect.center().y),
                if selected { 5. } else { 4. },
                if selected { Color32::LIGHT_BLUE } else { GREEN },
            );
        }
        painter.vline(
            x(state.tick),
            rect.y_range(),
            Stroke::new(1_f32, Color32::LIGHT_BLUE),
        );
        if (response.clicked() || response.dragged()) && response.interact_pointer_pos().is_some() {
            let cursor = response.interact_pointer_pos().unwrap();
            state.track = id;
            state.playing_since = None;
            let tick_at = |x: f32| {
                (((x - rect.left()) / rect.width()).clamp(0., 1.) * duration as f32).round() as u32
            };
            let press = ui
                .input(|input| input.pointer.press_origin())
                .unwrap_or(cursor);
            let hit = |at: f32| {
                config
                    .keyframes
                    .iter()
                    .filter(|frame| frame.actor == id && (x(frame.tick) - at).abs() <= 7.)
                    .min_by(|a, b| (x(a.tick) - at).abs().total_cmp(&(x(b.tick) - at).abs()))
                    .map(|frame| (id, frame.tick))
            };
            if response.drag_started() {
                if let Some(frame) = hit(press.x) {
                    if !state.frames.contains(&frame) {
                        state.frames.clear();
                        state.frames.insert(frame);
                    }
                    state.frame_drag = Some((frame, 0));
                }
            }
            if let Some((_, delta)) = &mut state.frame_drag {
                let min = state
                    .frames
                    .iter()
                    .map(|(_, tick)| i64::from(*tick))
                    .min()
                    .unwrap_or(0);
                let max = state
                    .frames
                    .iter()
                    .map(|(_, tick)| i64::from(*tick))
                    .max()
                    .unwrap_or(0);
                *delta = (i64::from(tick_at(cursor.x)) - i64::from(tick_at(press.x)))
                    .clamp(-min, i64::from(duration) - max);
                return;
            }
            if response.clicked() {
                let extend = ui.input(|input| input.modifiers.shift || input.modifiers.command);
                if !extend {
                    state.frames.clear();
                }
                if let Some(frame) = hit(cursor.x) {
                    if !state.frames.insert(frame) && extend {
                        state.frames.remove(&frame);
                    }
                    state.tick = frame.1;
                    return;
                }
            }
            state.tick = tick_at(cursor.x);
        }
    });
}

fn move_frames(config: &mut AnimationConfig, state: &mut State, delta: i64) -> bool {
    if delta == 0 || state.frames.is_empty() {
        return false;
    }
    let moved = |(actor, tick): FrameId| -> FrameId { (actor, (i64::from(tick) + delta) as u32) };
    let destinations: HashSet<_> = state.frames.iter().copied().map(moved).collect();
    if config.keyframes.iter().any(|frame| {
        let id = (frame.actor, frame.tick);
        destinations.contains(&id) && !state.frames.contains(&id)
    }) {
        return false;
    }
    let current = (state.track, state.tick);
    if state.frames.contains(&current) {
        state.tick = moved(current).1;
    }
    for frame in &mut config.keyframes {
        let id = (frame.actor, frame.tick);
        if state.frames.contains(&id) {
            frame.tick = moved(id).1;
        }
    }
    state.frames = destinations;
    true
}

#[cfg(test)]
#[test]
fn keyframe_groups_move_together_without_overwriting_other_keys() {
    let track = Uuid::new_v4();
    let mut config = AnimationConfig {
        duration: 20,
        keyframes: [0, 4, 8]
            .into_iter()
            .map(|tick| Keyframe {
                tick,
                actor: Some(track),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut state = State {
        track: Some(track),
        tick: 4,
        frames: HashSet::from([(Some(track), 0), (Some(track), 4)]),
        ..Default::default()
    };
    assert!(!move_frames(&mut config, &mut state, 4));
    assert!(move_frames(&mut config, &mut state, 3));
    assert_eq!(
        config
            .keyframes
            .iter()
            .map(|frame| frame.tick)
            .collect::<Vec<_>>(),
        [3, 7, 8]
    );
    assert_eq!(state.tick, 7);
}

fn camera_ray(
    camera: &terrain::Camera,
    rect: Rect,
    pointer: Pos2,
) -> Option<(glam::Vec3, glam::Vec3)> {
    let normalized = (pointer - rect.min) / rect.size();
    let ndc = glam::Vec2::new(normalized.x * 2. - 1., normalized.y * 2. - 1.);
    let inverse = camera.matrix(rect.size()).inverse();
    let start = inverse.project_point3(glam::Vec3::new(ndc.x, -ndc.y, 0.));
    let end = inverse.project_point3(glam::Vec3::new(ndc.x, -ndc.y, 1.));
    let direction = (end - start).normalize_or_zero();
    (direction.length_squared() > 0.).then_some((start, direction))
}

fn camera_ray_plane(
    camera: &terrain::Camera,
    rect: Rect,
    pointer: Pos2,
    height: f32,
) -> Option<glam::Vec3> {
    let (start, direction) = camera_ray(camera, rect, pointer)?;
    if direction.y.abs() < 0.0001 {
        return None;
    }
    let t = (height - start.y) / direction.y;
    (t > 0.).then_some(start + direction * t)
}

fn ray_aabb_distance(
    origin: glam::Vec3,
    direction: glam::Vec3,
    min: glam::Vec3,
    max: glam::Vec3,
) -> Option<f32> {
    let mut near = 0.0_f32;
    let mut far = f32::INFINITY;
    for axis in 0..3 {
        let d = direction[axis];
        if d.abs() < 1e-7 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let a: f32 = (min[axis] - origin[axis]) / d;
        let b: f32 = (max[axis] - origin[axis]) / d;
        let (lo, hi) = if a > b { (b, a) } else { (a, b) };
        near = near.max(lo);
        far = far.min(hi);
        if near > far {
            return None;
        }
    }
    (far >= 0.).then_some(near)
}

fn ray_axis_parameter(
    ray_origin: glam::Vec3,
    ray_direction: glam::Vec3,
    axis_origin: glam::Vec3,
    axis_direction: glam::Vec3,
) -> Option<f32> {
    let w = axis_origin - ray_origin;
    let b = ray_direction.dot(axis_direction);
    let denominator = 1. - b * b;
    if denominator.abs() < 0.001 {
        return None;
    }
    Some((b * w.dot(ray_direction) - w.dot(axis_direction)) / denominator)
}

fn distance_to_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((point - a).dot(ab) / ab.length_sq().max(1e-5)).clamp(0., 1.);
    point.distance(a + ab * t)
}

fn ring_basis(axis: usize) -> (glam::Vec3, glam::Vec3) {
    match axis {
        0 => (glam::Vec3::Y, glam::Vec3::Z),
        1 => (glam::Vec3::Z, glam::Vec3::X),
        _ => (glam::Vec3::X, glam::Vec3::Y),
    }
}

fn ring_angle_on_plane(
    camera: &terrain::Camera,
    rect: Rect,
    pointer: Pos2,
    center: glam::Vec3,
    axis: usize,
) -> Option<f32> {
    let (origin, direction) = camera_ray(camera, rect, pointer)?;
    let normal = match axis {
        0 => glam::Vec3::X,
        1 => glam::Vec3::Y,
        _ => glam::Vec3::Z,
    };
    let denominator = direction.dot(normal);
    if denominator.abs() < 0.001 {
        return None;
    }
    let t = (center - origin).dot(normal) / denominator;
    if t <= 0. {
        return None;
    }
    let point = origin + direction * t - center;
    let (u, v) = ring_basis(axis);
    Some(point.dot(v).atan2(point.dot(u)))
}

fn preview(
    ui: &mut Ui,
    entries: &[Entry],
    config: &mut AnimationConfig,
    state: &mut State,
    height: f32,
    atlas: &std::sync::Arc<Atlas>,
    entities: &std::sync::Arc<terrain::EntityAtlas>,
    top_map: Option<&WorldTopMap>,
    stage_scene: Option<&StageScene>,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), height.max(152.) - 22.),
        egui::Sense::click_and_drag(),
    );
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8., INSET);
    let mut stage_changed = false;
    if let Some(scene) = stage_scene {
        let timeline = config.timeline.as_ref().unwrap();
        let chunks = config.stage.chunks.unwrap_or(project::StageChunks {
            min: [-1, -1],
            max: [0, 0],
        });
        let camera_key = (chunks.min, chunks.max, config.stage.floor_y.unwrap_or(0));
        if state.stage_camera_key != Some(camera_key) || state.stage_camera.is_none() {
            let mut camera = terrain::Camera::at([
                scene.anchor[0].floor() as i32,
                scene.anchor[1].floor() as i32,
                scene.anchor[2].floor() as i32,
            ]);
            camera.distance = 30.;
            camera.pitch = 0.55;
            state.stage_camera = Some(camera);
            state.stage_camera_key = Some(camera_key);
        }
        let camera = state.stage_camera.as_mut().unwrap();
        if response.dragged_by(egui::PointerButton::Secondary) {
            let delta = response.drag_delta();
            camera.yaw -= delta.x * 0.011;
            camera.pitch = (camera.pitch + delta.y * 0.010).clamp(0.08, 1.45);
        }
        if response.dragged_by(egui::PointerButton::Middle) {
            camera.pan(response.drag_delta(), 48.);
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll != 0. {
                camera.distance = (camera.distance * (-scroll * 0.003).exp()).clamp(4., 120.);
            }
        }
        let sampler = project::AnimationSampler::new(config);
        let poses = sampler
            .as_ref()
            .map(|sampler| sampler.sample(state.tick as f32));
        let actor_meshes = poses
            .as_ref()
            .zip(sampler.as_ref())
            .map(|(poses, sampler)| {
                terrain::stage_actor_meshes(
                    entries,
                    timeline,
                    poses,
                    sampler,
                    state.tick,
                    scene.anchor,
                    scene.origin,
                    &scene.skins,
                    entities.as_ref(),
                    atlas.as_ref(),
                )
            });
        let atlas_mesh = if let Some(actors) = &actor_meshes {
            if actors.atlas.is_empty() {
                scene.mesh.clone()
            } else {
                let mut combined = scene.mesh.as_ref().clone();
                combined.extend_from_slice(&actors.atlas);
                std::sync::Arc::new(combined)
            }
        } else {
            scene.mesh.clone()
        };
        let animals = std::sync::Arc::new(
            actor_meshes
                .as_ref()
                .map_or_else(Vec::new, |actors| actors.animal.clone()),
        );
        let humans = std::sync::Arc::new(
            actor_meshes
                .as_ref()
                .map_or_else(Vec::new, |actors| actors.human.clone()),
        );
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            terrain::Viewport {
                matrix: camera.matrix(rect.size()),
                mesh: atlas_mesh,
                atlas: atlas.clone(),
                animals,
                entities: entities.clone(),
                humans,
                skins: scene.skins.clone(),
            },
        ));
        let [ax, ay, az] = scene.anchor;
        let floor = config.stage.floor_y.unwrap_or(0);
        let world_min = [
            (chunks.min[0] * 16).max(i32::MIN),
            floor.saturating_sub(1),
            chunks.min[1] * 16,
        ];
        let world_max = [
            (chunks.max[0] + 1) * 16 - 1,
            floor + config.stage.height.ceil() as i32 - 1,
            (chunks.max[1] + 1) * 16 - 1,
        ];
        if state.show_boundary && config.stage.chunks.is_some() {
            camera.region_outline(
                rect,
                world_min,
                world_max,
                Color32::from_rgb(111, 209, 230),
                &painter,
            );
        }
        if let Some(poses) = &poses {
            if !ui.ctx().wants_keyboard_input() {
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F)) {
                    if let Some(root) = state.track.and_then(|id| {
                        config
                            .actor_roots()
                            .into_iter()
                            .find(|track| track.id == id)
                    }) {
                        if let Some(pose) = poses.get(&root.id) {
                            camera.target = pose.position;
                            camera.distance = 12.;
                        }
                    } else {
                        camera.target = glam::Vec3::ZERO;
                        camera.distance =
                            (config.stage.stage_width().max(config.stage.stage_depth()) * 0.85)
                                .clamp(18., 96.);
                    }
                }
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::R)) {
                    camera.target = glam::Vec3::ZERO;
                    camera.yaw = 0.68;
                    camera.pitch = 0.55;
                    camera.distance = (config.stage.stage_width().max(config.stage.stage_depth())
                        * 0.85)
                        .clamp(18., 96.);
                }
            }
            if state.follow_selected {
                if let Some(pose) = state.track.and_then(|id| poses.get(&id)) {
                    camera.target = pose.position;
                }
            }
            for route in timeline.routes.iter().filter(|_| state.show_routes) {
                let curve = RouteCurve::new(route);
                let points = curve.preview_points(64);
                for pair in points.windows(2) {
                    let a = camera.project(
                        rect,
                        [
                            ax as f32 + pair[0].x,
                            ay as f32 + pair[0].y,
                            az as f32 + pair[0].z,
                        ],
                    );
                    let b = camera.project(
                        rect,
                        [
                            ax as f32 + pair[1].x,
                            ay as f32 + pair[1].y,
                            az as f32 + pair[1].z,
                        ],
                    );
                    if let (Some(a), Some(b)) = (a, b) {
                        painter
                            .line_segment([a, b], Stroke::new(2., Color32::from_rgb(54, 214, 238)));
                    }
                }
            }
            let mut markers = Vec::new();
            for root in config.actor_roots() {
                let Some(pose) = poses.get(&root.id) else {
                    continue;
                };
                let world = [
                    ax as f32 + pose.position.x,
                    ay as f32 + pose.position.y,
                    az as f32 + pose.position.z,
                ];
                let Some(point) = camera.project(rect, world) else {
                    continue;
                };
                markers.push((point, root.id));
                let selected = state.track == Some(root.id);
                let color = if selected {
                    Color32::from_rgb(255, 196, 92)
                } else {
                    Color32::from_rgb(98, 223, 170)
                };
                if state.show_labels || selected {
                    painter.circle_filled(point, if selected { 5. } else { 3. }, color);
                    painter.line_segment([point, point - vec2(0., 24.)], Stroke::new(2., color));
                    painter.text(
                        point - vec2(0., 29.),
                        Align2::CENTER_BOTTOM,
                        &root.name,
                        FontId::proportional(12.),
                        color,
                    );
                }
            }
            // World-axis translate gizmo for the selected actor. Axis hit tests
            // are done on screen, while drag distances use the actual camera ray.
            let selected_gizmo = state
                .track
                .and_then(|id| {
                    config
                        .actor_roots()
                        .into_iter()
                        .find(|track| track.id == id)
                })
                .and_then(|track| {
                    let pose = poses.get(&track.id)?;
                    let locked = track.scene.as_ref().is_some_and(|scene| scene.locked);
                    Some((track, *pose, locked))
                });
            let mut gizmo_hover = None;
            if let Some((_, pose, locked)) = &selected_gizmo {
                let origin = glam::Vec3::from_array(scene.anchor.map(|v| v as f32))
                    - scene.origin.as_vec3()
                    + pose.position;
                let origin_screen =
                    camera.project(rect, (origin + scene.origin.as_vec3()).to_array());
                if let (Some(origin_screen), Some(pointer)) = (
                    origin_screen,
                    response.hover_pos().or(response.interact_pointer_pos()),
                ) {
                    let mut distances = [f32::INFINITY; 3];
                    for axis in 0..3 {
                        let direction = match axis {
                            0 => glam::Vec3::X,
                            1 => glam::Vec3::Y,
                            _ => glam::Vec3::Z,
                        };
                        if let Some(endpoint) = camera.project(
                            rect,
                            (origin + direction * 1.5 + scene.origin.as_vec3()).to_array(),
                        ) {
                            distances[axis] = distance_to_segment(pointer, origin_screen, endpoint);
                        }
                    }
                    if let Some(axis) = distances
                        .iter()
                        .enumerate()
                        .min_by(|a, b| a.1.total_cmp(b.1))
                        .filter(|(_, distance)| **distance <= 9.)
                        .map(|(axis, _)| axis)
                    {
                        gizmo_hover = Some(axis);
                    }
                    if gizmo_hover.is_none() {
                        let center_world = origin + scene.origin.as_vec3();
                        let mut best_ring = None;
                        for axis in 0..3 {
                            let (u, v) = ring_basis(axis);
                            let mut previous = None;
                            for step in 0..=40 {
                                let angle = step as f32 / 40. * std::f32::consts::TAU;
                                let point = origin
                                    + (u * angle.cos() + v * angle.sin()) * 1.7
                                    + scene.origin.as_vec3();
                                let projected = camera.project(rect, point.to_array());
                                if let (Some(a), Some(b)) = (previous, projected) {
                                    let distance = distance_to_segment(pointer, a, b);
                                    if best_ring.as_ref().is_none_or(|(_, best)| distance < *best) {
                                        best_ring = Some((axis, distance));
                                    }
                                }
                                previous = projected;
                            }
                        }
                        if let Some((axis, distance)) = best_ring {
                            if distance <= 8. {
                                gizmo_hover = Some(3 + axis);
                            }
                        }
                        let scale_handle = origin_screen + vec2(17., -17.);
                        if gizmo_hover.is_none() && scale_handle.distance(pointer) <= 12. {
                            gizmo_hover = Some(6);
                        }
                        let _ = center_world;
                    }
                }
                let colors = [
                    Color32::from_rgb(240, 92, 92),
                    Color32::from_rgb(110, 214, 121),
                    Color32::from_rgb(92, 157, 247),
                ];
                if !*locked {
                    for axis in 0..3 {
                        let direction = match axis {
                            0 => glam::Vec3::X,
                            1 => glam::Vec3::Y,
                            _ => glam::Vec3::Z,
                        };
                        if let (Some(origin_screen), Some(endpoint)) = (
                            origin_screen,
                            camera.project(
                                rect,
                                (origin + direction * 1.5 + scene.origin.as_vec3()).to_array(),
                            ),
                        ) {
                            let active =
                                state.gizmo_axis == Some(axis) || gizmo_hover == Some(axis);
                            painter.line_segment(
                                [origin_screen, endpoint],
                                Stroke::new(if active { 4. } else { 2.5 }, colors[axis]),
                            );
                            painter.circle_filled(
                                endpoint,
                                if active { 6. } else { 4. },
                                colors[axis],
                            );
                            painter.text(
                                endpoint + vec2(6., -6.),
                                Align2::LEFT_BOTTOM,
                                ["X", "Y", "Z"][axis],
                                FontId::proportional(12.),
                                colors[axis],
                            );
                        }
                    }
                    for axis in 0..3 {
                        let (u, v) = ring_basis(axis);
                        let mut previous = None;
                        let active = matches!(state.gizmo_axis, Some(handle) if handle == 3 + axis)
                            || gizmo_hover == Some(3 + axis);
                        for step in 0..=40 {
                            let angle = step as f32 / 40. * std::f32::consts::TAU;
                            let point = origin
                                + (u * angle.cos() + v * angle.sin()) * 1.7
                                + scene.origin.as_vec3();
                            let projected = camera.project(rect, point.to_array());
                            if let (Some(a), Some(b)) = (previous, projected) {
                                painter.line_segment(
                                    [a, b],
                                    Stroke::new(if active { 3.2 } else { 1.5 }, colors[axis]),
                                );
                            }
                            previous = projected;
                        }
                    }
                    if let Some(origin_screen) = origin_screen {
                        let handle = origin_screen + vec2(17., -17.);
                        let active = state.gizmo_axis == Some(6) || gizmo_hover == Some(6);
                        let color = if active {
                            Color32::from_rgb(255, 232, 152)
                        } else {
                            Color32::from_rgb(224, 224, 226)
                        };
                        painter.rect_filled(
                            Rect::from_center_size(
                                handle,
                                if active {
                                    vec2(14., 14.)
                                } else {
                                    vec2(11., 11.)
                                },
                            ),
                            2.,
                            color,
                        );
                        painter.text(
                            handle + vec2(5., -7.),
                            Align2::LEFT_BOTTOM,
                            "缩放",
                            FontId::proportional(10.),
                            color,
                        );
                    }
                }
                if response.drag_started_by(egui::PointerButton::Primary)
                    && !state.route_tool
                    && !*locked
                    && state.gizmo_axis.is_none()
                {
                    let route_blocks_pose = !state.layout_tool
                        && timeline.motions.iter().any(|motion| {
                            motion.track == selected_gizmo.as_ref().unwrap().0.id
                                && state.tick >= motion.start
                                && state.tick < motion.start.saturating_add(motion.duration)
                        });
                    if let (Some(handle), Some(pointer)) =
                        (gizmo_hover, response.interact_pointer_pos())
                    {
                        let track = &selected_gizmo.as_ref().unwrap().0;
                        if (3..=5).contains(&handle) && !route_blocks_pose {
                            if let Some(angle) = ring_angle_on_plane(
                                camera,
                                rect,
                                pointer,
                                origin + scene.origin.as_vec3(),
                                handle - 3,
                            ) {
                                state.track = Some(track.id);
                                state.gizmo_axis = Some(handle);
                                state.gizmo_start_angle = Some(angle);
                                state.gizmo_last_angle = Some(angle);
                                state.gizmo_accum_angle = 0.;
                                state.gizmo_start_position = Some(pose.position.to_array());
                                state.gizmo_start_yaw =
                                    track.scene.as_ref().map(|scene| scene.base_yaw);
                                state.gizmo_original_offset = Some(track.offset);
                                state.gizmo_key = if state.layout_tool {
                                    None
                                } else {
                                    config.sampled_key(track.id, state.tick)
                                };
                            }
                        } else if handle == 6 && state.layout_tool {
                            let center =
                                camera.project(rect, (origin + scene.origin.as_vec3()).to_array());
                            if let Some(center) = center {
                                state.track = Some(track.id);
                                state.gizmo_axis = Some(6);
                                state.gizmo_start_s = Some(center.distance(pointer).max(1.));
                                state.gizmo_start_scale =
                                    track.scene.as_ref().map(|scene| scene.scale);
                                state.gizmo_start_position = Some(pose.position.to_array());
                                state.gizmo_original_offset = Some(track.offset);
                            }
                        }
                    }
                    if let (Some(axis), Some(pointer)) =
                        (gizmo_hover, response.interact_pointer_pos())
                    {
                        if !route_blocks_pose && axis < 3 && state.gizmo_axis.is_none() {
                            if let Some((ray_origin, ray_direction)) =
                                camera_ray(camera, rect, pointer)
                            {
                                let direction = match axis {
                                    0 => glam::Vec3::X,
                                    1 => glam::Vec3::Y,
                                    _ => glam::Vec3::Z,
                                };
                                if let Some(start_s) =
                                    ray_axis_parameter(ray_origin, ray_direction, origin, direction)
                                {
                                    let track = &selected_gizmo.as_ref().unwrap().0;
                                    let key = if state.layout_tool {
                                        None
                                    } else {
                                        config.sampled_key(track.id, state.tick)
                                    };
                                    state.track = Some(track.id);
                                    state.gizmo_axis = Some(axis);
                                    state.gizmo_start_s = Some(start_s);
                                    state.gizmo_start_position = Some(pose.position.to_array());
                                    state.gizmo_original_offset = Some(track.offset);
                                    state.gizmo_key = key;
                                }
                            }
                        }
                    }
                }
            }
            if response.dragged_by(egui::PointerButton::Primary) {
                if let (Some(handle), Some(pointer), Some(track_id)) = (
                    state.gizmo_axis,
                    response.interact_pointer_pos(),
                    state.track,
                ) {
                    if (3..=5).contains(&handle) {
                        let center = glam::Vec3::from_array(scene.anchor.map(|v| v as f32))
                            - scene.origin.as_vec3()
                            + glam::Vec3::from_array(state.gizmo_start_position.unwrap_or([0.; 3]));
                        if let Some(angle) = ring_angle_on_plane(
                            camera,
                            rect,
                            pointer,
                            center + scene.origin.as_vec3(),
                            handle - 3,
                        ) {
                            let last = state.gizmo_last_angle.unwrap_or(angle);
                            let delta = (angle - last + std::f32::consts::PI)
                                .rem_euclid(std::f32::consts::TAU)
                                - std::f32::consts::PI;
                            state.gizmo_accum_angle += delta;
                            state.gizmo_last_angle = Some(angle);
                            let mut rotation = state.gizmo_accum_angle;
                            if !ui.input(|input| input.modifiers.ctrl) {
                                let step = 15_f32.to_radians();
                                rotation = (rotation / step).round() * step;
                            }
                            if state.layout_tool {
                                if handle == 4 {
                                    if let (Some(original), Some(scene)) = (
                                        state.gizmo_start_yaw,
                                        config
                                            .timeline
                                            .as_mut()
                                            .unwrap()
                                            .tracks
                                            .iter_mut()
                                            .find(|track| track.id == track_id)
                                            .and_then(|track| track.scene.as_mut()),
                                    ) {
                                        scene.base_yaw = original - rotation.to_degrees();
                                        stage_changed = true;
                                    }
                                }
                            } else if let Some(mut key) = state.gizmo_key.clone() {
                                let [yaw, pitch] = key.rotation.map(f32::to_radians);
                                let start_rotation = glam::Quat::from_euler(
                                    glam::EulerRot::YXZ,
                                    -yaw,
                                    pitch,
                                    key.roll.to_radians(),
                                );
                                let axis_vector = match handle - 3 {
                                    0 => glam::Vec3::X,
                                    1 => glam::Vec3::Y,
                                    _ => glam::Vec3::Z,
                                };
                                let rotation = glam::Quat::from_axis_angle(axis_vector, rotation)
                                    * start_rotation;
                                let [yaw, pitch, roll] = project::AnimationPose {
                                    position: glam::Vec3::ZERO,
                                    rotation,
                                }
                                .euler();
                                key.actor = Some(track_id);
                                key.tick = state.tick;
                                key.rotation = [yaw, pitch];
                                key.roll = roll;
                                config.keyframes.retain(|frame| {
                                    !(frame.actor == Some(track_id) && frame.tick == state.tick)
                                });
                                config.keyframes.push(key);
                                stage_changed = true;
                            }
                        }
                    } else if handle == 6 && state.layout_tool {
                        if let (Some(start_distance), Some(start_scale)) =
                            (state.gizmo_start_s, state.gizmo_start_scale)
                        {
                            if let Some(center) = camera.project(
                                rect,
                                (glam::Vec3::from_array(scene.anchor.map(|v| v as f32))
                                    - scene.origin.as_vec3()
                                    + glam::Vec3::from_array(
                                        state.gizmo_start_position.unwrap_or([0.; 3]),
                                    )
                                    + scene.origin.as_vec3())
                                .to_array(),
                            ) {
                                let mut scale =
                                    start_scale * center.distance(pointer) / start_distance.max(1.);
                                if !ui.input(|input| input.modifiers.ctrl) {
                                    scale = (scale * 20.).round() / 20.;
                                }
                                scale = scale.clamp(0.25, 4.);
                                if let Some(track) = config
                                    .timeline
                                    .as_mut()
                                    .unwrap()
                                    .tracks
                                    .iter_mut()
                                    .find(|track| track.id == track_id)
                                {
                                    let scene = track.scene.get_or_insert_with(Default::default);
                                    if (scene.scale - scale).abs() > 1e-4 {
                                        scene.scale = scale;
                                        stage_changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
                if let (Some(axis), Some(start_s), Some(pointer)) = (
                    state.gizmo_axis,
                    state.gizmo_start_s,
                    response.interact_pointer_pos(),
                ) {
                    if axis >= 3 {
                        // Rotation and uniform-scale handles are handled above.
                    } else if let (Some((ray_origin, ray_direction)), Some(track_id)) =
                        (camera_ray(camera, rect, pointer), state.track)
                    {
                        let direction = match axis {
                            0 => glam::Vec3::X,
                            1 => glam::Vec3::Y,
                            _ => glam::Vec3::Z,
                        };
                        let origin = glam::Vec3::from_array(scene.anchor.map(|v| v as f32))
                            - scene.origin.as_vec3()
                            + glam::Vec3::from_array(state.gizmo_start_position.unwrap_or([0.; 3]));
                        if let Some(current_s) =
                            ray_axis_parameter(ray_origin, ray_direction, origin, direction)
                        {
                            let mut delta = current_s - start_s;
                            if !ui.input(|input| input.modifiers.ctrl) {
                                delta = (delta * 4.).round() / 4.;
                            }
                            if state.layout_tool {
                                if let (Some(original), Some(original_offset)) =
                                    (state.gizmo_start_position, state.gizmo_original_offset)
                                {
                                    let value = original_offset[axis] + delta;
                                    if let Some(track) = config
                                        .timeline
                                        .as_mut()
                                        .unwrap()
                                        .tracks
                                        .iter_mut()
                                        .find(|track| track.id == track_id)
                                    {
                                        if (track.offset[axis] - value).abs() > 1e-5 {
                                            track.offset[axis] = value;
                                            stage_changed = true;
                                        }
                                    }
                                    let _ = original;
                                }
                            } else if let Some(mut key) = state.gizmo_key.clone() {
                                key.actor = Some(track_id);
                                key.tick = state.tick;
                                key.position[axis] += delta;
                                config.keyframes.retain(|frame| {
                                    !(frame.actor == Some(track_id) && frame.tick == state.tick)
                                });
                                config.keyframes.push(key);
                                stage_changed = true;
                            }
                        }
                    }
                }
            }
            if ui.input(|input| input.pointer.primary_released()) {
                state.drag_track = None;
                state.drag_ground = None;
                state.drag_offset = None;
                state.gizmo_axis = None;
                state.gizmo_start_s = None;
                state.gizmo_start_position = None;
                state.gizmo_original_offset = None;
                state.gizmo_key = None;
                state.gizmo_start_angle = None;
                state.gizmo_last_angle = None;
                state.gizmo_accum_angle = 0.;
                state.gizmo_start_scale = None;
                state.gizmo_start_yaw = None;
            }
            if response.drag_started_by(egui::PointerButton::Primary)
                && !state.route_tool
                && state.layout_tool
                && state.gizmo_axis.is_none()
            {
                if let Some(pointer) = response.interact_pointer_pos() {
                    if let Some((_, id)) = markers
                        .iter()
                        .min_by(|(a, _), (b, _)| {
                            a.distance(pointer).total_cmp(&b.distance(pointer))
                        })
                        .filter(|(point, _)| point.distance(pointer) <= 24.)
                    {
                        if let Some(root) = config
                            .actor_roots()
                            .into_iter()
                            .find(|track| track.id == *id)
                        {
                            if !root.scene.as_ref().is_some_and(|scene| scene.locked) {
                                if let Some(hit) =
                                    camera_ray_plane(camera, rect, pointer, root.offset[1])
                                {
                                    state.track = Some(root.id);
                                    state.tab = 0;
                                    state.drag_track = Some(root.id);
                                    state.drag_ground = Some(hit.to_array());
                                    state.drag_offset = Some(root.offset);
                                }
                            }
                        }
                    }
                }
            }
            if response.dragged_by(egui::PointerButton::Primary) {
                if let (Some(id), Some(ground), Some(offset), Some(pointer)) = (
                    state.drag_track,
                    state.drag_ground,
                    state.drag_offset,
                    response.interact_pointer_pos(),
                ) {
                    if let Some(hit) = camera_ray_plane(camera, rect, pointer, offset[1]) {
                        let mut x = offset[0] + hit.x - ground[0];
                        let mut z = offset[2] + hit.z - ground[2];
                        if !ui.input(|input| input.modifiers.ctrl) {
                            x = (x * 4.).round() / 4.;
                            z = (z * 4.).round() / 4.;
                        }
                        if let Some(track) = config
                            .timeline
                            .as_mut()
                            .unwrap()
                            .tracks
                            .iter_mut()
                            .find(|track| track.id == id)
                        {
                            if (track.offset[0] - x).abs() > f32::EPSILON
                                || (track.offset[2] - z).abs() > f32::EPSILON
                            {
                                track.offset[0] = x;
                                track.offset[2] = z;
                                stage_changed = true;
                            }
                        }
                    }
                }
            }
            if response.clicked() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    if state.route_tool {
                        if let (Some(route_id), Some(hit)) =
                            (state.route, camera_ray_plane(camera, rect, pointer, 0.))
                        {
                            if let Some(route) = config
                                .timeline
                                .as_mut()
                                .unwrap()
                                .routes
                                .iter_mut()
                                .find(|route| route.id == route_id)
                            {
                                let point =
                                    [(hit.x * 4.).round() / 4., 0., (hit.z * 4.).round() / 4.];
                                if route.points.last().is_none_or(|last| {
                                    (last[0] - point[0]).powi(2) + (last[2] - point[2]).powi(2)
                                        > 0.01
                                }) {
                                    route.points.push(point);
                                    stage_changed = true;
                                }
                            }
                        }
                    } else {
                        let ray = camera_ray(camera, rect, pointer);
                        let box_hit = ray.and_then(|(origin, direction)| {
                            actor_meshes
                                .as_ref()
                                .and_then(|meshes| {
                                    meshes
                                        .bounds
                                        .iter()
                                        .filter_map(|(id, (min, max))| {
                                            ray_aabb_distance(
                                                origin,
                                                direction,
                                                glam::Vec3::from_array(*min),
                                                glam::Vec3::from_array(*max),
                                            )
                                            .map(|distance| (distance, *id))
                                        })
                                        .min_by(|a, b| a.0.total_cmp(&b.0))
                                })
                                .map(|(_, id)| id)
                        });
                        if let Some(id) = box_hit {
                            state.track = Some(id);
                            state.tab = 0;
                            state.playing_since = None;
                        } else if let Some((_, id)) = markers
                            .iter()
                            .min_by(|(a, _), (b, _)| {
                                a.distance(pointer).total_cmp(&b.distance(pointer))
                            })
                            .filter(|(point, _)| point.distance(pointer) <= 18.)
                        {
                            state.track = Some(*id);
                            state.tab = 0;
                            state.playing_since = None;
                        } else {
                            state.track = None;
                        }
                    }
                }
            }
        }
        painter.text(
            rect.left_bottom() + vec2(8., -8.),
            Align2::LEFT_BOTTOM,
            "真实世界舞台 · 右键环绕 · 中键平移 · 滚轮缩放",
            FontId::proportional(11.),
            Color32::from_white_alpha(190),
        );
        return stage_changed;
    }
    if config.timeline.as_ref().unwrap().tracks.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "从右侧“演员”页添加第一个演员",
            FontId::proportional(13.),
            MUTED,
        );
        return false;
    }
    let side = rect.width().min(rect.height());
    let image_rect = Rect::from_center_size(rect.center(), vec2(side, side));
    if let Some(map) = top_map {
        let map_texture = map.texture(config.stage.chunks);
        let texture = state.stage_map_image.get_or_insert_with(|| {
            ui.ctx().load_texture(
                "动画舞台真实地图",
                map_texture.clone(),
                egui::TextureOptions::NEAREST,
            )
        });
        texture.set(map_texture, egui::TextureOptions::NEAREST);
        painter.image(
            texture.id(),
            image_rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    }
    let click_pixel = response
        .interact_pointer_pos()
        .filter(|pointer| image_rect.contains(*pointer))
        .map(|pointer| {
            let pixel = (pointer - image_rect.min) * (256. / side);
            [pixel.x as usize, pixel.y as usize]
        });
    let picking_route = state.route_tool
        && state.route.is_some_and(|id| {
            config
                .timeline
                .as_ref()
                .is_some_and(|timeline| timeline.routes.iter().any(|route| route.id == id))
        });
    let pick = (response.clicked() || response.drag_started_by(egui::PointerButton::Primary))
        .then(|| {
            ui.input(|input| input.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos())
        })
        .flatten()
        .filter(|pointer| image_rect.contains(*pointer))
        .map(|pointer| {
            let pixel = (pointer - image_rect.min) * (256. / side);
            [pixel.x as usize, pixel.y as usize]
        })
        .filter(|_| !picking_route);
    let (image, selected) =
        terrain::animation_preview_with_pick(atlas, entities, entries, config, state.tick, pick);
    let texture = state.image.get_or_insert_with(|| {
        ui.ctx()
            .load_texture("动画场景", image.clone(), egui::TextureOptions::NEAREST)
    });
    texture.set(image, egui::TextureOptions::NEAREST);
    painter.image(
        texture.id(),
        image_rect,
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        Color32::WHITE,
    );
    if let Some(sampler) = project::AnimationSampler::new(config) {
        let poses = sampler.sample(state.tick as f32);
        for root in config.actor_roots() {
            let Some(pose) = poses.get(&root.id) else {
                continue;
            };
            let label_point = pose.position + glam::Vec3::Y * 0.35;
            if let Some(pixel) = terrain::animation_stage_project(config, label_point) {
                let screen = image_rect.min + vec2(pixel[0] / 256. * side, pixel[1] / 256. * side);
                let selected = state.track == Some(root.id);
                painter.text(
                    screen,
                    Align2::CENTER_BOTTOM,
                    &root.name,
                    FontId::proportional(11.),
                    if selected {
                        Color32::from_rgb(255, 208, 122)
                    } else {
                        Color32::from_rgb(218, 229, 235)
                    },
                );
            }
        }
    }
    if response.clicked() && picking_route {
        let ground = click_pixel.and_then(|pixel| terrain::animation_stage_ground(config, pixel));
        if let (Some(point), Some(route)) = (
            ground,
            state.route.and_then(|id| {
                config
                    .timeline
                    .as_mut()?
                    .routes
                    .iter_mut()
                    .find(|route| route.id == id)
            }),
        ) {
            let duplicate = route.points.last().is_some_and(|last| {
                glam::Vec3::from_array(*last).distance(glam::Vec3::from_array(point)) < 0.01
            });
            if !duplicate {
                route.points.push(point);
                state.playing_since = None;
                return true;
            }
        }
        return false;
    }
    if let Some(track) = selected {
        state.track = Some(config.actor_root(track).unwrap_or(track));
        state.tab = 0;
        state.playing_since = None;
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        state.posing = selected.is_some() && !state.layout_tool;
        state.drag_track = selected.and_then(|track| config.actor_root(track).or(Some(track)));
        state.drag_ground = None;
        state.drag_offset = None;
        if state.layout_tool && state.drag_track.is_some() {
            let pixel = ui
                .input(|input| input.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos())
                .filter(|pointer| image_rect.contains(*pointer))
                .map(|pointer| {
                    let pixel = (pointer - image_rect.min) * (256. / side);
                    [pixel.x as usize, pixel.y as usize]
                });
            if let Some(ground) =
                pixel.and_then(|pixel| terrain::animation_stage_ground(config, pixel))
            {
                state.drag_ground = Some(ground);
                state.drag_offset = state.drag_track.and_then(|id| {
                    config
                        .timeline
                        .as_ref()?
                        .tracks
                        .iter()
                        .find(|track| track.id == id)
                        .map(|track| track.offset)
                });
            }
        }
    }
    if response.drag_stopped() {
        state.posing = false;
        state.drag_track = None;
        state.drag_ground = None;
        state.drag_offset = None;
    }
    if state.posing && response.dragged_by(egui::PointerButton::Primary) {
        if let Some(track) = state.track {
            let delta = response.drag_delta();
            if delta.length_sq() > 0. {
                if let Some(frame) = pose_key(config, track, state.tick, state.auto_key) {
                    frame.rotation[0] += delta.x * 0.55;
                    frame.rotation[1] += delta.y * 0.55;
                    state.playing_since = None;
                    return true;
                }
            }
        }
    }
    if state.layout_tool && response.dragged_by(egui::PointerButton::Primary) {
        if let (Some(track), Some(start_ground), Some(start_offset)) =
            (state.drag_track, state.drag_ground, state.drag_offset)
        {
            let pixel = response
                .interact_pointer_pos()
                .filter(|pointer| image_rect.contains(*pointer))
                .map(|pointer| {
                    let pixel = (pointer - image_rect.min) * (256. / side);
                    [pixel.x as usize, pixel.y as usize]
                });
            if let Some(ground) =
                pixel.and_then(|pixel| terrain::animation_stage_ground(config, pixel))
            {
                let mut x = start_offset[0] + ground[0] - start_ground[0];
                let mut z = start_offset[2] + ground[2] - start_ground[2];
                if !ui.input(|input| input.modifiers.ctrl) {
                    x = (x * 4.).round() / 4.;
                    z = (z * 4.).round() / 4.;
                }
                if let Some(track) = config
                    .timeline
                    .as_mut()
                    .and_then(|timeline| timeline.tracks.iter_mut().find(|t| t.id == track))
                {
                    if track.offset[0] != x || track.offset[2] != z {
                        track.offset[0] = x;
                        track.offset[2] = z;
                        state.playing_since = None;
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn sampled_key(config: &AnimationConfig, track: Uuid, tick: u32) -> Option<Keyframe> {
    config.sampled_key(track, tick)
}

fn pose_key(
    config: &mut AnimationConfig,
    track: Uuid,
    tick: u32,
    create: bool,
) -> Option<&mut Keyframe> {
    let index = config
        .keyframes
        .iter()
        .position(|frame| frame.actor == Some(track) && frame.tick == tick);
    if let Some(index) = index {
        return config.keyframes.get_mut(index);
    }
    if !create {
        return None;
    }
    config.keyframes.push(sampled_key(config, track, tick)?);
    config.keyframes.last_mut()
}

fn copy_pose(config: &mut AnimationConfig, track: Uuid, tick: u32, mirror: bool) -> bool {
    use project::HumanoidPart as Part;
    let (target, source_tick) = if mirror {
        let Some(tracks) = config.timeline.as_ref().map(|timeline| &timeline.tracks) else {
            return false;
        };
        let Some(source) = tracks.iter().find(|item| item.id == track) else {
            return false;
        };
        let AnimationSubject::HumanoidPart(owner, part) = source.subject else {
            return false;
        };
        let opposite = match part {
            Part::RightArm => Part::LeftArm,
            Part::LeftArm => Part::RightArm,
            Part::RightLeg => Part::LeftLeg,
            Part::LeftLeg => Part::RightLeg,
            Part::Head | Part::Body => part,
        };
        let Some(other) = tracks.iter().find(|item| {
            item.parent == source.parent
                && item.subject == AnimationSubject::HumanoidPart(owner, opposite)
        }) else {
            return false;
        };
        (other.id, tick)
    } else {
        let Some(previous) = config
            .keyframes
            .iter()
            .filter(|frame| frame.actor == Some(track) && frame.tick < tick)
            .map(|frame| frame.tick)
            .max()
        else {
            return false;
        };
        (track, previous)
    };
    let Some(mut pose) = sampled_key(config, track, source_tick) else {
        return false;
    };
    if mirror {
        pose.position[0] = -pose.position[0];
        pose.rotation[0] = -pose.rotation[0];
        pose.roll = -pose.roll;
    }
    let Some(destination) = pose_key(config, target, tick, true) else {
        return false;
    };
    destination.position = pose.position;
    destination.rotation = pose.rotation;
    destination.roll = pose.roll;
    true
}

fn properties(ui: &mut Ui, config: &mut AnimationConfig, state: &mut State) -> bool {
    let mut changed = false;
    let tracks = &mut config.timeline.as_mut().unwrap().tracks;
    let mut humanoid = false;
    if let Some(index) = tracks
        .iter()
        .position(|track| Some(track.id) == state.track)
    {
        ui.strong(&tracks[index].name);
        let parent = tracks[index]
            .parent
            .and_then(|id| tracks.iter().find(|track| track.id == id));
        if let Some(parent) = parent {
            ui.label(format!("父级 · {}", parent.name));
        }
        let track = &mut tracks[index];
        humanoid = matches!(
            track.subject,
            AnimationSubject::HumanoidRig(_) | AnimationSubject::HumanoidPart(..)
        );
        changed |= vector(ui, "偏移量", &mut track.offset);
        match &mut track.subject {
            AnimationSubject::Block(id) | AnimationSubject::Item(id) => {
                changed |= ui.add(field(id).desired_width(f32::INFINITY)).changed();
            }
            AnimationSubject::HumanoidPart(..) => {
                ui.label("结束姿势由人形根轨道设置。");
            }
            _ => {}
        }
        if !matches!(track.subject, AnimationSubject::HumanoidPart(..)) {
            changed |= ui.checkbox(&mut track.hold, "动画结束后保持").changed();
        }
    } else {
        ui.strong("全局事件");
    }
    ui.separator();
    let key = config
        .keyframes
        .iter()
        .position(|frame| frame.actor == state.track && frame.tick == state.tick);
    if let Some(index) = key {
        let frame = &mut config.keyframes[index];
        if frame.actor.is_some() {
            changed |= vector(ui, "位置", &mut frame.position);
            changed |= vector(ui, "旋转（偏航、俯仰）", &mut frame.rotation);
            if humanoid {
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut frame.roll)
                            .prefix("横滚 ")
                            .suffix("°"),
                    )
                    .changed();
            }
        }
        if ui.button("删除关键帧").clicked() {
            config.keyframes.remove(index);
            changed = true;
        }
    } else if state.track.is_some() && ui.button("＋ 在此刻添加关键帧").clicked() {
        let last = config
            .keyframes
            .iter()
            .filter(|frame| frame.actor == state.track && frame.tick < state.tick)
            .max_by_key(|frame| frame.tick);
        config.keyframes.push(Keyframe {
            actor: state.track,
            tick: state.tick,
            position: last.map_or([0.; 3], |frame| frame.position),
            rotation: last.map_or([0.; 2], |frame| frame.rotation),
            roll: last.map_or(0., |frame| frame.roll),
            ..Default::default()
        });
        changed = true;
    }
    changed
}

fn vector<const N: usize>(ui: &mut Ui, label: &str, values: &mut [f32; N]) -> bool {
    ui.label(label);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for value in values {
            changed |= ui.add(egui::DragValue::new(value).speed(0.08)).changed();
        }
    });
    changed
}

fn hierarchy(
    ui: &mut Ui,
    config: &mut AnimationConfig,
    entries: &[Entry],
    state: &mut State,
) -> bool {
    let timeline = config.timeline.as_mut().unwrap();
    let mut added = None;
    let mut removed = None;
    let mut convert = None;
    ui.menu_button("＋ 添加根对象", |ui| {
        add_menu(ui, entries, None, &mut added)
    });
    let mut nodes = Vec::new();
    tree_rows(&timeline.tracks, None, 0, &mut nodes);
    for (depth, track) in nodes {
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.);
            let response = ui.selectable_label(state.track == Some(track.id), &track.name);
            if response.clicked() {
                state.track = Some(track.id);
            }
            response.context_menu(|ui| {
                add_menu(ui, entries, Some(track.id), &mut added);
                if let AnimationSubject::Project(id) = track.subject {
                    if entries.iter().any(|entry| {
                        entry.id == id
                            && entry.kind == Kind::Creature
                            && entry.creature.kind == CreatureKind::Humanoid
                    }) && ui.button("添加人形关节").clicked()
                    {
                        convert = Some((track.id, id));
                        ui.close_menu();
                    }
                }
                if !matches!(track.subject, AnimationSubject::HumanoidPart(..))
                    && ui.button("删除对象及子级").clicked()
                {
                    removed = Some(track.id);
                    ui.close_menu();
                }
            });
        });
    }
    if let Some(track) = added {
        state.track = Some(track.id);
        config.add_object(track, entries);
        return true;
    }
    if let Some((track, owner)) = convert {
        if let Some(entry) = entries.iter().find(|entry| entry.id == owner) {
            state.track = Some(track);
            return config.add_humanoid_joints(track, entry);
        }
    }
    if let Some(id) = removed {
        let mut removed = vec![id];
        let mut cursor = 0;
        while cursor < removed.len() {
            let parent = removed[cursor];
            removed.extend(
                timeline
                    .tracks
                    .iter()
                    .filter(|track| track.parent == Some(parent))
                    .map(|track| track.id),
            );
            cursor += 1;
        }
        timeline.tracks.retain(|track| !removed.contains(&track.id));
        timeline
            .motions
            .retain(|motion| !removed.contains(&motion.track));
        timeline.cues.retain_mut(|cue| {
            let Some(target) = cue.target else {
                return true;
            };
            if !removed.contains(&target) {
                return true;
            }
            if matches!(cue.action, AnimationOperation::Visible { .. }) {
                false
            } else {
                cue.target = None;
                true
            }
        });
        config
            .keyframes
            .retain(|frame| frame.actor.is_none_or(|id| !removed.contains(&id)));
        state.track = None;
        return true;
    }
    false
}

fn actors_panel(
    ui: &mut Ui,
    config: &mut AnimationConfig,
    entries: &[Entry],
    state: &mut State,
) -> bool {
    let mut changed = false;
    ui.strong("演员库");
    ui.label(
        RichText::new("从项目模型添加独立演员；同一个生物可以添加多次，不需要先把生物放到地图上。")
            .color(MUTED),
    );
    ui.add(egui::TextEdit::singleline(&mut state.actor_search).hint_text("搜索演员名称或资源 ID"));
    let query = state.actor_search.trim().to_lowercase();
    let mut added: Option<(String, AnimationSubject)> = None;
    egui::CollapsingHeader::new("项目模型")
        .default_open(true)
        .show(ui, |ui| {
            for entry in entries.iter().filter(|entry| {
                matches!(entry.kind, Kind::Block | Kind::Item | Kind::Creature)
                    && (query.is_empty()
                        || entry.name.to_lowercase().contains(&query)
                        || entry.identifier.to_lowercase().contains(&query))
            }) {
                let kind = match entry.kind {
                    Kind::Creature if entry.creature.kind == CreatureKind::Humanoid => "人形",
                    Kind::Creature => "生物",
                    Kind::Block => "方块",
                    Kind::Item => "物品",
                    _ => continue,
                };
                if ui
                    .button(format!(
                        "＋ {}  ·  {kind}  ·  {}",
                        entry.name, entry.identifier
                    ))
                    .on_hover_text("添加一个独立演员实例，可以在舞台里任意摆放和运动。")
                    .clicked()
                {
                    added = Some((entry.name.clone(), AnimationSubject::Project(entry.id)));
                }
            }
        });
    egui::CollapsingHeader::new("原版展示对象")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, subject) in [
                    (
                        "原版方块",
                        AnimationSubject::Block("minecraft:stone".into()),
                    ),
                    (
                        "原版物品",
                        AnimationSubject::Item("minecraft:diamond".into()),
                    ),
                ] {
                    if query.is_empty() || name.to_lowercase().contains(&query) {
                        if ui.button(format!("＋ {name}")).clicked() {
                            added = Some((name.into(), subject));
                        }
                    }
                }
            });
        });
    if let Some((base, subject)) = added {
        let name = config.unique_actor_name(&base);
        let mut track = AnimationTrack::new(&name, subject, None);
        track.offset = next_actor_offset(config);
        track.scene = Some(project::SceneActor {
            base_yaw: 0.,
            ..Default::default()
        });
        let id = config.add_scene_actor(track, entries);
        state.track = Some(id);
        state.playing_since = None;
        changed = true;
    }

    ui.separator();
    ui.strong("场景演员");
    let actors: Vec<(Uuid, String, bool, bool)> = config
        .actor_roots()
        .into_iter()
        .map(|track| {
            let scene = track.scene.clone().unwrap_or_default();
            (
                track.id,
                track.name.clone(),
                scene.locked,
                scene.initial_visible,
            )
        })
        .collect();
    if actors.is_empty() {
        ui.colored_label(MUTED, "舞台还是空的。从上面的演员库添加第一个演员。");
    }
    let mut duplicate = None;
    let mut remove = None;
    for (id, name, locked, visible) in &actors {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(state.track == Some(*id), name)
                .clicked()
            {
                state.track = Some(*id);
                state.playing_since = None;
            }
            ui.small(if *visible { "可见" } else { "初始隐藏" });
            if *locked {
                ui.small("🔒");
            }
            if ui.small_button("复制").clicked() {
                duplicate = Some(*id);
            }
            if ui
                .add_enabled(!*locked, egui::Button::new("删除").small())
                .on_disabled_hover_text("演员已锁定，请先在属性里解锁。")
                .clicked()
            {
                remove = Some(*id);
            }
        });
    }
    if let Some(id) = duplicate {
        if let Some(copy) = config.duplicate_actor(id) {
            state.track = Some(copy);
            changed = true;
        }
    }
    if let Some(id) = remove {
        if config.remove_actor(id) {
            state.track = None;
            state.route = None;
            state.motion = None;
            changed = true;
        }
    }

    let selected_root = state
        .track
        .and_then(|track| config.actor_root(track).or(Some(track)));
    if let Some(root_id) = selected_root {
        if let Some(track) = config
            .timeline
            .as_mut()
            .and_then(|timeline| timeline.tracks.iter_mut().find(|track| track.id == root_id))
        {
            ui.separator();
            ui.strong("选中演员");
            changed |= ui.text_edit_singleline(&mut track.name).changed();
            let source = match &track.subject {
                AnimationSubject::Project(id) => entries
                    .iter()
                    .find(|entry| entry.id == *id)
                    .map_or("项目模型已删除", |entry| entry.name.as_str()),
                AnimationSubject::HumanoidRig(id) => entries
                    .iter()
                    .find(|entry| entry.id == *id)
                    .map_or("人形模型已删除", |entry| entry.name.as_str()),
                AnimationSubject::Block(_) => "原版方块",
                AnimationSubject::Item(_) => "原版物品",
                AnimationSubject::HumanoidPart(..) => "人形关节",
                AnimationSubject::Camera => "已删除对象",
            };
            ui.label(format!("模型来源：{source}"));
            let scene = track.scene.get_or_insert_with(project::SceneActor::default);
            ui.label("舞台位置（格）");
            ui.horizontal_wrapped(|ui| {
                ui.label("X");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut track.offset[0])
                            .speed(0.05)
                            .range(-256.0..=256.0),
                    )
                    .changed();
                ui.label("高度 Y");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut track.offset[1])
                            .speed(0.05)
                            .range(0.0..=256.0),
                    )
                    .changed();
                ui.label("Z");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut track.offset[2])
                            .speed(0.05)
                            .range(-256.0..=256.0),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("初始朝向");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut scene.base_yaw)
                            .speed(0.5)
                            .suffix("°"),
                    )
                    .changed();
                ui.label("缩放");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut scene.scale)
                            .speed(0.02)
                            .range(0.25..=4.0)
                            .fixed_decimals(2),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(&mut scene.initial_visible, "开始时可见")
                    .changed();
                changed |= ui.checkbox(&mut scene.locked, "锁定舞台摆放").changed();
            });
            if !scene.initial_visible {
                ui.small(
                    "演员仍会生成并保留动画姿势，只是开始时不显示；可用时间轴操作“显示对象”出现。",
                );
            }
        }
    }
    changed
}

fn next_actor_offset(config: &AnimationConfig) -> [f32; 3] {
    let occupied: Vec<glam::Vec3> = config
        .actor_roots()
        .into_iter()
        .map(|track| glam::Vec3::from_array(track.offset))
        .collect();
    let half_x = (config.stage.half_x() - 1.).max(0.);
    let half_z = (config.stage.half_z() - 1.).max(0.);
    let mut candidates = Vec::new();
    let count_x = (half_x / 2.).floor() as i32;
    let count_z = (half_z / 2.).floor() as i32;
    for ix in -count_x..=count_x {
        let x = ix as f32 * 2.;
        for iz in -count_z..=count_z {
            let z = iz as f32 * 2.;
            let point = glam::Vec3::new(x, 0., z);
            if occupied.iter().all(|used| used.distance(point) > 1.5) {
                candidates.push(point);
            }
        }
    }
    candidates
        .into_iter()
        .min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .map_or([0., 0., 0.], |point| point.to_array())
}

fn stage_settings(
    ui: &mut Ui,
    config: &mut AnimationConfig,
    state: &mut State,
    top_map: Option<&WorldTopMap>,
) -> bool {
    ui.strong("舞台区域");
    ui.label(
        RichText::new("默认没有横向限制。需要把演出限制在地图某个区域时，在俯视地图上拖动选择区块；之后可用“取消区块限制”恢复无界。")
            .color(MUTED),
    );
    let mut changed = false;
    let mut limited = config.stage.chunks.is_some();
    let mut chunks = config.stage.chunks.unwrap_or(StageChunks {
        min: [-1, -1],
        max: [0, 0],
    });
    if let Some(map) = top_map {
        let map_image = map.texture(None);
        let map_size = vec2(map_image.size[0] as f32, map_image.size[1] as f32);
        let scale = (ui.available_width() / map_size.x)
            .min(160. / map_size.y)
            .clamp(0.35, 1.5);
        let size = map_size * scale;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let texture =
            ui.ctx()
                .load_texture("舞台区块地图", map_image, egui::TextureOptions::NEAREST);
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let to_chunk = |pointer: Pos2| -> [i32; 2] {
            let px = ((pointer.x - rect.left()) / scale).clamp(0., map_size.x - 1.) as i32;
            let pz = ((pointer.y - rect.top()) / scale).clamp(0., map_size.y - 1.) as i32;
            [
                map.min_chunk[0] + px.div_euclid(16),
                map.min_chunk[1] + pz.div_euclid(16),
            ]
        };
        if response.drag_started_by(egui::PointerButton::Primary) || response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                let chunk = to_chunk(pointer);
                state.map_drag_start = Some(chunk);
                chunks = StageChunks {
                    min: chunk,
                    max: chunk,
                };
                limited = true;
                changed = true;
            }
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            if let (Some(start), Some(pointer)) =
                (state.map_drag_start, response.interact_pointer_pos())
            {
                let current = to_chunk(pointer);
                chunks = StageChunks {
                    min: [start[0].min(current[0]), start[1].min(current[1])],
                    max: [start[0].max(current[0]), start[1].max(current[1])],
                };
                limited = true;
                changed = true;
            }
        }
        if response.drag_stopped() {
            state.map_drag_start = None;
        }
        // Chunk grid and current selection on top of the real block map.
        for cx in map.min_chunk[0]..=map.max_chunk[0] + 1 {
            let x = rect.left() + (cx - map.min_chunk[0]) as f32 * 16. * scale;
            painter.vline(
                x,
                rect.y_range(),
                Stroke::new(1., Color32::from_black_alpha(90)),
            );
        }
        for cz in map.min_chunk[1]..=map.max_chunk[1] + 1 {
            let z = rect.top() + (cz - map.min_chunk[1]) as f32 * 16. * scale;
            painter.hline(
                rect.x_range(),
                z,
                Stroke::new(1., Color32::from_black_alpha(90)),
            );
        }
        let sel = Rect::from_min_max(
            rect.min
                + vec2(
                    (chunks.min[0] - map.min_chunk[0]) as f32 * 16. * scale,
                    (chunks.min[1] - map.min_chunk[1]) as f32 * 16. * scale,
                ),
            rect.min
                + vec2(
                    (chunks.max[0] - map.min_chunk[0] + 1) as f32 * 16. * scale,
                    (chunks.max[1] - map.min_chunk[1] + 1) as f32 * 16. * scale,
                ),
        )
        .intersect(rect);
        if limited {
            painter.rect_filled(sel, 0., Color32::from_rgba_unmultiplied(255, 190, 80, 40));
            painter.rect_stroke(
                sel,
                0.,
                Stroke::new(2., Color32::from_rgb(255, 203, 96)),
                egui::StrokeKind::Inside,
            );
        }
        ui.small("在真实世界俯视地图上按住并拖动选择矩形区块；可跨多个区块。");
    } else {
        ui.colored_label(RED, "无法读取项目世界地图，请先在主窗口打开该地图。");
    }
    if limited && ui.button("取消区块限制（横向无界）").clicked() {
        limited = false;
        changed = true;
    }
    if changed {
        config.stage.chunks = limited.then_some(chunks);
        if limited {
            config.stage.width = config.stage.stage_width();
            config.stage.depth = config.stage.stage_depth();
        }
    }
    if limited {
        ui.label(format!(
            "区块边界：X {}..{}，Z {}..{}（{} × {} 格）",
            chunks.min[0],
            chunks.max[0],
            chunks.min[1],
            chunks.max[1],
            config.stage.stage_width() as i32,
            config.stage.stage_depth() as i32
        ));
    } else {
        ui.label("横向无限制：没有区块边界；只要数值为有限值，演员可到任意 X/Z。");
    }
    let [ax, ay, az] = config.stage.anchor();
    ui.label(format!("游戏世界锚点：({ax:.1}, {ay:.1}, {az:.1})，主世界"));
    ui.horizontal(|ui| {
        ui.label("地面高度 Y");
        changed |= ui
            .add(
                egui::DragValue::new(config.stage.floor_y.get_or_insert(0))
                    .range(-64..=320)
                    .suffix(" 世界 Y"),
            )
            .changed();
        ui.label("演出高度");
        changed |= ui
            .add(
                egui::DragValue::new(&mut config.stage.height)
                    .speed(0.5)
                    .range(1.0..=384.0)
                    .suffix(" 格"),
            )
            .changed();
    });
    if limited {
        ui.label(format!(
            "舞台本地范围：X {:.1}..{:.1}，Y 0..{:.1}，Z {:.1}..{:.1}；超过所选区块边界将阻止生成。",
            -config.stage.half_x(), config.stage.half_x(), config.stage.height,
            -config.stage.half_z(), config.stage.half_z()
        ));
    } else {
        ui.label(format!(
            "垂直范围：Y 0..{:.1}；横向未限制。",
            config.stage.height
        ));
    }
    if let Err(error) = config.validate_stage() {
        ui.colored_label(RED, error.to_string());
    } else if !config.actor_roots().is_empty() {
        ui.colored_label(
            Color32::from_rgb(120, 190, 130),
            "所有演员在整段演出中都位于舞台内。",
        );
    }
    ui.small("更换区块会改变舞台中心在世界中的位置，但不会移动本地坐标或改写关键帧；缩小范围前先调整或删除越界运动。");
    changed
}

fn tree_rows<'a>(
    tracks: &'a [AnimationTrack],
    parent: Option<Uuid>,
    depth: usize,
    rows: &mut Vec<(usize, &'a AnimationTrack)>,
) {
    for track in tracks.iter().filter(|track| track.parent == parent) {
        rows.push((depth, track));
        if depth < tracks.len() {
            tree_rows(tracks, Some(track.id), depth + 1, rows);
        }
    }
}

fn add_menu(
    ui: &mut Ui,
    entries: &[Entry],
    parent: Option<Uuid>,
    added: &mut Option<AnimationTrack>,
) {
    for (label, subject) in [
        (
            "原版方块",
            AnimationSubject::Block("minecraft:stone".into()),
        ),
        (
            "原版物品",
            AnimationSubject::Item("minecraft:diamond".into()),
        ),
    ] {
        if ui.button(label).clicked() {
            *added = Some(AnimationTrack::new(label, subject, parent));
            ui.close_menu();
        }
    }
    ui.menu_button("项目对象", |ui| {
        for entry in entries
            .iter()
            .filter(|entry| matches!(entry.kind, Kind::Block | Kind::Item | Kind::Creature))
        {
            if ui.button(&entry.name).clicked() {
                *added = Some(AnimationTrack::new(
                    &entry.name,
                    AnimationSubject::Project(entry.id),
                    parent,
                ));
                ui.close_menu();
            }
        }
    });
}

fn routes_and_cues(ui: &mut Ui, config: &mut AnimationConfig, state: &mut State) -> bool {
    let tick = state.tick;
    let selected_track = state.track.and_then(|id| config.actor_root(id));
    let mut changed = false;
    let track_names: Vec<(Uuid, String)> = config
        .actor_roots()
        .into_iter()
        .map(|track| (track.id, track.name.clone()))
        .collect();
    let Some(timeline) = config.timeline.as_mut() else {
        return false;
    };
    let root_tracks: Vec<(Uuid, String)> = timeline
        .tracks
        .iter()
        .filter(|track| {
            track.parent.is_none() && !matches!(track.subject, AnimationSubject::HumanoidPart(..))
        })
        .map(|track| (track.id, track.name.clone()))
        .collect();

    ui.strong("路线");
    ui.label(
        RichText::new("路径点使用舞台坐标（格）。路线片段接管根对象的位移，并可接管水平朝向。")
            .color(MUTED),
    );
    let root = selected_track.filter(|id| root_tracks.iter().any(|(root, _)| root == id));
    if ui
        .add_enabled(root.is_some(), egui::Button::new("＋ 给选中根对象新建路线"))
        .clicked()
    {
        let mut route = AnimationRoute {
            name: format!("路线 {}", timeline.routes.len() + 1),
            ..Default::default()
        };
        if let Some(track) = root.and_then(|id| timeline.tracks.iter().find(|track| track.id == id))
        {
            let yaw = track
                .scene
                .as_ref()
                .map_or(0., |scene| scene.base_yaw)
                .to_radians();
            let start = glam::Vec3::from_array(track.offset);
            let forward = glam::Vec3::new(-yaw.sin(), 0., yaw.cos());
            route.points = vec![start.to_array(), (start + forward * 2.).to_array()];
        }
        state.route = Some(route.id);
        timeline.routes.push(route);
        changed = true;
    }
    if root.is_none() {
        ui.small("先在“父子级”里选中一个没有父级的对象。");
    }
    ui.checkbox(
        &mut state.route_tool,
        "在预览中点击地面添加路径点（选中所属路线后使用）",
    );

    let mut delete_route = None;
    for route in &timeline.routes {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(state.route == Some(route.id), &route.name)
                .clicked()
            {
                state.route = Some(route.id);
            }
            if timeline
                .motions
                .iter()
                .any(|motion| motion.route == route.id)
            {
                ui.small("使用中");
            } else if ui.small_button("删除").clicked() {
                delete_route = Some(route.id);
            }
        });
    }
    if let Some(id) = delete_route {
        timeline.routes.retain(|route| route.id != id);
        if state.route == Some(id) {
            state.route = timeline.routes.first().map(|route| route.id);
        }
        changed = true;
    }
    let selected_route = state
        .route
        .filter(|id| timeline.routes.iter().any(|r| r.id == *id));
    if let Some(route) =
        selected_route.and_then(|id| timeline.routes.iter_mut().find(|route| route.id == id))
    {
        ui.separator();
        changed |= ui.text_edit_singleline(&mut route.name).changed();
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut route.closed, "闭合路线").changed();
            changed |= ui.checkbox(&mut route.smooth, "平滑曲线").changed();
            if route.closed {
                ui.small("闭合路线用于绕圈循环");
            }
        });
        let mut speed = if state.route_speed > 0. {
            state.route_speed
        } else {
            2.
        };
        ui.horizontal(|ui| {
            ui.label("新建片段速度");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut speed)
                        .speed(0.05)
                        .range(0.05..=100.)
                        .suffix(" 格/秒"),
                )
                .changed();
        });
        state.route_speed = speed;
        let mut remove = None;
        let point_count = route.points.len();
        for (index, point) in route.points.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("点 {}", index + 1));
                for value in point.iter_mut() {
                    changed |= ui
                        .add(egui::DragValue::new(value).speed(0.05).suffix(" 格"))
                        .changed();
                }
                if point_count > 2 && ui.small_button("删").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            route.points.remove(index);
            changed = true;
        }
        if ui.button("＋ 添加路径点").clicked() {
            let last = route.points.last().copied().unwrap_or([0.; 3]);
            route.points.push(last);
            changed = true;
        }
        let route_length = RouteCurve::new(route).length();
        let route_id = route.id;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    root.is_some(),
                    egui::Button::new("＋ 从播放指针添加移动片段"),
                )
                .on_hover_text(
                    "片段默认走一次并面向行进方向。移动片段会静音同一根对象的位移键，不会删除关键帧。",
                )
                .clicked()
            {
                if let Some(track) = root {
                    let start = tick.min(config.duration.saturating_sub(1));
                    let wanted = (route_length / state.route_speed.max(0.05) * 20.).ceil() as u32;
                    let duration = wanted
                        .max(1)
                        .min((config.duration - start).max(1));
                    let motion = AnimationMotion {
                        id: Uuid::new_v4(),
                        track,
                        route: route_id,
                        start,
                        duration,
                        mode: AnimationRouteMode::Once,
                        easing: AnimationEasing::Linear,
                        orient: true,
                        heading: 0.,
                    };
                    state.motion = Some(motion.id);
                    timeline.motions.push(motion);
                    changed = true;
                }
            }
        });
    }

    ui.separator();
    ui.strong("路线片段");
    let mut delete_motion = None;
    for motion in &timeline.motions {
        let route_name = timeline
            .routes
            .iter()
            .find(|route| route.id == motion.route)
            .map_or("路线已删除", |route| route.name.as_str());
        let track_name = track_names
            .iter()
            .find(|(id, _)| *id == motion.track)
            .map_or("对象已删除", |(_, name)| name.as_str());
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    state.motion == Some(motion.id),
                    format!(
                        "{track_name} · {route_name} · {}–{}",
                        motion.start,
                        motion.start + motion.duration
                    ),
                )
                .clicked()
            {
                state.motion = Some(motion.id);
            }
            if ui.small_button("删除").clicked() {
                delete_motion = Some(motion.id);
            }
        });
    }
    if let Some(id) = delete_motion {
        timeline.motions.retain(|motion| motion.id != id);
        if state.motion == Some(id) {
            state.motion = None;
        }
        changed = true;
    }
    let motion_snapshot = state.motion;
    if let Some(motion) =
        motion_snapshot.and_then(|id| timeline.motions.iter_mut().find(|motion| motion.id == id))
    {
        ui.horizontal(|ui| {
            ui.label("开始");
            changed |= ui
                .add(egui::DragValue::new(&mut motion.start).range(0..=config.duration))
                .changed();
            ui.label("时长");
            changed |= ui
                .add(egui::DragValue::new(&mut motion.duration).range(1..=config.duration.max(1)))
                .changed();
        });
        egui::ComboBox::from_id_salt(("motion-mode", motion.id))
            .selected_text(motion.mode.label())
            .show_ui(ui, |ui| {
                for mode in [
                    AnimationRouteMode::Once,
                    AnimationRouteMode::Loop,
                    AnimationRouteMode::PingPong,
                ] {
                    changed |= ui
                        .selectable_value(&mut motion.mode, mode, mode.label())
                        .changed();
                }
            });
        egui::ComboBox::from_id_salt(("motion-ease", motion.id))
            .selected_text(motion.easing.label())
            .show_ui(ui, |ui| {
                for easing in [
                    AnimationEasing::Linear,
                    AnimationEasing::Smooth,
                    AnimationEasing::Step,
                ] {
                    changed |= ui
                        .selectable_value(&mut motion.easing, easing, easing.label())
                        .changed();
                }
            });
        changed |= ui.checkbox(&mut motion.orient, "沿路线水平朝向").changed();
        if motion.orient {
            ui.horizontal(|ui| {
                ui.label("朝向附加角度");
                changed |= ui
                    .add(egui::DragValue::new(&mut motion.heading).suffix("°"))
                    .changed();
            });
        }
        if motion.mode == AnimationRouteMode::Loop
            && !timeline
                .routes
                .iter()
                .find(|route| route.id == motion.route)
                .is_some_and(|route| route.closed)
        {
            ui.colored_label(RED, "绕圈循环需要闭合路线。");
        }
    }

    ui.separator();
    ui.strong("时间轴操作");
    ui.label(
        RichText::new(
            "操作在指定 tick 执行一次；广播可被逻辑图的“收到广播”节点监听。动画不内嵌命令。",
        )
        .color(MUTED),
    );
    ui.horizontal_wrapped(|ui| {
        let target = selected_track.or_else(|| track_names.first().map(|(id, _)| *id));
        if ui
            .add_enabled(target.is_some(), egui::Button::new("＋ 声音"))
            .clicked()
        {
            let cue = AnimationCue {
                tick: tick.min(config.duration),
                target,
                action: AnimationOperation::Sound {
                    sound: "minecraft:entity.experience_orb.pickup".into(),
                    source: SoundSource::Master,
                    volume: 1.,
                    pitch: 1.,
                },
                ..Default::default()
            };
            state.cue = Some(cue.id);
            timeline.cues.push(cue);
            changed = true;
        }
        if ui
            .add_enabled(target.is_some(), egui::Button::new("＋ 显示 / 隐藏"))
            .clicked()
        {
            let cue = AnimationCue {
                tick: tick.min(config.duration),
                target,
                action: AnimationOperation::Visible { visible: true },
                ..Default::default()
            };
            state.cue = Some(cue.id);
            timeline.cues.push(cue);
            changed = true;
        }
        if ui.button("＋ 广播").clicked() {
            let cue = AnimationCue {
                tick: tick.min(config.duration),
                target: None,
                action: AnimationOperation::Broadcast {
                    channel: "animation".into(),
                },
                ..Default::default()
            };
            state.cue = Some(cue.id);
            timeline.cues.push(cue);
            changed = true;
        }
    });
    let mut delete_cue = None;
    for cue in &timeline.cues {
        let target_name = cue
            .target
            .and_then(|id| track_names.iter().find(|(track, _)| *track == id))
            .map_or("舞台", |(_, name)| name.as_str());
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    state.cue == Some(cue.id),
                    format!("t{} · {} · {}", cue.tick, cue.action.label(), target_name),
                )
                .clicked()
            {
                state.cue = Some(cue.id);
            }
            if ui.small_button("删除").clicked() {
                delete_cue = Some(cue.id);
            }
        });
    }
    if let Some(id) = delete_cue {
        timeline.cues.retain(|cue| cue.id != id);
        if state.cue == Some(id) {
            state.cue = None;
        }
        changed = true;
    }
    let cue_snapshot = state.cue;
    if let Some(cue) = cue_snapshot.and_then(|id| timeline.cues.iter_mut().find(|cue| cue.id == id))
    {
        ui.horizontal(|ui| {
            ui.label("tick");
            changed |= ui
                .add(egui::DragValue::new(&mut cue.tick).range(0..=config.duration))
                .changed();
        });
        let is_visible = matches!(cue.action, AnimationOperation::Visible { .. });
        egui::ComboBox::from_id_salt(("cue-target", cue.id))
            .selected_text(
                cue.target
                    .and_then(|id| track_names.iter().find(|(track, _)| *track == id))
                    .map_or("舞台", |(_, name)| name.as_str()),
            )
            .show_ui(ui, |ui| {
                if !is_visible {
                    changed |= ui.selectable_value(&mut cue.target, None, "舞台").changed();
                }
                for (id, name) in &track_names {
                    changed |= ui
                        .selectable_value(&mut cue.target, Some(*id), name)
                        .changed();
                }
            });
        match &mut cue.action {
            AnimationOperation::Visible { visible } => {
                changed |= ui.selectable_value(visible, true, "显示").clicked();
                changed |= ui.selectable_value(visible, false, "隐藏").clicked();
            }
            AnimationOperation::Sound {
                sound,
                source,
                volume,
                pitch,
            } => {
                changed |= ui.add(field(sound).hint_text("声音资源 ID")).changed();
                egui::ComboBox::from_id_salt(("cue-source", cue.id))
                    .selected_text(source.label())
                    .show_ui(ui, |ui| {
                        for option in SoundSource::ALL {
                            changed |= ui
                                .selectable_value(source, option, option.label())
                                .changed();
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label("音量");
                    changed |= ui
                        .add(egui::DragValue::new(volume).speed(0.05).range(0.0..=10.0))
                        .changed();
                    ui.label("音调");
                    changed |= ui
                        .add(egui::DragValue::new(pitch).speed(0.02).range(0.1..=4.0))
                        .changed();
                });
            }
            AnimationOperation::Broadcast { channel } => {
                changed |= ui.add(field(channel).hint_text("广播名")).changed();
            }
        }
    }
    changed
}

fn settings(ui: &mut Ui, config: &mut AnimationConfig, file: bool) -> bool {
    let min = {
        let timeline = config.timeline.as_ref().unwrap();
        config
            .keyframes
            .iter()
            .map(|frame| frame.tick)
            .chain(timeline.cues.iter().map(|cue| cue.tick))
            .chain(
                timeline
                    .motions
                    .iter()
                    .map(|motion| motion.start + motion.duration),
            )
            .max()
            .unwrap_or(1)
            .max(1)
    };
    let mut changed = ui
        .add(
            egui::DragValue::new(&mut config.duration)
                .range(min..=72_000)
                .prefix("总时长 ")
                .suffix(" tick"),
        )
        .changed();
    let timeline = config.timeline.as_mut().unwrap();
    ui.label("动画过程");
    ui.horizontal_wrapped(|ui| {
        for (value, name) in [
            (AnimationEasing::Linear, "线性"),
            (AnimationEasing::Smooth, "缓入缓出"),
            (AnimationEasing::Step, "逐帧切换"),
        ] {
            changed |= ui
                .selectable_value(&mut timeline.easing, value, name)
                .changed();
        }
    });
    changed |= ui
        .checkbox(&mut timeline.looped, "循环播放直到停止")
        .changed();
    if !timeline.looped {
        changed |= ui
            .radio_value(&mut timeline.hold, false, "播放后恢复")
            .changed();
        changed |= ui
            .radio_value(&mut timeline.hold, true, "播放后保持终点")
            .changed();
    }
    if let Err(error) = config.validate_timeline() {
        ui.colored_label(RED, format!("尚不能生成：{error}"));
    } else if file {
        if let Err(error) = config.validate_stage() {
            ui.colored_label(RED, format!("舞台越界：{error}"));
        }
    }
    if file {
        ui.label(RichText::new("编写时可使用编辑视角；游戏内不会接管玩家视角。").color(MUTED));
    }
    changed
}

#[cfg(test)]
#[test]
fn actor_bounds_raycast_and_axis_parameter_are_stable() {
    let origin = glam::Vec3::new(0., 0., 5.);
    let direction = glam::Vec3::new(0., 0., -1.);
    let distance = ray_aabb_distance(
        origin,
        direction,
        glam::Vec3::splat(-0.5),
        glam::Vec3::splat(0.5),
    )
    .unwrap();
    assert!((distance - 4.5).abs() < 0.0001);
    assert!(ray_aabb_distance(
        glam::Vec3::new(5., 0., 5.),
        direction,
        glam::Vec3::splat(-0.5),
        glam::Vec3::splat(0.5),
    )
    .is_none());
    let s = ray_axis_parameter(
        glam::Vec3::new(2., 0., 5.),
        direction,
        glam::Vec3::ZERO,
        glam::Vec3::X,
    )
    .unwrap();
    assert!((s - 2.).abs() < 0.0001);
    assert!(ray_axis_parameter(
        glam::Vec3::new(0., 0., 5.),
        direction,
        glam::Vec3::ZERO,
        glam::Vec3::Z,
    )
    .is_none());
}

#[cfg(test)]
#[test]
fn new_animations_are_empty_and_horizontally_unbounded() {
    let config = AnimationConfig::default();
    assert!(config.actor_roots().is_empty());
    assert!(config
        .timeline
        .as_ref()
        .is_none_or(|timeline| timeline.tracks.is_empty()));
    assert!(config.stage.chunks.is_none());
    assert!(config
        .stage
        .contains(glam::Vec3::new(100_000., 1., -80_000.)));
    assert!(!config
        .stage
        .contains(glam::Vec3::new(f32::INFINITY, 1., 0.)));
    assert!(config.stage.validate().is_ok());
}
