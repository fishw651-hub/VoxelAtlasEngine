use super::actions::field;
use super::*;
use crate::project::{ItemChoice, LogicGraph, LogicKind as K, LogicNode, LOGIC_CONDITIONS};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const SIZE: egui::Vec2 = vec2(196., 62.);
const LANES: [&str; 3] = ["输入", "执行", "输出"];
const COLORS: [Color32; 3] = [
    Color32::from_rgb(114, 188, 247),
    Color32::from_rgb(200, 149, 97),
    Color32::from_rgb(138, 209, 159),
];

#[derive(Clone, Copy)]
enum ViewCommand {
    ZoomIn,
    ZoomOut,
    Fit,
    Origin,
}

#[derive(Clone)]
struct State {
    selection: Option<Uuid>,
    wire: Option<(Uuid, bool)>,
    offset: egui::Vec2,
    query: String,
    context_position: Option<egui::Vec2>,
    diagnostics: bool,
    center: bool,
    open_resource: Option<(K, Uuid)>,
    template: Option<logic_templates::Form>,
    group: HashSet<Uuid>,
    clipboard: Vec<LogicNode>,
    zoom: f32,
    view_command: Option<ViewCommand>,
    connections_for: Option<(Uuid, u64)>,
    connections: Arc<Vec<(Uuid, String)>>,
    resources_key: Option<u64>,
    resources: Arc<Resources>,
    canvas_rect: Option<Rect>,
    canvas_layer: Option<egui::LayerId>,
    interactive_rects: Arc<Vec<Rect>>,
    canvas_panning: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            selection: None,
            wire: None,
            offset: egui::Vec2::ZERO,
            query: String::new(),
            context_position: None,
            diagnostics: false,
            center: false,
            open_resource: None,
            template: None,
            group: HashSet::new(),
            clipboard: Vec::new(),
            zoom: 1.,
            view_command: None,
            connections_for: None,
            connections: Arc::new(Vec::new()),
            resources_key: None,
            resources: Arc::new(Resources::default()),
            canvas_rect: None,
            canvas_layer: None,
            interactive_rects: Arc::new(Vec::new()),
            canvas_panning: false,
        }
    }
}

impl App {
    pub(super) fn draw_logic_window(&mut self, ctx: &Context, index: usize, project_id: Uuid) {
        let Some(id) = self.tabs[index].logic_window else {
            return;
        };
        let Some(entry) = self.tabs[index].doc.meta.entry(id) else {
            self.tabs[index].logic_window = None;
            return;
        };
        let viewport = egui::ViewportId::from_hash_of((project_id, "logic"));
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("逻辑图 · {}", project::plain(&entry.name)))
            .with_inner_size([1110., 710.])
            .with_min_inner_size([840., 480.]);
        ctx.show_viewport_immediate(viewport, builder, |ctx, class| {
            let state_key = egui::Id::new((project_id, id, "logic view"));
            let view_only = ctx
                .data(|data| data.get_temp::<State>(state_key))
                .is_some_and(|state| logic_view_only_input(&state, ctx));
            let history = self.tabs[index].begin_history_for(ctx, !view_only);
            let mut save =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
            let mut close = ctx.input(|input| input.viewport().close_requested());
            let mut draw = |ui: &mut Ui| {
                let editor = &mut self.tabs[index];
                let mut state = ui
                    .ctx()
                    .data(|data| data.get_temp::<State>(state_key))
                    .unwrap_or_default();
                if let Some((_, node)) = editor
                    .navigation
                    .logic_focus
                    .take()
                    .filter(|(graph, _)| *graph == id)
                {
                    state.center = state.selection != Some(node);
                    state.selection = Some(node);
                }
                if editor.back_button(ui) {
                    return;
                }
                let door_position = editor
                    .block_selection
                    .or(editor.hover)
                    .unwrap_or(editor.doc.world.focus);
                let mut insert_template = false;
                if let Some(form) = &mut state.template {
                    let (submit, cancel) = form.draw(ui, &editor.doc.meta);
                    insert_template = submit;
                    if cancel {
                        state.template = None;
                    }
                }
                if insert_template {
                    if let Some(form) = state.template.take() {
                        match form.apply(editor, id) {
                            Ok(navigation::Location::Logic(_, node)) => {
                                state.selection = node;
                                state.center = true;
                                editor.doc.dirty = true;
                            }
                            Ok(target) => {
                                editor.doc.dirty = true;
                                editor.jump(
                                    ctx,
                                    navigation::Location::Logic(id, state.selection),
                                    target,
                                );
                                ui.ctx().data_mut(|data| data.insert_temp(state_key, state));
                                return;
                            }
                            Err(error) => {
                                let mut form = form;
                                form.error(error);
                                state.template = Some(form);
                            }
                        }
                    }
                }
                let signature = resources_signature(&editor.doc.meta);
                if state.resources_key != Some(signature) {
                    state.resources = Arc::new(Resources::new(&editor.doc.meta));
                    state.resources_key = Some(signature);
                }
                let resources = Arc::clone(&state.resources);
                if let Some(entry) = editor.doc.meta.entry_mut(id) {
                    editor.doc.dirty |= draw_graph(
                        ui,
                        entry,
                        &resources,
                        &mut state,
                        &mut save,
                        &mut close,
                        &mut editor.logic_trace,
                        door_position,
                    );
                }
                if let Some((kind, resource)) = state.open_resource.take() {
                    if let Some(target) = navigation::resource(&editor.doc.meta, kind, resource) {
                        editor.jump(
                            ctx,
                            navigation::Location::Logic(id, state.selection),
                            target,
                        );
                    }
                }
                ui.ctx().data_mut(|data| data.insert_temp(state_key, state));
                if editor.status.1 {
                    ui.colored_label(RED, &editor.status.0);
                }
            };
            if class == egui::ViewportClass::Embedded {
                egui::Window::new("逻辑图")
                    .id(egui::Id::new((project_id, id)))
                    .default_size([940., 660.])
                    .show(ctx, |ui| draw(ui));
            } else {
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG))
                    .show(ctx, draw);
            }
            self.tabs[index].end_history(ctx, history);
            if save {
                self.save(project_id);
            }
            if close {
                self.tabs[index].logic_window = None;
            }
        });
    }
}

#[derive(Default)]
struct Resources {
    grouped: HashMap<Kind, Vec<(Uuid, String)>>,
    story: Vec<(Uuid, String)>,
    presets: Vec<(Uuid, String)>,
    items: Vec<(Uuid, String)>,
}

impl Resources {
    fn new(meta: &Meta) -> Self {
        let mut grouped: HashMap<Kind, Vec<(Uuid, String)>> = HashMap::new();
        for entry in &meta.entries {
            grouped
                .entry(entry.kind)
                .or_default()
                .push((entry.id, entry.name.clone()));
        }
        Self {
            grouped,
            items: meta
                .entries
                .iter()
                .filter(|entry| entry.kind == Kind::Item)
                .map(|entry| (entry.id, project::plain(&entry.name)))
                .collect(),
            story: meta
                .stories
                .iter()
                .map(|node| (node.id, node.name.clone()))
                .collect(),
            presets: meta
                .animation_presets()
                .map(|(entry, preset)| (preset.id, format!("{} / {}", entry.name, preset.name)))
                .collect(),
        }
    }

    fn for_node(&self, kind: K) -> &[(Uuid, String)] {
        match kind {
            K::Story => &self.story,
            K::Preset => &self.presets,
            _ => kind
                .reference()
                .and_then(|kind| self.grouped.get(&kind))
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        }
    }
}

fn hash_text(hash: &mut u64, text: &str) {
    mix_hash(hash, &(text.len() as u64).to_le_bytes());
    mix_hash(hash, text.as_bytes());
}

