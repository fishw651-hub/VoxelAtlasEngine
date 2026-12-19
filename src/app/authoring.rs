use super::actions::{actions_editor, code, code_preview, color_row, condition_editor, field};
use super::*;
use crate::project::{BlockEvent, BlockEventKind, CreatureKind, SkinConfig};

pub(super) fn inspector(
    ui: &mut Ui,
    editor: &mut Editor,
    atlas: &Atlas,
    _texture: &egui::TextureHandle,
    entities: &crate::terrain::EntityAtlas,
    entities_image: &egui::TextureHandle,
) {
    heading(ui, "操作栏", 19.);
    if let Some(position) = editor.binding_selection {
        binding_editor(ui, editor, atlas, position);
        return;
    }
    if let Some(position) = editor.block_selection {
        super::placed_block::inspector(ui, editor, atlas, position);
        return;
    }
    if let Some(id) = editor.selection {
        let Some(index) = editor.doc.meta.entry_index(id) else {
            editor.selection = None;
            return;
        };
        if let Some(target) = navigation::references(ui, &editor.doc.meta, id) {
            editor.jump(ui.ctx(), navigation::Location::Map, target);
            return;
        }
        match editor.doc.meta.entries[index].kind {
            Kind::Block => block_editor(ui, editor, atlas, index),
            Kind::Item => {
                let entry = &editor.doc.meta.entries[index];
                if entry
                    .item
                    .as_ref()
                    .is_some_and(|item| item.vanilla.is_some())
                {
                    super::item_editor::vanilla_panel(ui, editor, atlas, index);
                } else {
                    heading(ui, &entry.name, 17.);
                    if ui.button("打开物品编辑器").clicked() {
                        editor.item_window = Some(id);
                    }
                }
            }
            Kind::Creature => creature_editor(ui, editor, index, entities, entities_image),
            Kind::Dialogue => dialogue_editor(ui, editor, index),
            Kind::Region => region_editor(ui, editor, index),
            Kind::Script => script_editor(ui, editor, index),
            Kind::Text => text_editor(ui, editor, index),
            Kind::Animation => animation_panel(ui, editor, index),
        }
        return;
    }
    if let Some(id) = editor.decoration_selection {
        super::decorations::inspector(ui, editor, id);
        return;
    }
    heading(ui, "放置", 15.);
    ui.label(
        RichText::new(
            "在视口右侧的抽屉里选择方块或生物，分类、搜索都在那里；然后在视口里左键放置。",
        )
        .size(11.5)
        .color(MUTED),
    );
    ui.add_space(6.);
    ui.label(
        RichText::new("右键点击已放置的方块，可以添加点击、踏下、挖掘等事件。")
            .size(11.5)
            .color(MUTED),
    );
}

fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.).color(MUTED));
}

fn name_row(ui: &mut Ui, name: &mut String) -> bool {
    ui.label(RichText::new("名称").size(12.).color(MUTED));
    ui.add(field(name).desired_width(f32::INFINITY)).changed()
}

fn delete_button(ui: &mut Ui, label: &str) -> bool {
    ui.button(RichText::new(label).color(RED)).clicked()
}

