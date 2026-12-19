use super::*;
use crate::project::{FieldKind, GoalKind, StoryField, StoryGoal, StoryNode, StoryTrigger};

/// 剧情编辑器的界面状态。
#[derive(Clone)]
pub(super) struct StoryState {
    pub selected: Option<Uuid>,
    pub search: String,
    /// 正在拉线：从哪个节点的哪个选项（None = 主 out）拉出。
    pub link_from: Option<(Uuid, Option<Uuid>)>,
    pub(super) actor_without_node: Option<Uuid>,
    pub(super) canvas_offset: egui::Vec2,
    pub(super) open_preset: Option<Uuid>,
    center_selected: bool,
    reveal_selected: bool,
}

impl Default for StoryState {
    fn default() -> Self {
        Self {
            selected: None,
            search: String::new(),
            link_from: None,
            actor_without_node: None,
            canvas_offset: egui::Vec2::ZERO,
            open_preset: None,
            center_selected: false,
            reveal_selected: false,
        }
    }
}

impl StoryState {
    pub(super) fn focus_node(&mut self, node: Uuid) {
        if self.selected != Some(node) {
            self.search.clear();
            self.select(Some(node));
            self.reveal_selected = true;
        }
    }

    pub(super) fn focus_creature(&mut self, meta: &Meta, creature: Uuid) {
        let belongs_to_creature = |node: &&StoryNode| node.actor == Some(creature);
        let node = meta
            .stories
            .iter()
            .filter(belongs_to_creature)
            .find(|node| Some(node.id) == self.selected)
            .or_else(|| meta.stories.iter().find(belongs_to_creature));
        self.search.clear();
        self.select(node.map(|node| node.id));
        self.reveal_selected = node.is_some();
        self.actor_without_node = node.is_none().then_some(creature);
        if node.is_none() {
            self.canvas_offset = egui::Vec2::ZERO;
        }
    }

    pub(super) fn focus_dialogue(&mut self, meta: &Meta, dialogue: Uuid) {
        if let Some(actor) = meta
            .entries
            .iter()
            .find(|entry| entry.kind == Kind::Creature && entry.creature.dialogue == Some(dialogue))
        {
            self.focus_creature(meta, actor.id);
        } else {
            self.search.clear();
            self.select(None);
        }
    }

    fn select(&mut self, node: Option<Uuid>) {
        self.selected = node;
        self.actor_without_node = None;
        self.center_selected = node.is_some();
        self.reveal_selected = false;
        self.link_from = None;
    }
}

pub(super) fn story_editor(ui: &mut Ui, meta: &mut Meta, state: &mut StoryState) -> bool {
    let mut changed = false;
    if state
        .actor_without_node
        .is_some_and(|id| meta.entry(id).is_none())
    {
        state.actor_without_node = None;
    }
    if state.actor_without_node.is_none()
        && !meta
            .stories
            .iter()
            .any(|node| Some(node.id) == state.selected)
    {
        state.select(meta.stories.first().map(|node| node.id));
    }
    ui.horizontal_top(|ui| {
        changed |= list(ui, meta, state, 160.);
        ui.separator();
        let width = (ui.available_width() - 160. - 360. - 24.).max(200.);
        changed |= canvas(ui, meta, state, width);
        ui.separator();
        changed |= inspector(ui, meta, state, 360.);
    });
    changed
}