fn mix_hash(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

/// 只为会出现在资源选择器里的内容取指纹；名称或引用目标变了，菜单下一次就重建。
fn resources_signature(meta: &Meta) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for entry in &meta.entries {
        hash_text(&mut hash, entry.kind.folder());
        mix_hash(&mut hash, entry.id.as_bytes());
        hash_text(&mut hash, &entry.name);
    }
    for story in &meta.stories {
        mix_hash(&mut hash, story.id.as_bytes());
        hash_text(&mut hash, &story.name);
    }
    for (entry, preset) in meta.animation_presets() {
        mix_hash(&mut hash, preset.id.as_bytes());
        hash_text(&mut hash, &entry.name);
        hash_text(&mut hash, &preset.name);
    }
    hash
}

pub(super) fn resource_picker(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    selected: &mut Option<Uuid>,
    options: &[(Uuid, String)],
) -> bool {
    let original = *selected;
    let label = options
        .iter()
        .find(|(id, _)| Some(*id) == *selected)
        .map_or("请选择", |(_, label)| label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(178.)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "无");
            for (id, name) in options {
                ui.selectable_value(selected, Some(*id), name);
            }
        });
    original != *selected
}

fn item_picker(
    ui: &mut Ui,
    id: impl std::hash::Hash + Copy,
    selected: &mut Option<ItemChoice>,
    project_items: &[(Uuid, String)],
    allow_empty: bool,
) -> bool {
    let original = selected.clone();
    let label = match selected {
        Some(ItemChoice::Project(id)) => project_items
            .iter()
            .find(|(candidate, _)| candidate == id)
            .map(|(_, name)| format!("项目 · {name}"))
            .unwrap_or_else(|| "已删除的项目物品".into()),
        Some(ItemChoice::Vanilla(id)) => format!("原版 · {id}"),
        None if allow_empty => "使用旧版物品 ID 参数".into(),
        None => "请选择物品".into(),
    };
    ui.menu_button(label, |ui| {
        ui.set_min_width(260.);
        ui.label(RichText::new("项目物品").size(11.5).color(MUTED));
        let mut chosen: Option<ItemChoice> = None;
        if allow_empty
            && ui
                .selectable_label(selected.is_none(), "不指定，沿用旧参数")
                .clicked()
        {
            chosen = Some(ItemChoice::Vanilla(String::new()));
        }
        egui::ScrollArea::vertical()
            .id_salt((id, "project items"))
            .max_height(118.)
            .show(ui, |ui| {
                for (item_id, name) in project_items {
                    let active =
                        matches!(selected, Some(ItemChoice::Project(value)) if *value == *item_id);
                    if ui.selectable_label(active, name).clicked() {
                        chosen = Some(ItemChoice::Project(*item_id));
                    }
                }
                if project_items.is_empty() {
                    ui.label(RichText::new("项目中还没有物品").size(11.).color(MUTED));
                }
            });
        ui.separator();
        ui.label(
            RichText::new("Minecraft 1.19.4 原版物品")
                .size(11.5)
                .color(MUTED),
        );
        let query_key = egui::Id::new((id, "vanilla item search"));
        let mut query = ui
            .data(|data| data.get_temp::<String>(query_key))
            .unwrap_or_default();
        ui.add(
            egui::TextEdit::singleline(&mut query)
                .hint_text("搜索物品 ID")
                .desired_width(f32::INFINITY),
        );
        let needle = query.trim().to_lowercase();
        ui.data_mut(|data| data.insert_temp(query_key, query));
        egui::ScrollArea::vertical()
            .id_salt((id, "vanilla items"))
            .max_height(230.)
            .show(ui, |ui| {
                for name in project::vanilla_items() {
                    let id = format!("minecraft:{name}");
                    if !needle.is_empty() && !id.contains(&needle) {
                        continue;
                    }
                    let active =
                        matches!(selected, Some(ItemChoice::Vanilla(value)) if *value == id);
                    if ui.selectable_label(active, &id).clicked() {
                        chosen = Some(ItemChoice::Vanilla(id));
                    }
                }
            });
        if let Some(chosen) = chosen {
            *selected = match chosen {
                ItemChoice::Vanilla(value) if allow_empty && value.is_empty() => None,
                other => Some(other),
            };
            ui.close_menu();
        }
    });
    original != *selected
}

pub(super) fn graph_choices(meta: &Meta) -> Vec<(Uuid, String)> {
    meta.entries
        .iter()
        .filter(|entry| entry.kind == Kind::Script)
        .map(|entry| (entry.id, project::plain(&entry.name)))
        .collect()
}

/// 只有脚本条目的标识或名称会影响图选项，物品窗口拖动时据此复用上一帧的选项。
pub(super) fn graph_choices_signature(meta: &Meta) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for entry in &meta.entries {
        if entry.kind == Kind::Script {
            mix_hash(&mut hash, entry.id.as_bytes());
            hash_text(&mut hash, &entry.name);
        }
    }
    hash
}

pub(super) fn behavior_picker(
    ui: &mut Ui,
    graph: &mut Option<Uuid>,
    options: &[(Uuid, String)],
    open: &mut Option<Uuid>,
) -> bool {
    ui.label("逻辑图");
    let changed = resource_picker(ui, "behavior", graph, options);
    if let Some(id) = *graph {
        if ui.small_button("打开").clicked() {
            *open = Some(id);
        }
    }
    changed
}

#[cfg(test)]
fn view(
    ui: &mut Ui,
    entry: &mut Entry,
    resources: &Resources,
    save: &mut bool,
    close: &mut bool,
) -> bool {
    let key = ui.id().with(entry.id);
    let mut state = ui
        .ctx()
        .data_mut(|data| data.get_temp::<State>(key))
        .unwrap_or_default();
    let changed = draw_graph(
        ui,
        entry,
        resources,
        &mut state,
        save,
        close,
        &mut logic_trace::Trace::default(),
        [0; 3],
    );
    ui.ctx().data_mut(|data| data.insert_temp(key, state));
    changed
}