/// 已放置方块的事件面板：事件按方块种类给出，动作会自动编译成命令。
fn binding_editor(ui: &mut Ui, editor: &mut Editor, atlas: &Atlas, position: Pos) {
    let block = editor.doc.world.block(position).to_owned();
    let usage = project::block_use(&block);
    let events = project::available_events(&block);
    heading(ui, &format!("{}事件", usage.label()), 17.);
    caption(
        ui,
        &format!(
            "{}  ·  {}  {}  {}",
            atlas.block_name(&block),
            position[0],
            position[1],
            position[2]
        ),
    );
    caption(
        ui,
        &format!(
            "这类方块支持：{}",
            events
                .iter()
                .map(|kind| kind.label_for(usage))
                .collect::<Vec<_>>()
                .join("、")
        ),
    );
    ui.label(
        RichText::new("按下 / 松开 / 挖掘由 tick 触发，动作会用最近的玩家当作 @s。")
            .size(10.)
            .color(MUTED),
    );
    let blocks: Vec<(Uuid, String)> = editor
        .doc
        .meta
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Block)
        .map(|entry| (entry.id, project::plain(project::file_label(&entry.path))))
        .collect();
    let mut changed = false;
    let mut unbind = false;
    let mut pending_add: Option<BlockEventKind> = None;
    let mut remove: Option<(Uuid, Uuid)> = None;
    let mut jump: Option<(Uuid, Uuid)> = None;
    let Some(trigger_binding) = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .map(|binding| binding.id)
    else {
        editor.binding_selection = None;
        return;
    };
    let trigger_rows: Vec<(Uuid, Uuid, BlockEventKind)> = editor
        .doc
        .meta
        .block_trigger_nodes(trigger_binding)
        .map(|(graph, node, kind, _)| (graph, node, kind))
        .collect();
    {
        let Some(binding) = editor
            .doc
            .meta
            .bindings
            .iter_mut()
            .find(|item| item.position == position)
        else {
            editor.binding_selection = None;
            return;
        };
        let binding_id = binding.id;
        let current = binding
            .preset
            .and_then(|id| blocks.iter().find(|(block_id, _)| *block_id == id))
            .map_or("未绑定", |(_, name)| name.as_str());
        ui.horizontal(|ui| {
            caption(ui, "方块文件");
            egui::ComboBox::from_id_salt(("binding preset", binding_id))
                .selected_text(current)
                .width(150.)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(binding.preset.is_none(), "无")
                        .clicked()
                    {
                        binding.preset = None;
                        changed = true;
                    }
                    for (id, name) in &blocks {
                        if ui
                            .selectable_label(binding.preset == Some(*id), name)
                            .clicked()
                        {
                            binding.preset = Some(*id);
                            changed = true;
                        }
                    }
                });
        });
        let triggers = &trigger_rows;
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.label(RichText::new("事件").size(14.).strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(
                    RichText::new("+ 添加事件").size(12.).color(GREEN),
                    |ui| {
                        for kind in &events {
                            let kind = *kind;
                            let exists = triggers.iter().any(|(_, _, current)| *current == kind);
                            if ui
                                .button(if exists {
                                    format!("{} · 定位", kind.label_for(usage))
                                } else {
                                    kind.label_for(usage).to_owned()
                                })
                                .on_hover_text(kind.hint_for(usage))
                                .clicked()
                            {
                                if exists {
                                    if let Some((graph, node)) =
                                        editor.doc.meta.block_event_exists(binding_id, kind)
                                    {
                                        jump = Some((graph, node));
                                    }
                                } else {
                                    pending_add = Some(kind);
                                }
                                ui.close_menu();
                            }
                        }
                    },
                );
            });
        });
        ui.label(
            RichText::new("事件保存在逻辑图中。添加后会打开对应逻辑图并定位到新节点。")
                .size(10.5)
                .color(MUTED),
        );
        if triggers.is_empty() {
            ui.label(
                RichText::new(format!(
                    "还没有事件。点“+ 添加事件”可以添加{}。",
                    usage.label()
                ))
                .size(11.)
                .color(MUTED),
            );
        }
        for (graph, node, kind) in triggers {
            Frame::new()
                .fill(INSET)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(6.)
                .inner_margin(Margin::symmetric(8, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("● {}", kind.label_for(usage)))
                                        .size(12.5)
                                        .strong()
                                        .color(GREEN),
                                )
                                .frame(false),
                            )
                            .on_hover_text("打开逻辑图并定位到这个事件")
                            .clicked()
                        {
                            jump = Some((*graph, *node));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("移除").size(11.).color(RED))
                                        .frame(false),
                                )
                                .clicked()
                            {
                                remove = Some((*graph, *node));
                            }
                        });
                    });
                    if events.contains(kind) {
                        ui.label(RichText::new(kind.hint_for(usage)).size(10.5).color(MUTED));
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "“{}”不适用于{}，建议移除。",
                                kind.label_for(usage),
                                usage.label()
                            ))
                            .size(10.5)
                            .color(RED),
                        );
                    }
                });
            ui.add_space(4.);
        }
        let needs_power = triggers
            .iter()
            .any(|(_, _, kind)| matches!(kind, BlockEventKind::Press | BlockEventKind::Release));
        if needs_power && !block.contains("powered=") {
            ui.label(
                RichText::new(
                    "这个方块没有 powered 状态，按下 / 松开事件不会触发；按钮和压力板才支持。",
                )
                .size(10.5)
                .color(RED),
            );
        }
        ui.label(
            RichText::new(format!(
                "保存后写入 bindings/{}/click.mcfunction 入口，由逻辑图执行对应指令。",
                binding_id.simple()
            ))
            .size(10.)
            .color(MUTED),
        );
        if ui
            .button(RichText::new("解除绑定").color(RED))
            .on_hover_text("删除这个方块上的所有事件")
            .clicked()
        {
            unbind = true;
        }
    }
    if let Some((graph, node)) = remove {
        editor.doc.meta.remove_block_trigger(graph, node);
        changed = true;
    }
    if let Some(kind) = pending_add {
        let binding = editor
            .doc
            .meta
            .bindings
            .iter()
            .find(|binding| binding.position == position)
            .map(|binding| binding.id);
        if let Some(binding) = binding {
            if let Some(target) = editor.doc.meta.add_block_event(binding, kind) {
                jump = Some(target);
                changed = true;
            }
        }
    }
    if let Some((graph, node)) = jump {
        editor.jump(
            ui.ctx(),
            navigation::Location::Map,
            navigation::Location::Logic(graph, Some(node)),
        );
    }
    if unbind {
        for (graph, node, _) in &trigger_rows {
            editor.doc.meta.remove_block_trigger(*graph, *node);
        }
        editor
            .doc
            .meta
            .bindings
            .retain(|item| item.position != position);
        editor.binding_selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn animation_panel(ui: &mut Ui, editor: &mut Editor, index: usize) {
    let id = editor.doc.meta.entries[index].id;
    heading(ui, "动画工作台", 16.);
    caption(ui, "把生物加入轨道，添加 K 帧、声音与命令。");
    if ui.button("打开 K 帧动画").clicked() {
        editor.open_animation = Some(super::animation::Target::File(id));
    }
}

fn block_editor(ui: &mut Ui, editor: &mut Editor, atlas: &Atlas, index: usize) {
    let graphs = super::logic_editor::graph_choices(&editor.doc.meta);
    let id = editor.doc.meta.entries[index].id;
    let mut changed = false;
    let remove;
    let mut open_model = false;
    {
        let entry = &mut editor.doc.meta.entries[index];
        heading(ui, "方块属性", 16.);
        changed |= name_row(ui, &mut entry.name);
        let thumbnail = super::block_preview::project_thumbnail(ui.ctx(), atlas, entry);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((thumbnail.id(), vec2(96., 96.))));
            ui.vertical(|ui| {
                ui.label(RichText::new("3D 方块预览").size(13.).strong().color(TEXT));
                ui.label(
                    RichText::new("模型工作室可继续编辑模型层级、六个面的贴图与三维形状。")
                        .size(10.5)
                        .color(MUTED),
                );
            });
        });
        ui.label(RichText::new("描述").size(12.).color(MUTED));
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut entry.block.description)
                    .desired_rows(2)
                    .hint_text("填写方块用途或说明，仅作为编辑器元数据保存")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        ui.label(RichText::new("原版资源 ID").size(12.).color(MUTED));
        let identifier_changed = ui
            .add(field(&mut entry.identifier).desired_width(f32::INFINITY))
            .changed();
        if identifier_changed {
            entry.block.state = minecraft::vanilla_block(&entry.identifier)
                .map_or_else(Default::default, |block| block.state.clone());
            changed = true;
        }
        if let Some(block) = minecraft::vanilla_block(&entry.identifier) {
            ui.label(
                RichText::new(format!(
                    "{}  ·  原版硬度 {}",
                    atlas.block_name(&entry.identifier),
                    block.hardness
                ))
                .color(MUTED)
                .size(11.5),
            );
        }
        ui.separator();
        ui.label(RichText::new("特殊设置").size(13.5).strong().color(TEXT));
        let properties = atlas.block_properties(&entry.identifier);
        if !properties.is_empty() {
            ui.add_space(4.);
            ui.label(RichText::new("方块状态").size(12.).strong().color(TEXT));
            for (property, choices) in properties {
                let current = entry
                    .block
                    .state
                    .get(&property)
                    .cloned()
                    .or_else(|| {
                        minecraft::vanilla_block(&entry.identifier)
                            .and_then(|block| block.state.get(&property).cloned())
                    })
                    .or_else(|| choices.first().cloned())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt(("blockstate", entry.id, &property))
                    .selected_text(format!("{property}  {current}"))
                    .show_ui(ui, |ui| {
                        for value in &choices {
                            if ui.selectable_label(current == *value, value).clicked() {
                                entry.block.state.insert(property.clone(), value.clone());
                                changed = true;
                            }
                        }
                    });
            }
        }
        ui.add_space(4.);
        changed |= ui
            .add(
                egui::DragValue::new(&mut entry.block.hardness)
                    .range(0.0..=36_000_000.0)
                    .prefix("项目硬度 "),
            )
            .changed();
        changed |= ui
            .checkbox(&mut entry.block.diggable, "允许挖掘（项目元数据）")
            .changed();
        changed |= ui
            .checkbox(&mut entry.block.gravity, "重力标记（项目元数据）")
            .changed();
        ui.label(
            RichText::new("碰撞盒范围以 0–1 立方体保存。原版数据包不修改物理。")
                .size(10.5)
                .color(MUTED),
        );
        for ((axis, min), max) in ["X", "Y", "Z"]
            .into_iter()
            .zip(&mut entry.block.collision_min)
            .zip(&mut entry.block.collision_max)
        {
            ui.horizontal(|ui| {
                ui.label(axis);
                changed |= ui
                    .add(egui::DragValue::new(min).range(0.0..=1.0).prefix("min "))
                    .changed();
                changed |= ui
                    .add(egui::DragValue::new(max).range(0.0..=1.0).prefix("max "))
                    .changed();
            });
        }
        ui.add_space(6.);
        ui.label(
            RichText::new("16 × 16 方块纹理")
                .size(13.)
                .strong()
                .color(TEXT),
        );
        ui.horizontal(|ui| {
            for color_index in 0..8 {
                let (rect, response) = ui.allocate_exact_size(vec2(22., 22.), egui::Sense::click());
                let colors = [
                    Color32::from_rgb(35, 39, 42),
                    Color32::from_rgb(105, 72, 52),
                    Color32::from_rgb(95, 157, 67),
                    Color32::from_rgb(56, 110, 190),
                    Color32::from_rgb(186, 62, 52),
                    Color32::from_rgb(218, 173, 64),
                    Color32::from_rgb(164, 112, 193),
                    Color32::from_rgb(234, 234, 216),
                ];
                ui.painter().rect(
                    rect,
                    3.,
                    colors[color_index],
                    Stroke::new(1_f32, LINE),
                    StrokeKind::Inside,
                );
                if response.clicked() {
                    editor.texture_color = colors[color_index];
                }
            }
            ui.color_edit_button_srgba(&mut editor.texture_color);
        });
        let (canvas, response) =
            ui.allocate_exact_size(vec2(208., 208.), egui::Sense::click_and_drag());
        if entry.block.pixels.len() != 256 {
            entry.block.pixels = vec![[120, 153, 82, 255]; 256];
        }
        if (response.clicked() || response.dragged())
            && response
                .interact_pointer_pos()
                .is_some_and(|point| canvas.contains(point))
        {
            let point = response.interact_pointer_pos().unwrap();
            let x = ((point.x - canvas.left()) / 13.).floor() as usize;
            let y = ((point.y - canvas.top()) / 13.).floor() as usize;
            if x < 16 && y < 16 {
                entry.block.pixels[y * 16 + x] = editor.texture_color.to_array();
                changed = true;
            }
        }
        for y in 0..16 {
            for x in 0..16 {
                let pixel = entry.block.pixels[y * 16 + x];
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        canvas.min + vec2(x as f32 * 13., y as f32 * 13.),
                        vec2(12.4, 12.4),
                    ),
                    0.,
                    Color32::from_rgba_unmultiplied(pixel[0], pixel[1], pixel[2], pixel[3]),
                );
            }
        }
        changed |= ui
            .checkbox(&mut entry.block.texture_enabled, "将绘制贴图作为资源包道具")
            .changed();
        ui.label(
            RichText::new(
                "新方块注册、物理和实体 AI 需要 mod；数据包可用原版载体及资源包展示贴图。",
            )
            .size(10.5)
            .color(MUTED),
        );
        ui.add_space(6.);
        changed |= super::logic_editor::behavior_picker(
            ui,
            &mut entry.behavior,
            &graphs,
            &mut editor.logic_window,
        );
        ui.separator();
        ui.label(
            RichText::new("模型、动画与事件")
                .size(13.5)
                .strong()
                .color(TEXT),
        );
        open_model = ui.button("打开模型工作室").clicked();
        changed |= super::animation::presets(ui, entry, &mut editor.open_animation);
        if ui
            .button("设为放置画笔")
            .on_hover_text("之后用放置工具点方块就会放这个方块项目")
            .clicked()
        {
            editor.brush = entry.identifier.clone();
            editor.brush_preset = Some(id);
            editor.tool = Tool::Place;
        }
        ui.label(
            RichText::new(
                "方块事件绑定在具体位置；请在地图中选中已放置的方块，在右侧的「创建事件」中添加。",
            )
            .size(10.5)
            .color(MUTED),
        );
        remove = delete_button(ui, "移除方块项目");
    }
    if open_model {
        let entry = &mut editor.doc.meta.entries[index];
        if !entry.model.enabled && entry.block.pixels.len() == 256 {
            entry.model.texture.clone_from(&entry.block.pixels);
        }
        entry.model.enabled = true;
        editor.model_window = Some(id);
        changed = true;
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn creature_editor(
    ui: &mut Ui,
    editor: &mut Editor,
    index: usize,
    entities: &crate::terrain::EntityAtlas,
    entities_image: &egui::TextureHandle,
) {
    let graphs = super::logic_editor::graph_choices(&editor.doc.meta);
    let entry_id = editor.doc.meta.entries[index].id;
    let mut changed = false;
    let remove;
    let open_story;
    let open_model;
    {
        let entry = &mut editor.doc.meta.entries[index];
        heading(ui, "生物", 17.);
        changed |= name_row(ui, &mut entry.name);
        ui.add_space(5.);
        caption(ui, entry.creature.kind.label());
        ui.add_space(6.);
        match entry.creature.kind {
            CreatureKind::Humanoid => changed |= humanoid_fields(ui, entry),
            CreatureKind::Animal => changed |= animal_fields(ui, entry, index),
        }
        changed |= look_at_player_fields(ui, &mut entry.creature);
        changed |= super::animation::presets(ui, entry, &mut editor.open_animation);
        open_model = ui.button("打开模型工作室").clicked();
        // 动物生物：直接显示从 1.19.4 客户端 JAR 读到的原版贴图。
        if entry.creature.kind == CreatureKind::Animal {
            match entities.tile(&entry.creature.model) {
                Some(uv) => {
                    ui.add_space(6.);
                    ui.label(RichText::new("1.19.4 原版贴图").size(10.5).color(MUTED));
                    let size = entities.size(&entry.creature.model).unwrap_or([64, 32]);
                    let width = ui.available_width().min(240.);
                    let height = (width * size[1] as f32 / size[0] as f32).max(16.);
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
                    ui.painter()
                        .image(entities_image.id(), rect, uv, Color32::WHITE);
                }
                None if entities.is_empty() => {
                    ui.add_space(6.);
                    ui.label(
                        RichText::new("没有找到 1.19.4 客户端 JAR，无法显示原版贴图")
                            .size(10.5)
                            .color(RED),
                    );
                }
                None => {}
            }
        }
        ui.add_space(8.);
        ui.label(RichText::new("生成点").size(13.).strong().color(TEXT));
        match entry.creature.spawn {
            Some([x, y, z]) => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{x}  {y}  {z}"))
                            .monospace()
                            .size(11.5)
                            .color(GREEN),
                    );
                    if ui.small_button("清除").clicked() {
                        entry.creature.spawn = None;
                        changed = true;
                    }
                });
            }
            None => {
                ui.label(
                    RichText::new("用左侧“放置生物”工具在视口中点方块，就能把 NPC 放到地图上。")
                        .size(11.)
                        .color(MUTED),
                );
            }
        }
        ui.add_space(8.);
        open_story = ui.button("剧情编辑器").clicked();
        ui.add_space(8.);
        changed |= super::logic_editor::behavior_picker(
            ui,
            &mut entry.behavior,
            &graphs,
            &mut editor.logic_window,
        );
        ui.add_space(6.);
        remove = delete_button(ui, "移除生物");
    }
    if open_story {
        editor.jump(
            ui.ctx(),
            navigation::Location::Map,
            navigation::Location::Story(None),
        );
        editor.story.focus_creature(&editor.doc.meta, entry_id);
        editor.open_story = true;
    }
    if open_model {
        let entry = &mut editor.doc.meta.entries[index];
        if !entry.model.enabled
            && entry.creature.kind == CreatureKind::Humanoid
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
        }
        entry.model.enabled = true;
        editor.model_window = Some(entry_id);
        changed = true;
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn humanoid_fields(ui: &mut Ui, entry: &mut Entry) -> bool {
    let mut changed = false;
    ui.label(RichText::new("玩家皮肤").size(13.).strong().color(TEXT));
    ui.horizontal(|ui| {
        for (name, label) in [("steve", "Steve"), ("alex", "Alex")] {
            let active = entry.creature.skin.preset == name;
            if ui.selectable_label(active, label).clicked() {
                entry.creature.skin = SkinConfig {
                    preset: name.into(),
                    slim: project::skin_is_slim(name),
                    pixels: project::default_skin(name),
                };
                changed = true;
            }
        }
        if ui.button("导入皮肤").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Minecraft 皮肤", &["png"])
                .set_title("选择 64 × 64 玩家皮肤")
                .pick_file()
            {
                let result = std::fs::read(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| project::skin_pixels_from_png(&bytes));
                match result {
                    Ok(pixels) => {
                        entry.creature.skin = SkinConfig {
                            preset: "custom".into(),
                            slim: entry.creature.skin.slim,
                            pixels,
                        };
                        changed = true;
                    }
                    Err(error) => {
                        editor_error(ui, &format!("无法读取皮肤：{error:#}"));
                    }
                }
            }
        }
    });
    ui.add_space(4.);
    ui.horizontal_top(|ui| {
        super::skin_preview(ui, &entry.creature.skin.pixels, 1.4);
        ui.add_space(8.);
        ui.vertical(|ui| {
            changed |= ui
                .checkbox(
                    &mut entry.creature.skin.slim,
                    RichText::new("纤细手臂（Alex 模型）").size(12.),
                )
                .changed();
            ui.label(
                RichText::new(format!(
                    "皮肤 {} × 64 像素",
                    entry.creature.skin.pixels.len()
                ))
                .size(10.5)
                .color(MUTED),
            );
            ui.label(
                RichText::new("人形用方块模型 + item_display 显示，皮肤写入 resources.zip。")
                    .size(10.5)
                    .color(MUTED),
            );
        });
    });
    ui.add_space(4.);
    changed |= ui
        .add(
            egui::DragValue::new(&mut entry.creature.health)
                .range(0.5..=1024.)
                .prefix("生命值 "),
        )
        .changed();
    changed
}