fn list(ui: &mut Ui, meta: &mut Meta, state: &mut StoryState, width: f32) -> bool {
    let mut changed = false;
    let height = ui.available_height();
    ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        heading(ui, "剧情内容", 16.);
        ui.add(
            egui::TextEdit::singleline(&mut state.search)
                .hint_text("搜索内容")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.);
        if ui
            .add(
                egui::Button::new(RichText::new("+ 新建内容").size(12.).color(BG))
                    .fill(GREEN)
                    .min_size(vec2(width - 8., 28.)),
            )
            .clicked()
        {
            let mut node = StoryNode::default();
            node.name = format!("内容 {}", meta.stories.len() + 1);
            node.actor = state.actor_without_node;
            node.position = [
                40. + (meta.stories.len() % 4) as f32 * 200.,
                40. + (meta.stories.len() / 4) as f32 * 110.,
            ];
            let id = node.id;
            meta.stories.push(node);
            state.select(Some(id));
            state.search.clear();
            state.reveal_selected = true;
            changed = true;
        }
        ui.add_space(6.);
        let query = state.search.trim().to_lowercase();
        let actors: Vec<(Uuid, String)> = meta
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::Creature)
            .map(|entry| (entry.id, project::plain(&entry.name)))
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("story node list")
            .show(ui, |ui| {
                for node in &meta.stories {
                    if !query.is_empty() && !node.name.to_lowercase().contains(&query) {
                        continue;
                    }
                    let selected = state.selected == Some(node.id);
                    let actor = node
                        .actor
                        .and_then(|id| actors.iter().find(|(actor_id, _)| *actor_id == id))
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| "未绑定生物".into());
                    let response = ui.add(
                        egui::Button::new(
                            RichText::new(format!("{}  ·  {}", node.name, actor))
                                .size(11.5)
                                .color(if selected { GREEN } else { TEXT }),
                        )
                        .fill(if selected {
                            SELECTED
                        } else {
                            Color32::TRANSPARENT
                        })
                        .min_size(vec2(width - 8., 30.)),
                    );
                    if response.clicked() {
                        state.select(Some(node.id));
                    }
                    if selected && state.reveal_selected {
                        response.scroll_to_me(Some(Align::Center));
                        state.reveal_selected = false;
                    }
                }
            });
    });
    changed
}

/// 卡片尺寸与端口半径。
const CARD: egui::Vec2 = egui::vec2(190., 74.);
const PORT: f32 = 7.;