fn draw_graph(
    ui: &mut Ui,
    entry: &mut Entry,
    resources: &Resources,
    state: &mut State,
    save: &mut bool,
    close: &mut bool,
    trace: &mut logic_trace::Trace,
    door_position: Pos,
) -> bool {
    let id = entry.id;
    let graph = &mut entry.logic;
    let mut changed = false;
    egui::TopBottomPanel::top("logic tools")
        .frame(
            Frame::new()
                .fill(HEADER)
                .inner_margin(Margin::symmetric(12, 9)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, &entry.name, 16.);
                ui.separator();
                Frame::new()
                    .fill(widgets::CARD)
                    .stroke(Stroke::new(1_f32, LINE))
                    .corner_radius(7.)
                    .inner_margin(Margin::symmetric(5, 2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        ui.menu_button("+ 新建节点", |ui| {
                            if let Some(kind) = node_menu(ui, &mut state.query, None) {
                                state.selection = Some(graph.add(kind));
                                changed = true;
                            }
                        });
                    });
                Frame::new()
                    .fill(widgets::CARD)
                    .stroke(Stroke::new(1_f32, LINE))
                    .corner_radius(7.)
                    .inner_margin(Margin::symmetric(5, 2))
                    .show(ui, |ui| {
                        ui.menu_button("模板与示例", |ui| {
                            logic_templates::menu(ui, &mut state.template, door_position);
                            ui.separator();
                            ui.label("示例节点");
                            for (index, name) in EXAMPLES.iter().enumerate() {
                                if ui.button(*name).clicked() {
                                    state.selection = Some(example(graph, index, resources));
                                    state.view_command = Some(ViewCommand::Fit);
                                    changed = true;
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action(ui, "保存项目", TEXT, true, 94.).clicked() {
                        *save = true;
                    }
                    if action(ui, "关闭", TEXT, false, 64.).clicked() {
                        *close = true;
                    }
                });
            });
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("画布").size(11.5).color(MUTED));
                if logic_toolbar_button(ui, "缩小", "缩小画布（Ctrl+滚轮）") {
                    state.view_command = Some(ViewCommand::ZoomOut);
                }
                ui.label(
                    RichText::new(format!("{:.0}%", state.zoom * 100.))
                        .size(11.5)
                        .color(MUTED),
                );
                if logic_toolbar_button(ui, "放大", "放大画布（Ctrl+滚轮）") {
                    state.view_command = Some(ViewCommand::ZoomIn);
                }
                if logic_toolbar_button(ui, "适配", "缩放并平移，让所有节点回到可见范围")
                {
                    state.view_command = Some(ViewCommand::Fit);
                }
                if logic_toolbar_button(ui, "原点", "回到画布原点并恢复 100%") {
                    state.view_command = Some(ViewCommand::Origin);
                }
                ui.separator();
                ui.checkbox(&mut state.diagnostics, "链路诊断");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("拖动空白平移 · Ctrl+滚轮缩放")
                            .size(11.)
                            .color(MUTED),
                    );
                });
            });
        });
    egui::SidePanel::right("logic properties")
        .default_width(292.)
        .min_width(240.)
        .max_width(380.)
        .resizable(true)
        .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(12)))
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| changed |= properties(ui, graph, state, resources));
        });
    if state.diagnostics {
        egui::TopBottomPanel::bottom("logic diagnostics")
            .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(8)))
            .show_inside(ui, |ui| {
                if let Some(node) = trace.viewer(ui, id, graph) {
                    state.selection = Some(node);
                    state.center = true;
                }
                if let Some(node) = graph
                    .nodes
                    .iter()
                    .find(|node| node.kind.lane() == 0 && node.next.is_none())
                {
                    if ui
                        .small_button(format!("未连接后续 · {}", node.kind.label()))
                        .clicked()
                    {
                        state.selection = Some(node.id);
                        state.center = true;
                    }
                }
            });
    }
    egui::CentralPanel::default()
        .frame(Frame::new().fill(INSET))
        .show_inside(ui, |ui| {
            changed |= canvas(ui, graph, state);
        });
    changed
}

fn node_menu(ui: &mut Ui, query: &mut String, lane: Option<usize>) -> Option<K> {
    ui.add(
        egui::TextEdit::singleline(query)
            .hint_text("搜索节点")
            .desired_width(160.),
    );
    let mut selected = None;
    egui::ScrollArea::vertical()
        .max_height(290.)
        .show(ui, |ui| {
            for (index, name) in LANES.into_iter().enumerate() {
                if lane.is_some_and(|lane| lane != index) {
                    continue;
                }
                let mut options = K::ALL
                    .iter()
                    .copied()
                    .filter(|kind| {
                        !matches!(kind, K::BlockEvent | K::Commands)
                            && kind.lane() == index
                            && kind.label().contains(query.trim())
                    })
                    .peekable();
                if lane.is_none() && options.peek().is_some() {
                    ui.label(RichText::new(name).size(11.).color(COLORS[index]));
                }
                for kind in options {
                    if ui.button(kind.label()).clicked() {
                        selected = Some(kind);
                        ui.close_menu();
                    }
                }
            }
        });
    if selected.is_some() {
        query.clear();
    }
    selected
}

fn logic_toolbar_button(ui: &mut Ui, label: &str, hint: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.))
            .corner_radius(5.)
            .min_size(vec2(0., 25.)),
    )
    .on_hover_text(hint)
    .clicked()
}

/// 历史事务先于界面运行，因此只使用上一帧保存的画布范围和命中区。
/// 画布空白处拖动、中键拖动和滚轮缩放都只是视图操作；节点和端口仍会开启编辑事务。
fn logic_view_only_input(state: &State, ctx: &Context) -> bool {
    let (pointer, keyboard, scrolling, pointer_action) = ctx.input(|input| {
        (
            input
                .pointer
                .hover_pos()
                .or_else(|| input.pointer.interact_pos()),
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Key { .. } | egui::Event::Text(_))),
            input.smooth_scroll_delta != egui::Vec2::ZERO
                || input.raw_scroll_delta != egui::Vec2::ZERO,
            input.pointer.any_pressed() || input.pointer.any_down() || input.pointer.any_released(),
        )
    });
    if state.canvas_panning && !keyboard {
        return true;
    }
    if keyboard {
        return false;
    }
    let Some(area) = state.canvas_rect else {
        return false;
    };
    let Some(pointer) = pointer.filter(|pointer| area.contains(*pointer)) else {
        return false;
    };
    if let Some(canvas) = state.canvas_layer {
        if let Some(layer) = ctx.layer_id_at(pointer) {
            if layer != canvas {
                return false;
            }
        }
    }
    if scrolling {
        return true;
    }
    pointer_action
        && !state
            .interactive_rects
            .iter()
            .any(|rect| rect.contains(pointer))
}

const MIN_CANVAS_ZOOM: f32 = 0.55;
const MAX_CANVAS_ZOOM: f32 = 1.8;