fn animal_fields(ui: &mut Ui, entry: &mut Entry, _index: usize) -> bool {
    let mut changed = false;
    ui.label(RichText::new("原版模型 / 实体 ID").size(12.).color(MUTED));
    changed |= ui
        .add(field(&mut entry.creature.model).desired_width(f32::INFINITY))
        .changed();
    ui.horizontal(|ui| {
        ui.menu_button("常用模板", |ui| {
            for (name, id) in [
                ("猪", "minecraft:pig"),
                ("牛", "minecraft:cow"),
                ("村民", "minecraft:villager"),
                ("僵尸", "minecraft:zombie"),
                ("狼", "minecraft:wolf"),
                ("猫", "minecraft:cat"),
                ("蜜蜂", "minecraft:bee"),
                ("铁傀儡", "minecraft:iron_golem"),
            ] {
                if ui
                    .selectable_label(entry.creature.model == id, name)
                    .clicked()
                {
                    entry.creature.model = id.into();
                    entry.identifier = id.into();
                    changed = true;
                }
            }
        });
        changed |= ui
            .add(
                egui::DragValue::new(&mut entry.creature.health)
                    .range(0.5..=1024.)
                    .prefix("生命值 "),
            )
            .changed();
    });
    egui::ComboBox::from_id_salt(("mobrole", entry.id))
        .selected_text(entry.creature.role.label())
        .show_ui(ui, |ui| {
            for role in [
                project::CreatureRole::Friendly,
                project::CreatureRole::Neutral,
                project::CreatureRole::Hostile,
            ] {
                if ui
                    .selectable_label(entry.creature.role == role, role.label())
                    .clicked()
                {
                    entry.creature.role = role;
                    changed = true;
                }
            }
        });
    changed |= ui
        .add(egui::Slider::new(&mut entry.creature.scale, 0.25..=3.).text("显示尺寸"))
        .changed();
    if entry.creature.kind == CreatureKind::Animal {
        changed |= ui
            .checkbox(&mut entry.creature.movable, "可以移动")
            .on_hover_text("关闭后导出成 NoAI，生物会站在原地不动")
            .changed();
        if entry.model.enabled {
            ui.label(RichText::new("寻路逻辑").size(12.).color(MUTED));
            egui::ComboBox::from_id_salt(("creature pathfinding", entry.id))
                .selected_text(
                    entry
                        .creature
                        .pathfinding
                        .map_or("尚未选择", project::CreaturePathfinding::label)
                        .to_owned(),
                )
                .show_ui(ui, |ui| {
                    for pathfinding in [
                        project::CreaturePathfinding::Villager,
                        project::CreaturePathfinding::Zombie,
                    ] {
                        if ui
                            .selectable_label(
                                entry.creature.pathfinding == Some(pathfinding),
                                pathfinding.label(),
                            )
                            .clicked()
                        {
                            entry.creature.pathfinding = Some(pathfinding);
                            changed = true;
                        }
                    }
                });
            ui.label(
                RichText::new(if entry.creature.movable {
                    "无模组时通过对应的原版生物实现寻路，会沿用该生物完整的 AI 行为；外观仍使用项目模型。"
                } else {
                    "已关闭“可以移动”，选择的寻路逻辑暂不生效。"
                })
                .size(10.5)
                .color(MUTED),
            );
        } else {
            ui.label(
                RichText::new("启用自定义模型后可以选择村民或僵尸寻路逻辑。")
                    .size(10.5)
                    .color(MUTED),
            );
        }
    } else {
        ui.label(
            RichText::new("人形生物用盔甲架显示，不会移动")
                .size(10.5)
                .color(MUTED),
        );
    }
    ui.add_space(4.);
    ui.label(
        RichText::new("动画方块部件仍可通过 K 帧轨道添加。模型几何体可在模型工作室中制作。")
            .size(10.5)
            .color(MUTED),
    );
    changed
}