fn canvas(ui: &mut Ui, meta: &mut Meta, state: &mut StoryState, width: f32) -> bool {
    let height = ui.available_height().max(280.);
    let (rect, background) = ui.allocate_exact_size(vec2(width, height), egui::Sense::drag());
    if std::mem::take(&mut state.center_selected) {
        if let Some(node) = meta
            .stories
            .iter()
            .find(|node| Some(node.id) == state.selected)
        {
            let [x, y] = node.position;
            state.canvas_offset = rect.size() / 2. - CARD / 2. - vec2(x, y);
        }
    }
    state.canvas_offset += background.drag_delta();
    let origin = rect.min + state.canvas_offset;
    let paint = ui.painter_at(rect);
    paint.rect_filled(rect, 8., Color32::from_rgb(12, 12, 15));
    let grid = Stroke::new(1_f32, Color32::from_rgb(26, 26, 31));
    let spacing = 24.;
    for i in 1..(rect.width() / spacing) as i32 {
        paint.vline(rect.left() + i as f32 * spacing, rect.y_range(), grid);
    }
    for i in 1..(rect.height() / spacing) as i32 {
        paint.hline(rect.x_range(), rect.top() + i as f32 * spacing, grid);
    }
    let mut changed = false;
    let names: Vec<(Uuid, String)> = meta
        .stories
        .iter()
        .map(|node| (node.id, node.name.clone()))
        .collect();
    let mut cards: Vec<(Uuid, Rect, Rect)> = Vec::new(); // (id, card, in port)
    let mut links: Vec<(Rect, Rect)> = Vec::new();
    let mut out_ports: Vec<(Uuid, Option<Uuid>, Rect)> = Vec::new();
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let mut hovered_port: Option<(Uuid, Option<Uuid>)> = None;

    // 先画连线，再画卡片。
    for node in &meta.stories {
        let card = Rect::from_min_size(origin + vec2(node.position[0], node.position[1]), CARD);
        let in_port = Rect::from_center_size(card.left_center(), vec2(PORT * 2., PORT * 2.));
        cards.push((node.id, card, in_port));
        let out = Rect::from_center_size(card.right_center(), vec2(PORT * 2., PORT * 2.));
        out_ports.push((node.id, None, out));
        for field in &node.fields {
            if field.kind == FieldKind::Option {
                if let Some(target) = field.out {
                    if let Some((_, to, _)) = cards.iter().find(|(id, _, _)| *id == target) {
                        links.push((out, *to));
                    }
                }
            }
        }
        if let Some(target) = node.next {
            if let Some((_, to, _)) = cards.iter().find(|(id, _, _)| *id == target) {
                links.push((out, *to));
            }
        }
    }
    for (from, to) in &links {
        paint.add(egui::epaint::CubicBezierShape::from_points_stroke(
            [
                from.right_center(),
                from.right_center() + vec2(50., 0.),
                to.left_center() - vec2(50., 0.),
                to.left_center(),
            ],
            false,
            Color32::TRANSPARENT,
            Stroke::new(1.6_f32, Color32::from_rgb(120, 200, 140)),
        ));
    }

    for node in &mut meta.stories {
        let card = Rect::from_min_size(origin + vec2(node.position[0], node.position[1]), CARD);
        if !rect.intersects(card.expand(PORT)) {
            continue;
        }
        let selected = state.selected == Some(node.id);
        let response = ui.interact(
            card.intersect(rect),
            ui.id().with(("story node", node.id)),
            egui::Sense::click_and_drag(),
        );
        if response.clicked() {
            state.selected = Some(node.id);
        }
        if response.dragged() {
            node.position[0] += response.drag_delta().x;
            node.position[1] += response.drag_delta().y;
            changed = true;
        }
        let fill = if selected {
            Color32::from_rgb(24, 40, 30)
        } else {
            Color32::from_rgb(20, 20, 24)
        };
        paint.rect(
            card,
            8.,
            fill,
            Stroke::new(1.2_f32, if selected { GREEN } else { LINE }),
            StrokeKind::Inside,
        );
        paint.text(
            card.left_top() + vec2(10., 12.),
            Align2::LEFT_TOP,
            &node.name,
            FontId::proportional(12.5),
            TEXT,
        );
        let actor = node
            .actor
            .and_then(|id| meta.entries.iter().find(|entry| entry.id == id))
            .map(|entry| project::plain(&entry.name))
            .unwrap_or_else(|| "未绑定生物".into());
        paint.text(
            card.left_top() + vec2(10., 30.),
            Align2::LEFT_TOP,
            actor,
            FontId::proportional(10.5),
            MUTED,
        );
        let mut count = 0;
        let options: Vec<(Uuid, String)> = node
            .fields
            .iter()
            .filter(|field| field.kind == FieldKind::Option)
            .map(|field| (field.id, field.text.clone()))
            .collect();
        for (index, (field_id, label)) in options.iter().enumerate() {
            let y = card.top() + 44. + index as f32 * 18.;
            let port = Rect::from_center_size(pos2(card.right(), y), vec2(PORT * 2., PORT * 2.));
            paint.circle_filled(port.center(), PORT - 1., Color32::from_rgb(200, 170, 90));
            paint.text(
                pos2(card.right() - 14., y),
                Align2::RIGHT_CENTER,
                clip_chars(label, 10),
                FontId::proportional(9.5),
                Color32::from_rgb(200, 170, 90),
            );
            out_ports.push((node.id, Some(*field_id), port));
            count += 1;
            let _ = count;
        }
        // 端口
        let in_port = Rect::from_center_size(card.left_center(), vec2(PORT * 2., PORT * 2.));
        let out_port = Rect::from_center_size(card.right_center(), vec2(PORT * 2., PORT * 2.));
        paint.circle_filled(in_port.center(), PORT - 1., Color32::from_rgb(90, 160, 220));
        paint.circle_filled(
            out_port.center(),
            PORT - 1.,
            Color32::from_rgb(120, 200, 140),
        );
        if let Some(pointer) = pointer {
            if rect.contains(pointer) && in_port.contains(pointer) {
                hovered_port = Some((node.id, None));
            }
        }
        // 主 out 拖动开始
        if response.drag_started() && pointer.is_some_and(|p| out_port.contains(p)) {
            state.link_from = Some((node.id, None));
        }
    }

    // 拖动中画一条虚线到鼠标。
    if let (Some((node, option)), Some(pointer)) = (state.link_from, pointer) {
        if let Some((_, _, port)) = out_ports
            .iter()
            .find(|(id, field, _)| *id == node && *field == option)
        {
            paint.line_segment(
                [port.center(), pointer],
                Stroke::new(1.4_f32, Color32::from_rgb(120, 200, 140)),
            );
        }
    }
    // 松开鼠标：连到指针下的 in 端口。
    if ui.input(|input| input.pointer.any_released()) {
        if let Some((node, option)) = state.link_from.take() {
            if let Some((target, _, _)) = cards.iter().find(|(_, _, port)| {
                pointer.is_some_and(|p| rect.contains(p) && port.expand(6.).contains(p))
            }) {
                if *target != node {
                    changed |= connect(meta, node, option, *target);
                }
            }
        }
    }
    if let Some((node, option)) = state.link_from {
        let _ = (node, option);
    }
    let _ = hovered_port;
    let _ = names;
    changed
}