fn canvas(ui: &mut Ui, graph: &mut LogicGraph, state: &mut State) -> bool {
    let (area, background) =
        ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
    if let Some(command) = state.view_command.take() {
        match command {
            ViewCommand::ZoomIn => {
                let zoom = (state.zoom * 1.2).min(MAX_CANVAS_ZOOM);
                zoom_canvas(state, area, zoom, None);
            }
            ViewCommand::ZoomOut => {
                let zoom = (state.zoom / 1.2).max(MIN_CANVAS_ZOOM);
                zoom_canvas(state, area, zoom, None);
            }
            ViewCommand::Fit => fit_canvas(graph, state, area),
            ViewCommand::Origin => {
                state.zoom = 1.;
                state.offset = egui::Vec2::ZERO;
            }
        }
    }
    if std::mem::take(&mut state.center) {
        if let Some(node) = graph
            .nodes
            .iter()
            .find(|node| Some(node.id) == state.selection)
        {
            state.offset = area.size() * 0.5
                - (vec2(node.position[0], node.position[1]) + SIZE * 0.5) * state.zoom;
        }
    }
    if background.dragged_by(egui::PointerButton::Primary)
        || background.dragged_by(egui::PointerButton::Middle)
    {
        state.offset += background.drag_delta();
    }
    if background.clicked() {
        state.wire = None;
        state.group.clear();
    }
    if !ui.ctx().wants_keyboard_input() {
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::C)) {
            state.clipboard = graph
                .nodes
                .iter()
                .filter(|node| {
                    node.kind != K::BlockEvent
                        && (if state.group.is_empty() {
                            Some(node.id) == state.selection
                        } else {
                            state.group.contains(&node.id)
                        })
                })
                .cloned()
                .collect();
        }
    }
    let pasted = !ui.ctx().wants_keyboard_input()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::V))
        && paste_nodes(graph, state);

    let pointer_inside = ui.rect_contains_pointer(area);
    let zoom_scroll = if pointer_inside {
        ui.input_mut(|input| {
            if input.modifiers.command || input.modifiers.ctrl {
                let delta = input.smooth_scroll_delta.y;
                input.smooth_scroll_delta = egui::Vec2::ZERO;
                delta
            } else {
                0.
            }
        })
    } else {
        0.
    };
    if zoom_scroll != 0. {
        let anchor = ui.input(|input| input.pointer.hover_pos());
        let zoom =
            (state.zoom * (zoom_scroll * 0.0015).exp()).clamp(MIN_CANVAS_ZOOM, MAX_CANVAS_ZOOM);
        zoom_canvas(state, area, zoom, anchor);
    }
    state.zoom = state.zoom.clamp(MIN_CANVAS_ZOOM, MAX_CANVAS_ZOOM);

    let zoom = state.zoom;
    let origin = area.min + state.offset;
    if background.secondary_clicked() {
        state.context_position = background
            .interact_pointer_pos()
            .map(|pointer| (pointer - origin) / zoom);
        state.wire = None;
        state.query.clear();
    }
    let mut created = None;
    background.context_menu(|ui| {
        ui.menu_button("新建组件", |ui| {
            created = node_menu(ui, &mut state.query, None);
        });
    });
    if let Some(kind) = created {
        let id = graph.add(kind);
        if let Some(position) = state.context_position.take() {
            if let Some(node) = graph.nodes.last_mut() {
                node.position = [position.x, position.y];
            }
        }
        state.selection = Some(id);
    }

    let paint = ui.painter_at(area);
    paint_grid(&paint, area, state.offset, zoom);
    if graph.nodes.is_empty() {
        paint.text(
            area.center(),
            Align2::CENTER_CENTER,
            "还没有节点\n从上方「+ 新建节点」添加，或从「模板与示例」开始",
            FontId::proportional(13.),
            MUTED,
        );
    }

    let indices: HashMap<Uuid, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    let position = |node: &LogicNode| origin + vec2(node.position[0], node.position[1]) * zoom;
    for node in &graph.nodes {
        for (branch, target) in [(false, node.next), (true, node.other)] {
            if let Some(index) = target.and_then(|target| indices.get(&target)) {
                let next = &graph.nodes[*index];
                let from = output(position(node), branch, zoom);
                let to = input(position(next), zoom);
                if wire_bounds(from, to).intersects(area) {
                    wire(&paint, from, to, COLORS[node.kind.lane()], branch);
                }
            }
        }
    }
    if let Some((source, branch)) = state.wire {
        if let (Some(node), Some(pointer)) = (
            graph.nodes.iter().find(|node| node.id == source),
            ui.input(|input| input.pointer.hover_pos()),
        ) {
            wire(
                &paint,
                output(position(node), branch, zoom),
                pointer,
                COLORS[node.kind.lane()],
                branch,
            );
        }
    }

    let mut changed = created.is_some() || pasted;
    let mut connection = None;
    let mut movement = None;
    let mut interactive_rects = Vec::new();
    for node in &mut graph.nodes {
        let pos = position(node);
        let size = SIZE * zoom;
        let rect = Rect::from_min_size(pos, size);
        if !rect.expand(10.).intersects(area) {
            continue;
        }
        let selected = state.selection == Some(node.id) || state.group.contains(&node.id);
        let color = COLORS[node.kind.lane()];
        let controls = rect.shrink2(vec2(13., 0.) * zoom).intersect(area);
        let response = ui.interact(
            controls,
            ui.id().with((node.id, "node")),
            egui::Sense::click_and_drag(),
        );
        interactive_rects.push(response.rect);
        let hovered = response.hovered();
        paint.rect(
            rect,
            (6. * zoom).clamp(3., 7.),
            if selected {
                widgets::ACCENT_SOFT
            } else if hovered {
                CONTROL_HOVER
            } else {
                CONTROL
            },
            Stroke::new(
                if selected { 1.6_f32 } else { 1.0_f32 },
                if selected { color } else { LINE },
            ),
            StrokeKind::Inside,
        );
        paint.rect_filled(
            Rect::from_min_size(
                pos + vec2(2., 4.) * zoom,
                vec2(3. * zoom, size.y - 8. * zoom),
            ),
            (2. * zoom).clamp(1., 2.),
            color,
        );
        paint.text(
            pos + vec2(13., 9.) * zoom,
            Align2::LEFT_TOP,
            node.kind.label(),
            FontId::proportional((13. * zoom).clamp(9., 19.)),
            TEXT,
        );
        if zoom >= 0.72 {
            if let Some(summary) = node_summary(node) {
                paint.text(
                    pos + vec2(13., 33.) * zoom,
                    Align2::LEFT_TOP,
                    summary,
                    FontId::proportional((10.5 * zoom).clamp(8.5, 14.)),
                    MUTED,
                );
            }
        }
        if response.clicked() && ui.input(|input| input.modifiers.command || input.modifiers.shift)
        {
            if state.group.is_empty() {
                state.group.extend(state.selection);
            }
            if !state.group.insert(node.id) {
                state.group.remove(&node.id);
                state.selection = state.group.iter().next().copied();
            } else {
                state.selection = Some(node.id);
            }
        } else if response.clicked() || response.drag_started() {
            if !state.group.contains(&node.id) {
                state.group.clear();
            }
            state.selection = Some(node.id);
        }
        if response.dragged() {
            movement = Some((node.id, response.drag_delta() / zoom));
        }
        if node.kind.lane() != 0 {
            let pin = pin(
                ui,
                &paint,
                area,
                input(pos, zoom),
                (node.id, "in"),
                color,
                zoom,
            )
            .on_hover_text("执行输入");
            interactive_rects.push(pin.rect);
            if pin.clicked() {
                if let Some((source, branch)) =
                    state.wire.take().filter(|(source, _)| *source != node.id)
                {
                    connection = Some((source, branch, node.id));
                }
                state.selection = Some(node.id);
            }
        }
        let branch_count = if matches!(node.kind, K::If | K::While) {
            2
        } else {
            1
        };
        for branch in 0..branch_count {
            let secondary = branch == 1;
            let label = port_name(node.kind, secondary);
            let pin_pos = output(pos, secondary, zoom);
            if branch_count == 2 && zoom >= 0.78 {
                paint.text(
                    pin_pos - vec2(11., 0.),
                    Align2::RIGHT_CENTER,
                    label,
                    FontId::proportional((10. * zoom).clamp(8.5, 12.5)),
                    MUTED,
                );
            }
            let pin = pin(
                ui,
                &paint,
                area,
                pin_pos,
                (node.id, if secondary { "other" } else { "next" }),
                color,
                zoom,
            )
            .on_hover_text(label);
            interactive_rects.push(pin.rect);
            if pin.clicked() {
                state.wire = Some((node.id, secondary));
                state.selection = Some(node.id);
            } else if pin.secondary_clicked() {
                if secondary {
                    node.other = None;
                } else {
                    node.next = None;
                }
                state.wire = None;
                changed = true;
            }
        }
    }
    if let Some((selected, delta)) = movement.filter(|(_, delta)| *delta != egui::Vec2::ZERO) {
        for node in &mut graph.nodes {
            if node.id == selected || state.group.contains(&node.id) {
                node.position[0] += delta.x;
                node.position[1] += delta.y;
            }
        }
        changed = true;
    }
    if let Some((source, secondary, next)) = connection {
        if can_link(graph, source, next) {
            if let Some(node) = graph.nodes.iter_mut().find(|node| node.id == source) {
                if secondary {
                    node.other = Some(next);
                } else {
                    node.next = Some(next);
                }
                changed = true;
            }
        }
    }
    state.canvas_rect = Some(area);
    state.canvas_layer = Some(ui.layer_id());
    state.interactive_rects = Arc::new(interactive_rects);
    state.canvas_panning = background.dragged_by(egui::PointerButton::Primary)
        || background.dragged_by(egui::PointerButton::Middle);
    changed
}