fn look_at_player_fields(ui: &mut Ui, creature: &mut project::CreatureConfig) -> bool {
    let mut changed = ui
        .checkbox(&mut creature.look_at_player, "看向范围内最近的玩家")
        .changed();
    if creature.look_at_player {
        changed |= ui
            .add(
                egui::DragValue::new(&mut creature.look_distance)
                    .prefix("注视距离 ")
                    .suffix(" 格")
                    .range(1. ..=128.)
                    .speed(0.25),
            )
            .changed();
    }
    changed
}

fn dialogue_editor(ui: &mut Ui, editor: &mut Editor, index: usize) {
    let entry_id = editor.doc.meta.entries[index].id;
    let dialogues: Vec<(Uuid, String)> = editor
        .doc
        .meta
        .dialogues()
        .map(|entry| (entry.id, project::plain(project::file_label(&entry.path))))
        .collect();
    let mut changed = false;
    let mut open_story = false;
    let remove;
    let mut create_dialogue = false;
    {
        let entry = &mut editor.doc.meta.entries[index];
        heading(ui, "剧情节点", 17.);
        ui.label(
            RichText::new("说话人（留空使用文件名）")
                .size(12.)
                .color(MUTED),
        );
        changed |= ui
            .add(field(&mut entry.dialogue.speaker).desired_width(f32::INFINITY))
            .changed();
        ui.add_space(5.);
        changed |= super::story::choice_display(ui, &mut entry.dialogue.choice_display);
        ui.label(RichText::new("台词").size(13.).strong().color(TEXT));
        let mut remove_line = None;
        for (line_index, line) in entry.dialogue.lines.iter_mut().enumerate() {
            Frame::new()
                .fill(INSET)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(6.)
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("第 {} 句", line_index + 1))
                                .size(11.)
                                .color(MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("移除").clicked() {
                                remove_line = Some(line_index);
                            }
                        });
                    });
                    ui.push_id(line_index, |ui| {
                        changed |= super::story::annotated_text(
                            ui,
                            &mut line.text,
                            &mut line.annotations,
                            |ui, text| {
                                egui::TextEdit::multiline(text)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .background_color(Color32::from_rgb(10, 10, 12))
                                    .text_color(TEXT)
                                    .show(ui)
                            },
                        );
                        changed |=
                            super::story::annotation_notes(ui, &line.text, &mut line.annotations);
                    });
                    let before = (!line.annotations.is_empty()).then(|| line.text.clone());
                    if color_row(ui, &mut line.text) {
                        changed = true;
                        if let Some(before) = before {
                            super::story::adjust_annotations(
                                &before,
                                &line.text,
                                &mut line.annotations,
                            );
                        }
                    }
                    ui.label(
                        RichText::new(format!("{} 个选项", line.options.len()))
                            .size(10.5)
                            .color(MUTED),
                    );
                });
        }
        if let Some(line_index) = remove_line {
            entry.dialogue.lines.remove(line_index);
            changed = true;
        }
        if ui.button("+ 添加台词").clicked() {
            entry.dialogue.lines.push(project::DialogueLine::default());
            changed = true;
        }
        ui.add_space(6.);
        changed |= ui
            .checkbox(&mut entry.dialogue.once, "只触发一次")
            .changed();
        ui.label(RichText::new("重复触发时的提示").size(11.5).color(MUTED));
        changed |= ui
            .add(field(&mut entry.dialogue.repeat).desired_width(f32::INFINITY))
            .changed();
        ui.label(RichText::new("条件不满足时的提示").size(11.5).color(MUTED));
        changed |= ui
            .add(field(&mut entry.dialogue.locked).desired_width(f32::INFINITY))
            .changed();
        ui.add_space(6.);
        ui.label(RichText::new("触发条件").size(13.).strong().color(TEXT));
        changed |= condition_editor(ui, &mut entry.dialogue.condition, &dialogues);
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if ui.button("在剧情编辑器中编辑").clicked() {
                open_story = true;
            }
            if ui.button("新建剧情节点").clicked() {
                create_dialogue = true;
            }
        });
        ui.add_space(4.);
        let speaker = if entry.dialogue.speaker.trim().is_empty() {
            project::plain(project::file_label(&entry.path))
        } else {
            project::plain(&entry.dialogue.speaker)
        };
        if let Some(first) = entry.dialogue.lines.first() {
            caption(ui, "聊天栏预览");
            Frame::new()
                .fill(INSET)
                .corner_radius(5.)
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    styled_label(ui, &format!("<{speaker}> {}", first.text), 12.5, TEXT);
                });
        }
        remove = delete_button(ui, "移除剧情");
    }
    if open_story {
        editor.story.focus_dialogue(&editor.doc.meta, entry_id);
        editor.open_story = true;
    }
    if create_dialogue {
        let name = format!("剧情 {}", editor.doc.meta.dialogues().count() + 1);
        let mut dialogue = Entry::new(Kind::Dialogue, name.clone(), "");
        dialogue.path = super::unique_entry_path(
            &editor.doc.meta,
            &project::join_path(Kind::Dialogue.folder(), &project::sanitize_segment(&name)),
        );
        editor.doc.meta.entries.push(dialogue);
        let _ = entry_id;
        changed = true;
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn region_editor(ui: &mut Ui, editor: &mut Editor, index: usize) {
    let graphs = super::logic_editor::graph_choices(&editor.doc.meta);
    let mut changed = false;
    let remove;
    {
        let entry = &mut editor.doc.meta.entries[index];
        let id = entry.id;
        heading(ui, "区域", 17.);
        changed |= name_row(ui, &mut entry.name);
        ui.add_space(5.);
        ui.label(
            RichText::new("范围（用区域工具重新框选）")
                .size(12.)
                .strong()
                .color(TEXT),
        );
        for (axis, (min, max)) in ["X", "Y", "Z"]
            .into_iter()
            .zip(entry.region.min.iter_mut().zip(entry.region.max.iter_mut()))
        {
            ui.horizontal(|ui| {
                ui.label(axis);
                changed |= ui.add(egui::DragValue::new(min).prefix("min ")).changed();
                changed |= ui.add(egui::DragValue::new(max).prefix("max ")).changed();
            });
        }
        let size = entry.region.size();
        caption(ui, &format!("{} × {} × {} 方块", size[0], size[1], size[2]));
        ui.add_space(6.);
        ui.label(RichText::new("进入区域").size(13.).strong().color(GREEN));
        changed |= actions_editor(ui, &mut entry.region.enter, &graphs);
        code_preview(ui, &entry.region.enter);
        egui::CollapsingHeader::new(RichText::new("进入时的附加代码").size(11.).color(MUTED))
            .id_salt(("region enter", id))
            .show(ui, |ui| {
                changed |= code(ui, &mut entry.region.enter_script, 4);
            });
        ui.add_space(6.);
        ui.label(RichText::new("离开区域").size(13.).strong().color(RED));
        changed |= actions_editor(ui, &mut entry.region.exit, &graphs);
        code_preview(ui, &entry.region.exit);
        egui::CollapsingHeader::new(RichText::new("离开时的附加代码").size(11.).color(MUTED))
            .id_salt(("region exit", id))
            .show(ui, |ui| {
                changed |= code(ui, &mut entry.region.exit_script, 4);
            });
        ui.add_space(4.);
        remove = delete_button(ui, "移除区域");
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        editor.region_a = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn script_editor(ui: &mut Ui, editor: &mut Editor, index: usize) {
    let mut changed = false;
    let remove;
    {
        let entry = &mut editor.doc.meta.entries[index];
        heading(ui, "逻辑图", 16.);
        changed |= name_row(ui, &mut entry.name);
        ui.add_space(5.);
        if ui.button("打开可视化编辑器").clicked() {
            editor.logic_window = Some(entry.id);
        }
        remove = delete_button(ui, "移除逻辑图");
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn text_editor(ui: &mut Ui, editor: &mut Editor, index: usize) {
    let mut changed = false;
    let remove;
    {
        let entry = &mut editor.doc.meta.entries[index];
        heading(ui, "数据文件", 16.);
        changed |= name_row(ui, &mut entry.name);
        ui.label(RichText::new("数据包导出路径").size(12.).color(MUTED));
        changed |= ui
            .add(field(&mut entry.identifier).desired_width(f32::INFINITY))
            .changed();
        ui.label(
            RichText::new("相对 data/voxel_atlas/ 的路径，例如 functions/init.mcfunction 或 predicates/has_coin.json。内容会原样写入。")
                .size(10.5)
                .color(MUTED),
        );
        ui.add_space(4.);
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut entry.text)
                    .code_editor()
                    .desired_rows(16)
                    .desired_width(f32::INFINITY)
                    .background_color(Color32::from_rgb(10, 10, 12))
                    .text_color(TEXT),
            )
            .changed();
        remove = delete_button(ui, "移除数据文件");
    }
    if remove {
        let removed = editor.doc.meta.entries[index].id;
        editor.doc.meta.entries.remove(index);
        editor.doc.meta.forget(&[removed]);
        editor.selection = None;
        changed = true;
    }
    editor.doc.dirty |= changed;
}

fn editor_error(ui: &mut Ui, message: &str) {
    ui.label(RichText::new(message).size(10.5).color(RED));
}