/// 把某个节点（或选项）的 out 连到目标内容；目标已经有别的来源时覆盖。
fn connect(meta: &mut Meta, node: Uuid, option: Option<Uuid>, target: Uuid) -> bool {
    let Some(entry) = meta.stories.iter_mut().find(|entry| entry.id == node) else {
        return false;
    };
    match option {
        Some(field) => {
            if let Some(field) = find_field_mut(&mut entry.fields, field) {
                field.out = Some(target);
                return true;
            }
            false
        }
        None => {
            entry.next = Some(target);
            true
        }
    }
}

fn find_field_mut(fields: &mut [StoryField], id: Uuid) -> Option<&mut StoryField> {
    for field in fields {
        if field.id == id {
            return Some(field);
        }
        if let Some(found) = find_field_mut(&mut field.children, id) {
            return Some(found);
        }
    }
    None
}

fn inspector(ui: &mut Ui, meta: &mut Meta, state: &mut StoryState, width: f32) -> bool {
    let mut changed = false;
    let height = ui.available_height();
    ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        heading(ui, "内容设置", 16.);
        let legacy_dialogues: Vec<_> = std::iter::once((None, "无".to_owned()))
            .chain(meta.dialogues().map(|entry| {
                (
                    Some(entry.id),
                    project::plain(project::file_label(&entry.path)),
                )
            }))
            .collect();
        let Some(id) = state.selected else {
            if let Some(actor) = state.actor_without_node.and_then(|id| meta.entry_mut(id)) {
                ui.label(RichText::new(project::plain(&actor.name)).strong());
                changed |= trigger_settings(ui, &mut actor.creature, &legacy_dialogues);
                ui.add_space(6.);
                if actor.creature.dialogue.is_none() {
                    ui.label(
                        RichText::new("用左侧「新建内容」为这个生物添加剧情。")
                            .size(11.5)
                            .color(MUTED),
                    );
                }
                return;
            }
            ui.label(
                RichText::new("在左边选一个内容，或新建一个。")
                    .size(11.5)
                    .color(MUTED),
            );
            return;
        };
        let Some(index) = meta.stories.iter().position(|node| node.id == id) else {
            state.selected = None;
            return;
        };
        let actors: Vec<(Option<Uuid>, String)> = std::iter::once((None, "不绑定生物".to_owned()))
            .chain(
                meta.entries
                    .iter()
                    .filter(|entry| entry.kind == Kind::Creature)
                    .map(|entry| (Some(entry.id), project::plain(&entry.name))),
            )
            .collect();
        let nodes: Vec<(Option<Uuid>, String)> = std::iter::once((None, "（无后续）".to_owned()))
            .chain(
                meta.stories
                    .iter()
                    .filter(|node| node.id != id)
                    .map(|node| (Some(node.id), node.name.clone())),
            )
            .collect();
        let presets: Vec<_> = meta
            .animation_presets()
            .map(|(entry, preset)| (Some(preset.id), format!("{} › {}", entry.name, preset.name)))
            .collect();
        let node = &mut meta.stories[index];
        egui::ScrollArea::vertical()
            .id_salt("story inspector")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("名称").size(12.).color(MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut node.name).desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.add_space(6.);
                ui.label(RichText::new("触发生物").size(12.).color(MUTED));
                if combo(ui, "actor", &actors, &mut node.actor) {
                    changed = true;
                }
                if let Some(actor) = node.actor.and_then(|id| {
                    meta.entries
                        .iter_mut()
                        .find(|entry| entry.id == id && entry.kind == Kind::Creature)
                }) {
                    changed |= trigger_settings(ui, &mut actor.creature, &legacy_dialogues);
                }
                ui.add_space(6.);
                ui.label(RichText::new("前提条件").size(12.).color(MUTED));
                changed |= condition_row(ui, &mut node.condition);
                ui.add_space(6.);
                ui.label(RichText::new("剧情内容").size(12.).color(MUTED));
                changed |= choice_display(ui, &mut node.choice_display);
                changed |= fields_editor(
                    ui,
                    &mut node.fields,
                    &nodes,
                    &presets,
                    &mut state.open_preset,
                );
                ui.add_space(6.);
                ui.label(RichText::new("给予的物品").size(12.).color(MUTED));
                changed |= text_lines(ui, &mut node.items, "minecraft:bread 3");
                ui.add_space(6.);
                ui.label(RichText::new("触发的命令").size(12.).color(MUTED));
                changed |= text_lines(ui, &mut node.commands, "say hello");
                ui.add_space(6.);
                ui.label(RichText::new("后续任务").size(12.).color(MUTED));
                let mut goal_on = node.goal.is_some();
                if ui.checkbox(&mut goal_on, "完成后自动提示").changed() {
                    node.goal = goal_on.then(StoryGoal::default);
                    changed = true;
                }
                if let Some(goal) = &mut node.goal {
                    changed |= goal_editor(ui, goal);
                }
                ui.add_space(6.);
                ui.label(RichText::new("主 out（结束后解锁）").size(12.).color(MUTED));
                if combo(ui, "next", &nodes, &mut node.next) {
                    changed = true;
                }
            });
    });
    changed
}