fn node_summary(node: &LogicNode) -> Option<String> {
    if node.kind == K::BlockEvent {
        let label = match node.block_event_kind() {
            Some(crate::project::BlockEventKind::Click) => "点击方块时",
            Some(crate::project::BlockEventKind::Press) => "按下方块时",
            Some(crate::project::BlockEventKind::Release) => "松开方块时",
            Some(crate::project::BlockEventKind::Break) => "方块被挖掘时",
            None => "未设置事件",
        };
        return Some(label.to_owned());
    }
    if node.kind == K::ItemGain {
        return Some(match &node.item {
            Some(ItemChoice::Project(_)) => "项目物品数量增加时".into(),
            Some(ItemChoice::Vanilla(id)) => format!("{id} 数量增加时"),
            None => "尚未选择物品".into(),
        });
    }
    let value = node
        .args
        .iter()
        .find(|value| !value.trim().is_empty())?
        .trim();
    let mut summary: String = value.chars().take(20).collect();
    if value.chars().count() > 20 {
        summary.push('…');
    }
    Some(summary)
}

fn paint_grid(paint: &egui::Painter, area: Rect, offset: egui::Vec2, zoom: f32) {
    let mut step = 24. * zoom;
    while step < 12. {
        step *= 2.;
    }
    let mut mesh = egui::Mesh::default();
    let start = vec2(offset.x.rem_euclid(step), offset.y.rem_euclid(step));
    let mut x = start.x;
    while x < area.width() {
        let mut y = start.y;
        while y < area.height() {
            mesh.add_colored_rect(
                Rect::from_center_size(area.min + vec2(x, y), vec2(1.6, 1.6)),
                LINE,
            );
            y += step;
        }
        x += step;
    }
    paint.add(egui::Shape::mesh(mesh));
}

fn zoom_canvas(state: &mut State, area: Rect, target: f32, anchor: Option<egui::Pos2>) {
    let old = state.zoom.clamp(MIN_CANVAS_ZOOM, MAX_CANVAS_ZOOM);
    let next = target.clamp(MIN_CANVAS_ZOOM, MAX_CANVAS_ZOOM);
    if (next - old).abs() <= f32::EPSILON {
        state.zoom = next;
        return;
    }
    let pivot = anchor.unwrap_or(area.center()) - area.min;
    let world = (pivot - state.offset) / old;
    state.offset = pivot - world * next;
    state.zoom = next;
}

fn fit_canvas(graph: &LogicGraph, state: &mut State, area: Rect) {
    if graph.nodes.is_empty() {
        state.zoom = 1.;
        state.offset = egui::Vec2::ZERO;
        return;
    }
    let mut min = vec2(f32::INFINITY, f32::INFINITY);
    let mut max = vec2(f32::NEG_INFINITY, f32::NEG_INFINITY);
    for node in &graph.nodes {
        let pos = vec2(node.position[0], node.position[1]);
        min = min.min(pos);
        max = max.max(pos + SIZE);
    }
    let bounds = (max - min).max(egui::Vec2::splat(1.));
    let available = (area.size() - vec2(72., 72.)).max(egui::Vec2::splat(1.));
    let zoom = (available.x / bounds.x)
        .min(available.y / bounds.y)
        .clamp(MIN_CANVAS_ZOOM, MAX_CANVAS_ZOOM);
    state.zoom = zoom;
    state.offset = area.size() * 0.5 - (min + bounds * 0.5) * zoom;
}

fn paste_nodes(graph: &mut LogicGraph, state: &mut State) -> bool {
    if state.clipboard.is_empty() || graph.nodes.len() + state.clipboard.len() > 256 {
        return false;
    }
    let ids: HashMap<_, _> = state
        .clipboard
        .iter()
        .map(|node| (node.id, Uuid::new_v4()))
        .collect();
    state.group = ids.values().copied().collect();
    state.selection = state.clipboard.first().map(|node| ids[&node.id]);
    graph
        .nodes
        .extend(state.clipboard.iter().cloned().map(|mut node| {
            node.id = ids[&node.id];
            node.next = node.next.and_then(|id| ids.get(&id).copied());
            node.other = node.other.and_then(|id| ids.get(&id).copied());
            node.position[0] += 26.;
            node.position[1] += 26.;
            node
        }));
    true
}

fn input(pos: egui::Pos2, zoom: f32) -> egui::Pos2 {
    pos + vec2(0., 37.) * zoom
}
fn output(pos: egui::Pos2, secondary: bool, zoom: f32) -> egui::Pos2 {
    pos + vec2(SIZE.x, if secondary { 51. } else { 33. }) * zoom
}

fn wire_bounds(from: egui::Pos2, to: egui::Pos2) -> Rect {
    let reach = ((to.x - from.x).abs() * 0.45).max(32.);
    let xs = [from.x, from.x + reach, to.x - reach, to.x];
    let min_x = xs.into_iter().fold(f32::INFINITY, f32::min);
    let max_x = xs.into_iter().fold(f32::NEG_INFINITY, f32::max);
    Rect::from_min_max(
        pos2(min_x - 4., from.y.min(to.y) - 4.),
        pos2(max_x + 4., from.y.max(to.y) + 4.),
    )
}

fn wire(paint: &egui::Painter, from: egui::Pos2, to: egui::Pos2, color: Color32, alternate: bool) {
    let reach = ((to.x - from.x).abs() * 0.45).max(32.);
    paint.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [from, from + vec2(reach, 0.), to - vec2(reach, 0.), to],
        false,
        Color32::TRANSPARENT,
        Stroke::new(if alternate { 1.1 } else { 1.8_f32 }, color),
    ));
}

fn pin(
    ui: &mut Ui,
    paint: &egui::Painter,
    area: Rect,
    pos: egui::Pos2,
    id: (Uuid, &str),
    color: Color32,
    zoom: f32,
) -> egui::Response {
    let response = ui.interact(
        Rect::from_center_size(pos, vec2(18., (18. * zoom - 1.).clamp(12., 18.))).intersect(area),
        ui.id().with(id),
        egui::Sense::click(),
    );
    let radius = (5. * zoom).clamp(4., 7.);
    paint.circle(pos, radius, color, Stroke::new(1_f32, INSET));
    if response.hovered() {
        paint.circle_stroke(pos, radius + 1.5, Stroke::new(1.2_f32, TEXT));
    }
    response
}

fn port_name(kind: K, second: bool) -> &'static str {
    match (kind, second) {
        (K::If, false) => "成立",
        (K::If, true) => "否则",
        (K::While, false) => "循环体",
        (K::While, true) => "完成",
        _ => "继续执行",
    }
}

fn can_link(graph: &LogicGraph, from: Uuid, to: Uuid) -> bool {
    let indices: HashMap<Uuid, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    can_link_indexed(graph, &indices, from, to)
}

fn can_link_indexed(
    graph: &LogicGraph,
    indices: &HashMap<Uuid, usize>,
    from: Uuid,
    to: Uuid,
) -> bool {
    let mut stack = vec![to];
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = stack.pop() {
        if from == id {
            return false;
        }
        if seen.insert(id) {
            if let Some(node) = indices.get(&id).map(|index| &graph.nodes[*index]) {
                stack.extend([node.next, node.other].into_iter().flatten());
            }
        }
    }
    true
}

fn topology_signature(graph: &LogicGraph) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for node in &graph.nodes {
        mix_hash(&mut hash, node.id.as_bytes());
        hash_text(&mut hash, node.kind.label());
        for link in [node.next, node.other] {
            match link {
                Some(id) => {
                    hash = hash.wrapping_mul(0x100_0000_01b3) ^ 1;
                    mix_hash(&mut hash, id.as_bytes());
                }
                None => {
                    hash = hash.wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    hash
}

fn ensure_connections(graph: &LogicGraph, state: &mut State) {
    let Some(id) = state.selection else {
        state.connections_for = None;
        state.connections = Arc::new(Vec::new());
        return;
    };
    let signature = topology_signature(graph);
    if state.connections_for == Some((id, signature)) {
        return;
    }
    let indices: HashMap<Uuid, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    let connections = graph
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind.lane() != 0 && can_link_indexed(graph, &indices, id, node.id))
        .map(|(index, node)| (node.id, format!("{} · {}", index + 1, node.kind.label())))
        .collect();
    state.connections = Arc::new(connections);
    state.connections_for = Some((id, signature));
}

fn properties(
    ui: &mut Ui,
    graph: &mut LogicGraph,
    state: &mut State,
    resources: &Resources,
) -> bool {
    let Some(id) = state.selection else {
        widgets::empty_state(
            ui,
            "未选择节点",
            "在画布上点选一个节点，就能在这里编辑参数、引用和下一步。",
        );
        return false;
    };
    ensure_connections(graph, state);
    let connections = Arc::clone(&state.connections);
    let Some(node) = graph.nodes.iter_mut().find(|node| node.id == id) else {
        state.selection = None;
        state.connections_for = None;
        widgets::empty_state(ui, "节点已不存在", "请重新在画布上选择一个节点。");
        return false;
    };
    let kind = node.kind;
    let mut changed = false;
    changed |= widgets::inspector_card(ui, kind.label(), Some(LANES[kind.lane()]), |ui| {
        let mut card_changed = false;
        if kind == K::BlockEvent {
            ui.label(
                RichText::new(
                    node.block_event_kind()
                        .map_or("未知事件", |event| match event {
                            crate::project::BlockEventKind::Click => "点击方块",
                            crate::project::BlockEventKind::Press => "按下方块",
                            crate::project::BlockEventKind::Release => "松开方块",
                            crate::project::BlockEventKind::Break => "挖掘方块",
                        }),
                )
                .size(12.5)
                .color(TEXT),
            );
            ui.label(
                RichText::new("此节点由已放置方块的事件入口触发，可在方块操作栏添加或删除事件。")
                    .size(11.)
                    .color(MUTED),
            );
            if node.binding.is_none() {
                ui.colored_label(RED, "方块绑定已失效");
            }
        } else if matches!(kind, K::ItemGain | K::HitItem) {
            ui.label(if kind == K::ItemGain {
                "要在背包里增加的物品"
            } else {
                "左键命中生物时要求主手持有的物品"
            });
            card_changed |= item_picker(
                ui,
                (id, "item choice"),
                &mut node.item,
                &resources.items,
                kind != K::ItemGain,
            );
            if kind == K::HitItem && node.item.is_none() {
                if node.args.is_empty() {
                    node.args.push(kind.defaults()[0].into());
                }
                ui.label(RichText::new("旧版物品 ID 参数").size(11.).color(MUTED));
                card_changed |= ui
                    .add(field(&mut node.args[0]).desired_width(f32::INFINITY))
                    .changed();
            }
            ui.label(
                RichText::new(if kind == K::ItemGain {
                    "每位玩家单独记录数量，只在净增加时触发；不影响原版物品用途。"
                } else {
                    "项目物品按实际自定义身份匹配，不会误匹配同载体的原版物品。"
                })
                .size(10.5)
                .color(MUTED),
            );
        } else if kind.fields().is_empty() {
            ui.label(RichText::new("此节点没有额外参数。").size(12.).color(MUTED));
        }
        for (index, label) in kind
            .fields()
            .iter()
            .enumerate()
            .filter(|_| !matches!(kind, K::BlockEvent | K::ItemGain | K::HitItem))
        {
            ui.label(RichText::new(*label).size(12.).color(MUTED));
            if node.args.len() <= index {
                node.args.push(kind.defaults()[index].into());
            }
            if let Some(options) = field_choices(kind, index) {
                let value = &mut node.args[index];
                egui::ComboBox::from_id_salt((id, index))
                    .selected_text(value.as_str())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for option in options {
                            card_changed |= ui
                                .selectable_value(value, (*option).to_owned(), *option)
                                .changed();
                        }
                    });
            } else if kind == K::Equip && index == 1 {
                ui.horizontal(|ui| {
                    card_changed |= ui
                        .add(field(&mut node.args[index]).desired_width(128.))
                        .changed();
                    ui.menu_button("槽位", |ui| {
                        for slot in [
                            "weapon.mainhand",
                            "weapon.offhand",
                            "armor.head",
                            "armor.chest",
                            "armor.legs",
                            "armor.feet",
                        ] {
                            if ui.button(slot).clicked() {
                                node.args[index] = slot.into();
                                card_changed = true;
                                ui.close_menu();
                            }
                        }
                        for slot in 0..9 {
                            let slot = format!("hotbar.{slot}");
                            if ui.button(&slot).clicked() {
                                node.args[index] = slot;
                                card_changed = true;
                                ui.close_menu();
                            }
                        }
                    });
                });
            } else if matches!(kind, K::Commands | K::Code) {
                card_changed |= ui
                    .add(
                        egui::TextEdit::multiline(&mut node.args[index])
                            .desired_rows(5)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    )
                    .changed();
            } else {
                card_changed |= ui
                    .add(field(&mut node.args[index]).desired_width(f32::INFINITY))
                    .changed();
            }
        }
        card_changed
    });
    if kind.reference().is_some() || matches!(kind, K::Story | K::Preset) {
        ui.add_space(4.);
        let choices = resources.for_node(kind);
        changed |= widgets::inspector_card(
            ui,
            "引用资源",
            Some("选择这个节点要操作的输入项、故事或行动。"),
            |ui| {
                let mut card_changed = false;
                card_changed |= resource_picker(ui, (id, "ref"), &mut node.reference, choices);
                if let Some(reference) = node.reference {
                    if ui.small_button("打开引用资源").clicked() {
                        state.open_resource = Some((kind, reference));
                    }
                }
                card_changed
            },
        );
    }
    ui.add_space(4.);
    changed |= widgets::inspector_card(
        ui,
        "执行连接",
        Some("可以从下拉框指定下一步，也可以直接在画布上连接端口。"),
        |ui| {
            let mut card_changed = false;
            ui.label(RichText::new(port_name(kind, false)).size(12.).color(MUTED));
            card_changed |= resource_picker(ui, (id, "next"), &mut node.next, &connections);
            if matches!(kind, K::If | K::While) {
                ui.label(RichText::new(port_name(kind, true)).size(12.).color(MUTED));
                card_changed |= resource_picker(ui, (id, "other"), &mut node.other, &connections);
            }
            card_changed
        },
    );
    ui.add_space(12.);
    let width = ui.available_width();
    if action(ui, "删除节点", RED, false, width).clicked() {
        graph.nodes.retain(|node| node.id != id);
        for node in &mut graph.nodes {
            if node.next == Some(id) {
                node.next = None;
            }
            if node.other == Some(id) {
                node.other = None;
            }
        }
        state.selection = None;
        state.connections_for = None;
        state.wire = None;
        changed = true;
    }
    changed
}

fn field_choices(kind: K, index: usize) -> Option<&'static [&'static str]> {
    match (kind, index) {
        (K::If | K::While, 0) => Some(LOGIC_CONDITIONS),
        (K::If | K::While, 2) => Some(&["否", "是"]),
        (K::Move, 1) => Some(&["锁定", "解锁"]),
        (K::Mining, 1) => Some(&["限制", "恢复"]),
        (K::Mode, 1) => Some(&["survival", "creative", "adventure", "spectator"]),
        (K::Fill, 3) => Some(&["replace", "destroy", "keep", "hollow", "outline"]),
        (K::Score, 2) => Some(&["set", "add", "remove"]),
        (K::Math, 2) => Some(&["=", "+=", "-=", "*=", "/=", "%=", "<", ">", "><"]),
        (K::Sound, 2) => Some(&[
            "master", "music", "record", "weather", "block", "hostile", "neutral", "player",
            "ambient", "voice",
        ]),
        _ => None,
    }
}