fn trigger_settings(
    ui: &mut Ui,
    config: &mut project::CreatureConfig,
    legacy_dialogues: &[(Option<Uuid>, String)],
) -> bool {
    let current = config.story_trigger();
    let mut trigger = current;
    ui.label(RichText::new("触发方式").size(12.).color(MUTED));
    ui.horizontal(|ui| {
        ui.radio_value(&mut trigger, StoryTrigger::Approach, "靠近触发");
        ui.radio_value(&mut trigger, StoryTrigger::Interact, "右键触发");
    });
    let mut changed = trigger != current;
    if changed {
        config.set_story_trigger(trigger);
    }
    if trigger == StoryTrigger::Approach {
        changed |= ui
            .add(
                egui::DragValue::new(&mut config.radius)
                    .range(1.0..=64.0)
                    .prefix("触发半径 ")
                    .suffix(" 格"),
            )
            .changed();
    }
    if legacy_dialogues.len() > 1 {
        ui.label(RichText::new("旧版对话文件").size(12.).color(MUTED));
        changed |= combo(
            ui,
            "actor legacy dialogue",
            legacy_dialogues,
            &mut config.dialogue,
        );
    }
    changed
}

fn goal_editor(ui: &mut Ui, goal: &mut StoryGoal) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        for kind in GoalKind::ALL {
            let active = goal.kind == kind;
            if ui
                .selectable_label(active, RichText::new(kind.label()).size(11.))
                .on_hover_text(kind.hint())
                .clicked()
                && !active
            {
                goal.kind = kind;
                changed = true;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("目标").size(11.).color(MUTED));
        if ui
            .add(egui::TextEdit::singleline(&mut goal.target).desired_width(150.))
            .changed()
        {
            changed = true;
        }
        ui.label(RichText::new("数量").size(11.).color(MUTED));
        if ui
            .add(egui::DragValue::new(&mut goal.count).range(0..=9999))
            .changed()
        {
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("提示").size(11.).color(MUTED));
        if ui
            .add(egui::TextEdit::singleline(&mut goal.message).desired_width(190.))
            .changed()
        {
            changed = true;
        }
    });
    changed
}

fn condition_row(ui: &mut Ui, condition: &mut project::Condition) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("物品").size(11.).color(MUTED));
        if ui
            .add(egui::TextEdit::singleline(&mut condition.item).desired_width(120.))
            .changed()
        {
            changed = true;
        }
        ui.label(RichText::new("变量").size(11.).color(MUTED));
        if ui
            .add(egui::TextEdit::singleline(&mut condition.variable).desired_width(90.))
            .changed()
        {
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        let mut compare = condition.compare;
        egui::ComboBox::from_id_salt("story compare")
            .selected_text(compare.label())
            .show_ui(ui, |ui| {
                for value in project::Compare::ALL {
                    if ui
                        .selectable_label(compare == value, value.label())
                        .clicked()
                    {
                        compare = value;
                    }
                }
            });
        if compare != condition.compare {
            condition.compare = compare;
            changed = true;
        }
        if ui
            .add(egui::DragValue::new(&mut condition.value).range(-9999..=9999))
            .changed()
        {
            changed = true;
        }
    });
    changed
}

fn text_lines(ui: &mut Ui, values: &mut Vec<String>, hint: &str) -> bool {
    let mut changed = false;
    let mut remove = None;
    for (index, value) in values.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .desired_width(200.),
                )
                .changed()
            {
                changed = true;
            }
            if ui.small_button("×").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        values.remove(index);
        changed = true;
    }
    if ui.small_button("+ 添加").clicked() {
        values.push(String::new());
        changed = true;
    }
    changed
}

/// 卡片里的选项数量上限。
const STORY_OPTION_LIMIT: usize = 20;

fn fields_editor(
    ui: &mut Ui,
    fields: &mut Vec<StoryField>,
    nodes: &[(Option<Uuid>, String)],
    presets: &[(Option<Uuid>, String)],
    open_preset: &mut Option<Uuid>,
) -> bool {
    card(ui, fields, nodes, presets, open_preset)
}