const EXAMPLES: [&str; 6] = [
    "用标题显示玩家名称",
    "进区域触发剧情",
    "锁定所有玩家",
    "全体转向最近的僵尸",
    "全体传送到项目生物",
    "解除所有玩家的移动锁定",
];

fn example(graph: &mut LogicGraph, index: usize, resources: &Resources) -> Uuid {
    let (input, action, command) = match index {
        0 => (K::Command, K::Title, "atlas_title"),
        1 => (K::Enter, K::Story, ""),
        2 => (K::Command, K::Move, "atlas_freeze"),
        3 => (K::Command, K::Face, "atlas_face"),
        4 => (K::Command, K::TeleportMob, "atlas_tp"),
        _ => (K::Command, K::Move, "atlas_unfreeze"),
    };
    let from = graph.add(input);
    let to = graph.add(action);
    for node in graph
        .nodes
        .iter_mut()
        .filter(|node| node.id == from || node.id == to)
    {
        node.reference = resources.for_node(node.kind).first().map(|(id, _)| *id);
        if node.id == from {
            if !command.is_empty() {
                node.args[0] = command.into();
            }
            node.next = Some(to);
        } else if index == 5 {
            node.args[1] = "解锁".into();
        }
    }
    if index == 1 {
        from
    } else {
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_examples_export_and_reopen_with_vanilla_item() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::new(temp.path().join("projects"))?;
        let meta = store.create(
            Details {
                name: "逻辑图测试".into(),
                ..Default::default()
            },
            &Cover::Keep,
        )?;
        let mut doc = store.open(meta)?;
        let region = Entry::new(Kind::Region, "入口", "");
        let region_id = region.id;
        let mut mob = Entry::new(Kind::Creature, "僵尸", "minecraft:zombie");
        mob.creature.spawn = Some([2, 64, 4]);
        let mob_id = mob.id;
        doc.meta.entries.extend([region, mob]);
        let story = project::StoryNode {
            name: "开场".into(),
            ..Default::default()
        };
        let story_id = story.id;
        doc.meta.stories.push(story);
        let resources = Resources::new(&doc.meta);
        let mut logic = Entry::new(Kind::Script, "示例", "");
        let logic_id = logic.id;
        for index in 0..EXAMPLES.len() {
            example(&mut logic.logic, index, &resources);
        }
        let entry = logic.logic.add(K::Call);
        let broadcast = logic.logic.add(K::Broadcast);
        let receiver = logic.logic.add(K::Receive);
        let title = logic
            .logic
            .nodes
            .iter()
            .find(|node| node.kind == K::Title)
            .unwrap()
            .id;
        logic
            .logic
            .nodes
            .iter_mut()
            .find(|node| node.id == entry)
            .unwrap()
            .next = Some(broadcast);
        logic
            .logic
            .nodes
            .iter_mut()
            .find(|node| node.id == receiver)
            .unwrap()
            .next = Some(title);
        let mut item = Entry::new(Kind::Item, "钥匙", "");
        let item_id = item.id;
        let config = item.item.as_mut().unwrap();
        config.display_name = Some("钥匙".into());
        config.vanilla = Some(project::VanillaItem {
            base: "minecraft:golden_sword".into(),
            lore: "开门用".into(),
            enchantments: vec![project::ItemEnchantment {
                id: "minecraft:sharpness".into(),
                level: 3,
            }],
            nbt: "{Unbreakable:1b}".into(),
            use_graph: Some(logic_id),
            usage: project::VanillaUse::Attack,
            book: None,
        });
        doc.meta.entries.extend([logic, item]);
        store.save(&mut doc, &Cover::Keep)?;
        let world = store.world(doc.meta.id);
        let dir = world.join("datapacks/voxel_atlas/data/voxel_atlas/functions");
        let read =
            |path: &str| std::fs::read_to_string(dir.join(format!("{path}.mcfunction"))).unwrap();
        let node_body = |kind| {
            let graph = &doc.meta.entry(logic_id).unwrap().logic;
            let node = graph.nodes.iter().find(|node| node.kind == kind).unwrap();
            read(&format!("logic/{logic_id}/{}", node.id.simple()))
        };
        assert!(node_body(K::Title).contains("\"selector\":\"@s\""));
        assert!(read("tick").contains("scoreboard players enable @a atlas_title"));
        assert!(read(&format!("regions/{region_id}/enter")).contains(&format!("logic/{logic_id}/")));
        assert!(node_body(K::Story).contains(&format!("stories/{story_id}/trigger")));
        assert!(read(&format!("stories/{story_id}/trigger")).contains("va_story matches 1"));
        assert!(node_body(K::Move)
            .contains("execute as @a at @s run function voxel_atlas:logic/freeze"));
        assert!(read("logic/lock_tick").contains("if score @s va_lock = #owner va_lock"));
        assert!(node_body(K::Face)
            .contains("type=minecraft:zombie,distance=0..,sort=nearest,limit=1] eyes"));
        assert!(node_body(K::TeleportMob).contains(&format!("tag=va_npc_{}", mob_id.simple())));
        assert!(read(&format!("objects/{logic_id}")).contains(&entry.simple().to_string()));
        assert!(node_body(K::Broadcast).contains("function voxel_atlas:logic/broadcast/"));
        let give = read(&format!("items/{item_id}/give"));
        assert!(give.contains("minecraft:golden_sword{Unbreakable:1b"));
        assert!(give.contains("Name:") && give.contains("Lore:") && give.contains("lvl:3s"));
        assert!(!give.contains("CustomModelData"));
        assert!(read(&format!("items/{item_id}/use")).contains(&format!("objects/{logic_id}")));

        let reopened = store.open(store.list()?.remove(0))?;
        assert_eq!(reopened.meta.entry(logic_id).unwrap().logic.nodes.len(), 15);
        let zip = temp.path().join("地图.zip");
        store.export(&reopened.meta, &zip)?;
        let archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
        assert!(archive
            .file_names()
            .any(|path| path.ends_with(&format!("/stories/{story_id}/trigger.mcfunction"))));
        Ok(())
    }

    #[test]
    fn canvas_renders_an_example_and_its_properties() {
        let mut entry = Entry::new(Kind::Script, "示例", "");
        let resources = Resources::default();
        example(&mut entry.logic, 0, &resources);
        let ctx = Context::default();
        style(&ctx);
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1110., 710.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    view(ui, &mut entry, &resources, &mut false, &mut false);
                });
            },
        );
        assert!(output.shapes.len() > 20);
    }

    fn view_action(state: &State, input: egui::RawInput) -> bool {
        let ctx = Context::default();
        let mut result = false;
        let _ = ctx.run(input, |ctx| result = logic_view_only_input(state, ctx));
        result
    }

    fn pointer_event(pos: egui::Pos2) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1000., 700.))),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn logic_blank_canvas_gestures_are_view_only_but_node_gestures_are_editable() {
        let area = Rect::from_min_size(pos2(50., 50.), vec2(800., 500.));
        let node = Rect::from_min_size(pos2(200., 200.), vec2(120., 50.));
        let state = State {
            canvas_rect: Some(area),
            interactive_rects: Arc::new(vec![node]),
            ..Default::default()
        };
        assert!(view_action(&state, pointer_event(pos2(80., 80.))));
        assert!(!view_action(&state, pointer_event(pos2(220., 220.))));
        assert!(!view_action(&state, pointer_event(pos2(20., 20.))));

        let wheel = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1000., 700.))),
            events: vec![
                egui::Event::PointerMoved(pos2(220., 220.)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., 24.),
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        assert!(view_action(&state, wheel));

        let panning = State {
            canvas_panning: true,
            ..Default::default()
        };
        let ctx = Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            assert!(logic_view_only_input(&panning, ctx));
        });

        let mut panning_with_key = state.clone();
        panning_with_key.canvas_panning = true;
        let key = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1000., 700.))),
            events: vec![
                egui::Event::PointerMoved(pos2(80., 80.)),
                egui::Event::Key {
                    key: egui::Key::V,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        assert!(!view_action(&panning_with_key, key));
    }

    #[test]
    fn canvas_clicks_under_a_popup_are_not_treated_as_view_only() {
        let pointer = pos2(80., 80.);
        let area = Rect::from_min_size(pos2(50., 50.), vec2(800., 500.));
        let ctx = Context::default();
        let _ = ctx.run(pointer_event(pointer), |ctx| {
            let background = egui::CentralPanel::default()
                .show(ctx, |ui| ui.layer_id())
                .inner;
            let state = State {
                canvas_rect: Some(area),
                canvas_layer: Some(background),
                ..Default::default()
            };
            assert_eq!(ctx.layer_id_at(pointer), Some(background));
            assert!(logic_view_only_input(&state, ctx));
            let overlay = egui::Area::new(egui::Id::new("logic test popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(60., 60.))
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(150., 120.));
                });
            assert_eq!(ctx.layer_id_at(pointer), Some(overlay.response.layer_id));
            assert!(!logic_view_only_input(&state, ctx));
        });
    }

    #[test]
    fn canvas_zoom_is_anchored_and_clamped() {
        let area = Rect::from_min_size(pos2(20., 30.), vec2(780., 560.));
        let mut state = State {
            zoom: 1.4,
            offset: vec2(64., -31.),
            ..Default::default()
        };
        let anchor = pos2(250., 211.);
        let world = (anchor - area.min - state.offset) / state.zoom;
        zoom_canvas(&mut state, area, 0.7, Some(anchor));
        let after = area.min + state.offset + world * state.zoom;
        assert!((after - anchor).length() < 0.001);
        assert!((state.zoom - 0.7).abs() < 1e-5);
        zoom_canvas(&mut state, area, 99., Some(anchor));
        assert_eq!(state.zoom, MAX_CANVAS_ZOOM);
        zoom_canvas(&mut state, area, 0.001, Some(anchor));
        assert_eq!(state.zoom, MIN_CANVAS_ZOOM);
    }

    #[test]
    fn canvas_fit_shows_all_nodes_and_empty_graphs_reset() {
        let mut graph = LogicGraph::default();
        let first = graph.add(K::Command);
        let second = graph.add(K::Move);
        for (id, position) in [(first, [20., 60.]), (second, [320., 160.])] {
            graph
                .nodes
                .iter_mut()
                .find(|node| node.id == id)
                .unwrap()
                .position = position;
        }
        let area = Rect::from_min_size(pos2(20., 30.), vec2(780., 560.));
        let mut state = State::default();
        fit_canvas(&graph, &mut state, area);
        assert!(state.zoom >= MIN_CANVAS_ZOOM && state.zoom <= MAX_CANVAS_ZOOM);
        let mut min = egui::Vec2::splat(f32::INFINITY);
        let mut max = egui::Vec2::splat(f32::NEG_INFINITY);
        for node in &graph.nodes {
            let top_left =
                area.min + state.offset + vec2(node.position[0], node.position[1]) * state.zoom;
            min = min.min(top_left.to_vec2());
            max = max.max((top_left + SIZE * state.zoom).to_vec2());
        }
        assert!(min.x >= area.left() && min.y >= area.top());
        assert!(max.x <= area.right() && max.y <= area.bottom());
        let center = ((min + max) * 0.5).to_pos2();
        assert!(
            (center - area.center()).length() < 0.01,
            "center={center:?} expected={:?} offset={:?} zoom={} bounds={min:?}..{max:?}",
            area.center(),
            state.offset,
            state.zoom
        );

        let empty = LogicGraph::default();
        state.zoom = 1.7;
        state.offset = vec2(40., -20.);
        fit_canvas(&empty, &mut state, area);
        assert_eq!(state.zoom, 1.);
        assert_eq!(state.offset, egui::Vec2::ZERO);
    }

    #[test]
    fn wire_bounds_cover_endpoints_and_off_screen_wires_are_rejected_for_drawing() {
        let a = pos2(10., 50.);
        let b = pos2(400., 90.);
        let bounds = wire_bounds(a, b);
        assert!(bounds.contains(a) && bounds.contains(b));
        let area = Rect::from_min_size(pos2(0., 0.), vec2(300., 300.));
        assert!(wire_bounds(pos2(30., 50.), pos2(280., 250.)).intersects(area));
        assert!(!wire_bounds(pos2(500., 500.), pos2(700., 700.)).intersects(area));

        let from = pos2(500., 20.);
        let to = pos2(10., 300.);
        let bounds = wire_bounds(from, to);
        assert!(bounds.contains(from) && bounds.contains(to));
        assert!(bounds.max.x > from.x + 4.);
        assert!(bounds.min.x < to.x - 4.);
    }

    #[test]
    fn indexed_link_check_matches_a_naive_walk_and_connections_are_cached() {
        fn reaches(graph: &LogicGraph, from: Uuid, to: Uuid) -> bool {
            let mut stack = vec![to];
            let mut seen = std::collections::HashSet::new();
            while let Some(id) = stack.pop() {
                if id == from {
                    return true;
                }
                if seen.insert(id) {
                    if let Some(node) = graph.nodes.iter().find(|node| node.id == id) {
                        stack.extend([node.next, node.other].into_iter().flatten());
                    }
                }
            }
            false
        }

        let mut graph = LogicGraph::default();
        let a = graph.add(K::Command);
        let b = graph.add(K::Move);
        let c = graph.add(K::If);
        graph
            .nodes
            .iter_mut()
            .find(|node| node.id == a)
            .unwrap()
            .next = Some(b);
        graph
            .nodes
            .iter_mut()
            .find(|node| node.id == b)
            .unwrap()
            .other = Some(c);
        graph
            .nodes
            .iter_mut()
            .find(|node| node.id == c)
            .unwrap()
            .next = Some(a);
        let indices: HashMap<Uuid, usize> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        for from in [a, b, c] {
            for to in [a, b, c] {
                assert_eq!(
                    can_link_indexed(&graph, &indices, from, to),
                    !reaches(&graph, from, to),
                    "{from} -> {to}"
                );
            }
        }
        assert!(!can_link(&graph, a, c));

        let mut state = State {
            selection: Some(a),
            ..Default::default()
        };
        ensure_connections(&graph, &mut state);
        let first = Arc::clone(&state.connections);
        let signature = state.connections_for;
        ensure_connections(&graph, &mut state);
        assert!(Arc::ptr_eq(&first, &state.connections));
        assert_eq!(signature, state.connections_for);
        graph
            .nodes
            .iter_mut()
            .find(|node| node.id == a)
            .unwrap()
            .next = None;
        ensure_connections(&graph, &mut state);
        assert_ne!(signature, state.connections_for);
        assert!(!Arc::ptr_eq(&first, &state.connections));
        state.selection = Some(b);
        let before = Arc::clone(&state.connections);
        ensure_connections(&graph, &mut state);
        assert!(!Arc::ptr_eq(&before, &state.connections));
    }
}