pub(super) fn choice_display(ui: &mut Ui, display: &mut project::ChoiceDisplay) -> bool {
    use project::ChoiceDisplay::{ActionBar, Chat};
    let before = *display;
    ui.horizontal_wrapped(|ui| {
        ui.label("选项显示");
        ui.radio_value(display, Chat, "聊天栏");
        ui.radio_value(display, ActionBar, "屏幕下方");
    });
    before != *display
}

pub(super) fn annotated_text(
    ui: &mut Ui,
    text: &mut String,
    annotations: &mut Vec<project::StoryAnnotation>,
    edit: impl FnOnce(&mut Ui, &mut String) -> egui::text_edit::TextEditOutput,
) -> bool {
    let before = text.clone();
    let output = edit(ui, text);
    let mut changed = output.response.changed();
    let key = output.response.id.with("annotation selection");
    if changed {
        adjust_annotations(&before, text, annotations);
    }
    if output.response.has_focus() || changed {
        let selected = output
            .cursor_range
            .map(|range| range.as_sorted_char_range())
            .filter(|range| !range.is_empty());
        ui.ctx().data_mut(|data| data.insert_temp(key, selected));
    }
    let selection = ui
        .ctx()
        .data_mut(|data| data.get_temp::<Option<std::ops::Range<usize>>>(key))
        .flatten();
    let selection = selection.filter(|range| range.end <= text.chars().count());
    let overlaps = selection.as_ref().is_some_and(|range| {
        annotations
            .iter()
            .any(|note| note.start < range.end && range.start < note.end)
    });
    let hint = if overlaps {
        "所选范围已有注释，请编辑现有注释"
    } else {
        "先选中一段文字，再添加悬停注释"
    };
    if ui
        .add_enabled(
            selection.is_some() && !overlaps,
            egui::Button::new("+ 注释").small(),
        )
        .on_disabled_hover_text(hint)
        .on_hover_text(hint)
        .clicked()
    {
        if let Some(range) = selection {
            annotations.push(project::StoryAnnotation {
                start: range.start,
                end: range.end,
                note: String::new(),
            });
            changed = true;
        }
    }
    changed
}

pub(super) fn annotation_notes(
    ui: &mut Ui,
    text: &str,
    annotations: &mut Vec<project::StoryAnnotation>,
) -> bool {
    if annotations.is_empty() {
        return false;
    }
    let mut changed = false;
    let mut remove = None;
    for (index, note) in annotations.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let fragment: String = text
                .chars()
                .skip(note.start)
                .take(note.end.saturating_sub(note.start))
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(fragment).size(11.).underline().color(GREEN))
                    .on_hover_text(&note.note);
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut note.note)
                            .hint_text("鼠标悬停时显示")
                            .desired_width(136.),
                    )
                    .changed();
                if ui.small_button("×").on_hover_text("删除注释").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        annotations.remove(index);
        changed = true;
    }
    changed
}

pub(super) fn adjust_annotations(
    before: &str,
    after: &str,
    annotations: &mut Vec<project::StoryAnnotation>,
) {
    if before == after || annotations.is_empty() {
        return;
    }
    let before: Vec<_> = before.chars().collect();
    let after: Vec<_> = after.chars().collect();
    let start = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_end = before.len() - tail;
    let new_end = after.len() - tail;
    annotations.retain_mut(|note| {
        if note.end <= start {
            return true;
        }
        if note.start >= old_end {
            note.start = new_end + (note.start - old_end);
            note.end = new_end + (note.end - old_end);
            return true;
        }
        if note.start < start && old_end < note.end {
            note.end = new_end + (note.end - old_end);
            return true;
        }
        false
    });
}

/// 一个剧情小卡片：多个文本内容 + 若干选项。
/// 选项的显示设置放在选项卡片上方，选择后对应的后续剧情放在下方缩进的新卡片里。
fn card(
    ui: &mut Ui,
    fields: &mut Vec<StoryField>,
    nodes: &[(Option<Uuid>, String)],
    presets: &[(Option<Uuid>, String)],
    open_preset: &mut Option<Uuid>,
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(Color32::from_rgb(20, 20, 25))
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(6.0)
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut remove_field: Option<usize> = None;
            let mut remove_text_command: Vec<(usize, usize)> = Vec::new();
            let mut remove_option_command: Vec<(usize, usize)> = Vec::new();
            let mut add_text = false;
            let mut add_option = false;
            // 文本行在前：一张卡片里可以有多段文本。
            for (index, field) in fields.iter_mut().enumerate() {
                if field.kind != FieldKind::Text {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    changed |=
                        annotated_text(ui, &mut field.text, &mut field.annotations, |ui, text| {
                            egui::TextEdit::singleline(text)
                                .id_salt(field.id)
                                .desired_width(108.)
                                .show(ui)
                        });
                    if ui
                        .add(egui::Button::new(RichText::new("B").strong()).selected(field.bold))
                        .on_hover_text("粗体")
                        .clicked()
                    {
                        field.bold = !field.bold;
                        changed = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("U").underline())
                                .selected(field.underline),
                        )
                        .on_hover_text("下划线")
                        .clicked()
                    {
                        field.underline = !field.underline;
                        changed = true;
                    }
                    let mut color = field.color.clone();
                    egui::ComboBox::from_id_salt(("field color", field.id))
                        .width(46.)
                        .selected_text(color_label(&color))
                        .show_ui(ui, |ui| {
                            for (label, value) in COLOR_OPTIONS {
                                if ui.selectable_label(color == value, label).clicked() {
                                    color = value.to_owned();
                                }
                            }
                        });
                    if color != field.color {
                        field.color = color;
                        changed = true;
                    }
                    if ui
                        .add(
                            egui::DragValue::new(&mut field.spacing)
                                .range(0.0..=40.0)
                                .speed(0.5),
                        )
                        .on_hover_text("和下一行的间隔")
                        .changed()
                    {
                        changed = true;
                    }
                    ui.menu_button("+", |ui| {
                        if ui.button("执行命令").clicked() {
                            field.commands.push(String::new());
                            changed = true;
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(!presets.is_empty(), egui::Button::new("播放动作预设"))
                            .clicked()
                        {
                            field.actions.push(project::StoryAnimation {
                                preset: presets[0].0,
                                wait: false,
                            });
                            changed = true;
                            ui.close_menu();
                        }
                    });
                    if ui.small_button("×").on_hover_text("删除这段文字").clicked() {
                        remove_field = Some(index);
                    }
                });
                ui.push_id(field.id, |ui| {
                    changed |= annotation_notes(ui, &field.text, &mut field.annotations);
                });
                for (command_index, command) in field.commands.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_space(6.);
                        if ui
                            .add(
                                egui::TextEdit::singleline(command)
                                    .hint_text("显示时执行的命令")
                                    .desired_width(214.),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.small_button("×").on_hover_text("删除这条命令").clicked() {
                            remove_text_command.push((index, command_index));
                        }
                    });
                }
                let mut remove = None;
                for (action_index, action) in field.actions.iter_mut().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        changed |= combo(
                            ui,
                            ("story animation", field.id, action_index),
                            presets,
                            &mut action.preset,
                        );
                        changed |= ui.checkbox(&mut action.wait, "完成后再继续聊天").changed();
                        if let Some(id) = action.preset {
                            if ui.small_button("打开动画").clicked() {
                                *open_preset = Some(id);
                            }
                        }
                        if ui.small_button("×").clicked() {
                            remove = Some(action_index);
                        }
                    });
                }
                if let Some(action_index) = remove {
                    field.actions.remove(action_index);
                    changed = true;
                }
            }
            // 选项：设置在上面，选择后的剧情在下面缩进的卡片里。
            for (index, field) in fields.iter_mut().enumerate() {
                if field.kind != FieldKind::Option {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("选项").size(10.5).color(MUTED));
                    if ui
                        .add(egui::TextEdit::singleline(&mut field.text).desired_width(88.))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::Button::new(RichText::new("B").strong()).selected(field.bold))
                        .on_hover_text("粗体")
                        .clicked()
                    {
                        field.bold = !field.bold;
                        changed = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("U").underline())
                                .selected(field.underline),
                        )
                        .on_hover_text("下划线")
                        .clicked()
                    {
                        field.underline = !field.underline;
                        changed = true;
                    }
                    let mut color = field.color.clone();
                    egui::ComboBox::from_id_salt(("option color", field.id))
                        .width(46.)
                        .selected_text(color_label(&color))
                        .show_ui(ui, |ui| {
                            for (label, value) in COLOR_OPTIONS {
                                if ui.selectable_label(color == value, label).clicked() {
                                    color = value.to_owned();
                                }
                            }
                        });
                    if color != field.color {
                        field.color = color;
                        changed = true;
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text("删除这个选项及其剧情")
                        .clicked()
                    {
                        remove_field = Some(index);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(6.);
                    ui.label(RichText::new("out").size(10.).color(MUTED));
                    if combo(ui, ("option out", field.id), nodes, &mut field.out) {
                        changed = true;
                    }
                    if ui
                        .small_button("+ 命令")
                        .on_hover_text("添加选中这个选项后执行的命令")
                        .clicked()
                    {
                        field.option_commands.push(String::new());
                        changed = true;
                    }
                });
                for (command_index, command) in field.option_commands.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_space(6.);
                        if ui
                            .add(
                                egui::TextEdit::singleline(command)
                                    .hint_text("选择后执行的命令")
                                    .desired_width(214.),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.small_button("×").on_hover_text("删除这条命令").clicked() {
                            remove_option_command.push((index, command_index));
                        }
                    });
                }
                // 选择这个选项后对应的剧情：缩进的新卡片。
                let child_width = (ui.available_width() - 20.).max(120.);
                ui.horizontal(|ui| {
                    ui.add_space(20.);
                    ui.allocate_ui_with_layout(
                        vec2(child_width, 0.),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            changed |= card(ui, &mut field.children, nodes, presets, open_preset);
                        },
                    );
                });
            }
            ui.horizontal(|ui| {
                if ui
                    .small_button("+ 文字")
                    .on_hover_text("在这张卡片里再加一段文字")
                    .clicked()
                {
                    add_text = true;
                }
                let options = fields
                    .iter()
                    .filter(|field| field.kind == FieldKind::Option)
                    .count();
                if options < STORY_OPTION_LIMIT {
                    if ui
                        .small_button("+ 选项")
                        .on_hover_text("游戏中用滚轮切换选项，按潜行确认。每组选项只能选一次。")
                        .clicked()
                    {
                        add_option = true;
                    }
                } else {
                    ui.label(
                        RichText::new(format!("选项已达上限 {STORY_OPTION_LIMIT} 个"))
                            .size(10.)
                            .color(MUTED),
                    );
                }
            });
            // 先删命令，再删字段；索引都按当前顺序。
            remove_text_command.sort_unstable();
            for (field_index, command_index) in remove_text_command.into_iter().rev() {
                if let Some(field) = fields.get_mut(field_index) {
                    if field.kind == FieldKind::Text {
                        field.commands.remove(command_index);
                    }
                }
                changed = true;
            }
            remove_option_command.sort_unstable();
            for (field_index, command_index) in remove_option_command.into_iter().rev() {
                if let Some(field) = fields.get_mut(field_index) {
                    if field.kind == FieldKind::Option {
                        field.option_commands.remove(command_index);
                    }
                }
                changed = true;
            }
            if let Some(index) = remove_field {
                if index < fields.len() {
                    fields.remove(index);
                }
                changed = true;
            }
            if add_text {
                fields.push(StoryField::default());
                changed = true;
            }
            if add_option {
                let number = fields
                    .iter()
                    .filter(|field| field.kind == FieldKind::Option)
                    .count()
                    + 1;
                let mut field = StoryField::default();
                field.kind = FieldKind::Option;
                field.text = format!("选项{number}");
                fields.push(field);
                changed = true;
            }
        });
    changed
}

const COLOR_OPTIONS: [(&str, &str); 8] = [
    ("默认色", ""),
    ("红色", "red"),
    ("黄色", "yellow"),
    ("绿色", "green"),
    ("金色", "gold"),
    ("白色", "white"),
    ("灰色", "gray"),
    ("青色", "aqua"),
];

fn color_label(color: &str) -> String {
    COLOR_OPTIONS
        .iter()
        .find(|(_, value)| *value == color)
        .map(|(label, _)| (*label).to_owned())
        .unwrap_or_else(|| color.to_owned())
}

fn combo(
    ui: &mut Ui,
    salt: impl std::hash::Hash,
    values: &[(Option<Uuid>, String)],
    selected: &mut Option<Uuid>,
) -> bool {
    let mut changed = false;
    let current = values
        .iter()
        .find(|(id, _)| id == selected)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| "（无）".into());
    egui::ComboBox::from_id_salt(salt)
        .selected_text(current)
        .width(150.)
        .show_ui(ui, |ui| {
            for (id, name) in values {
                if ui.selectable_label(selected == id, name).clicked() {
                    *selected = *id;
                    changed = true;
                }
            }
        });
    changed
}

fn clip_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    text.chars().take(limit).collect::<String>() + "…"
}
