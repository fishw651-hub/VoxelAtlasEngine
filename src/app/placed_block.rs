use super::{actions::field, *};
use crate::project::{Face, PlacedBlock, PlacedBlockRules};
use std::collections::BTreeMap;

pub(super) fn inspector(ui: &mut Ui, editor: &mut Editor, atlas: &Atlas, position: Pos) {
    let mut state = editor.doc.world.block(position).to_owned();
    if minecraft::is_air(&state) {
        editor.block_selection = None;
        return;
    }
    let index = editor
        .doc
        .meta
        .placed_blocks
        .iter()
        .position(|block| block.position == position);
    let mut rules = index.map_or_else(PlacedBlockRules::default, |i| {
        editor.doc.meta.placed_blocks[i].rules.clone()
    });
    let project_index = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .and_then(|binding| binding.preset)
        .and_then(|id| editor.doc.meta.entry_index(id))
        .filter(|index| editor.doc.meta.entries[*index].kind == Kind::Block);
    let project = project_index.map(|index| &editor.doc.meta.entries[index]);
    let name = project.map_or_else(
        || atlas.block_name(&state),
        |entry| project::plain(&entry.name),
    );
    let description = project
        .map(|entry| entry.block.description.trim().to_owned())
        .unwrap_or_default();
    let thumbnail = project.map_or_else(
        || atlas.block_thumbnail(ui.ctx(), &state),
        |entry| super::block_preview::project_thumbnail(ui.ctx(), atlas, entry),
    );
    heading(ui, &name, 17.);
    let [x, y, z] = position;
    ui.label(
        RichText::new(format!("{x}  {y}  {z}"))
            .color(MUTED)
            .monospace(),
    );

    ui.add_space(4.);
    ui.horizontal(|ui| {
        ui.add(egui::Image::new((thumbnail.id(), vec2(92., 92.))));
        ui.vertical(|ui| {
            ui.label(RichText::new("方块概览").size(13.).strong().color(TEXT));
            ui.label(
                RichText::new(format!("资源 ID · {}", minecraft::block_name(&state)))
                    .size(11.)
                    .color(MUTED),
            );
            if description.is_empty() {
                ui.label(RichText::new("没有填写项目描述").size(11.).color(MUTED));
            } else {
                ui.label(RichText::new(description).size(11.5).color(TEXT));
            }
            ui.label(
                RichText::new("模型与动画使用关联的方块项目；没有项目时可直接创建。")
                    .size(10.5)
                    .color(MUTED),
            );
        });
    });
    ui.add_space(3.);

    ui.label("方块资源 ID");
    let current_id = minecraft::block_name(&state).to_owned();
    let id = editor
        .block_identifier_draft
        .get_or_insert_with(|| current_id.clone());
    ui.add(field(id).desired_width(f32::INFINITY));
    let mut changed = false;
    if id.as_str() != current_id && ui.button("替换此处方块").clicked() {
        let candidate = id.trim();
        let candidate = if candidate.contains(':') {
            candidate.to_owned()
        } else {
            format!("minecraft:{candidate}")
        };
        if !super::valid_block(atlas, &candidate) {
            editor.status = ("请输入有效的 1.19.4 方块 ID".into(), true);
        } else if candidate.ends_with("_door") || current_id.ends_with("_door") {
            editor.status = ("整门需要用放置工具替换".into(), true);
        } else {
            state = minecraft::default_block_state(&candidate);
            editor.doc.world.set(position, &state);
            *id = candidate;
            changed = true;
        }
    }

    let block_id = minecraft::block_name(&state).to_owned();
    let vanilla = minecraft::vanilla_block(&block_id);
    let mut properties = vanilla.map_or_else(BTreeMap::new, |block| block.state.clone());
    if let Some((_, explicit)) = state.split_once('[') {
        properties.extend(
            explicit
                .trim_end_matches(']')
                .split(',')
                .filter_map(|item| {
                    item.split_once('=')
                        .map(|(key, value)| (key.to_owned(), value.to_owned()))
                }),
        );
    }
    let choices = atlas.block_properties(&block_id);
    let mut orientation_changed = false;
    for (key, label) in [("facing", "朝向"), ("axis", "轴向"), ("rotation", "旋转")] {
        let Some(value) = properties.get_mut(key) else {
            continue;
        };
        let mut values = choices.get(key).cloned().unwrap_or_default();
        if values.len() < 2 {
            values = match key {
                "rotation" => (0..16).map(|step| step.to_string()).collect(),
                "axis" if choices.get(key).is_none() => ["x", "y", "z"].map(str::to_owned).to_vec(),
                _ => values,
            };
        }
        if values.len() < 2 {
            continue;
        }
        egui::ComboBox::from_id_salt(("placed orientation", position, key))
            .selected_text(format!("{label} · {}", direction_label(value)))
            .show_ui(ui, |ui| {
                for choice in values {
                    if ui
                        .selectable_label(*value == choice, direction_label(&choice))
                        .clicked()
                    {
                        *value = choice;
                        orientation_changed = true;
                    }
                }
            });
    }
    if orientation_changed {
        state = format_state(&block_id, &properties);
        editor.doc.world.set(position, &state);
        if block_id.ends_with("_door") {
            let lower = properties.get("half").is_some_and(|half| half == "lower");
            let other = [x, if lower { y + 1 } else { y - 1 }, z];
            if minecraft::block_name(editor.doc.world.block(other)) == block_id {
                properties.insert("half".into(), if lower { "upper" } else { "lower" }.into());
                editor
                    .doc
                    .world
                    .set(other, &format_state(&block_id, &properties));
            }
        }
        changed = true;
    }

    ui.separator();
    let simulatable = project::can_simulate_block(&state);
    if !simulatable {
        ui.label(
            RichText::new("此方块使用原版硬度、挖掘和重力")
                .color(MUTED)
                .size(11.),
        );
    }
    ui.add_enabled_ui(simulatable, |ui| {
        let native_hardness = vanilla.map_or(1.5, |block| block.hardness.max(0.));
        let mut custom = rules.hardness.is_some();
        if ui.checkbox(&mut custom, "自定义硬度").changed() {
            rules.hardness = custom.then_some(native_hardness);
        }
        if let Some(hardness) = &mut rules.hardness {
            ui.add(
                egui::DragValue::new(hardness)
                    .prefix("硬度 ")
                    .range(0. ..=1000.)
                    .speed(0.1),
            );
            ui.label(
                RichText::new("自定义挖掘按有效点击次数结算")
                    .color(MUTED)
                    .size(11.),
            );
        } else {
            ui.label(format!("原版硬度 {native_hardness}"));
        }
        override_choice(
            ui,
            ("mining", position),
            "挖掘",
            "允许",
            "禁止",
            &mut rules.diggable,
        );
        override_choice(
            ui,
            ("gravity", position),
            "重力",
            "受重力影响",
            "固定",
            &mut rules.gravity,
        );
        if rules.diggable != Some(false) {
            ui.label("允许挖掘的物品 ID");
            ui.add(field(&mut rules.mining_items).hint_text("留空为不限，可用逗号分隔"));
        }
    });
    egui::ComboBox::from_id_salt(("redstone output", position))
        .selected_text(rules.redstone.map_or("红石输出 · 关闭".to_owned(), |face| {
            format!("红石输出 · {}", face.label())
        }))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut rules.redstone, None, "关闭");
            for face in Face::ALL {
                ui.selectable_value(&mut rules.redstone, Some(face), face.label());
            }
        });
    if rules.redstone.is_some() {
        ui.label(
            RichText::new("在指定的相邻空位生成红石块")
                .color(MUTED)
                .size(11.),
        );
    }
    if rules.gravity == Some(true) {
        ui.label(
            RichText::new("下落后的方块在新位置使用原版规则")
                .color(MUTED)
                .size(11.),
        );
    }
    if ui.button("恢复原版规则").clicked() {
        rules = PlacedBlockRules::default();
    }

    if let Some(index) = index {
        let previous = &editor.doc.meta.placed_blocks[index];
        changed |= previous.rules != rules || previous.state != state;
        if changed {
            if rules == PlacedBlockRules::default() {
                editor.doc.meta.placed_blocks.remove(index);
            } else {
                editor.doc.meta.placed_blocks[index].rules = rules;
                editor.doc.meta.placed_blocks[index].state = state.clone();
            }
        }
    } else if rules != PlacedBlockRules::default() {
        editor.doc.meta.placed_blocks.push(PlacedBlock {
            id: Uuid::new_v4(),
            position,
            state: state.clone(),
            rules,
        });
        changed = true;
    }
    editor.doc.dirty |= changed;
    ui.separator();
    ui.label(RichText::new("特殊设置").size(13.5).strong().color(TEXT));
    if decorations::is_sign(&state) {
        decorations::sign_section(ui, editor, position);
    } else {
        ui.label(
            RichText::new("此方块没有额外专属设置；可以继续在上方调整方块状态和方块规则。")
                .size(11.)
                .color(MUTED),
        );
    }
    ui.separator();
    ui.label(
        RichText::new("模型、动画与事件")
            .size(13.5)
            .strong()
            .color(TEXT),
    );
    let binding_id = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .map(|binding| binding.id);
    let linked_project = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .and_then(|binding| binding.preset)
        .and_then(|id| editor.doc.meta.entry_index(id))
        .filter(|index| editor.doc.meta.entries[*index].kind == Kind::Block);
    let mut open_model = false;
    let mut add_preset = false;
    if let Some(index) = linked_project {
        editor.doc.dirty |= super::animation::presets(
            ui,
            &mut editor.doc.meta.entries[index],
            &mut editor.open_animation,
        );
    } else if ui.button("＋ 动画预设").clicked() {
        add_preset = true;
    }
    if ui
        .button("打开模型工作室")
        .on_hover_text("编辑这个方块项目的模型和贴图")
        .clicked()
    {
        open_model = true;
    }
    let trigger_rows: Vec<(Uuid, Uuid, project::BlockEventKind)> = binding_id
        .into_iter()
        .flat_map(|binding| {
            editor
                .doc
                .meta
                .block_trigger_nodes(binding)
                .map(|(graph, node, kind, _)| (graph, node, kind))
                .collect::<Vec<_>>()
        })
        .collect();
    if trigger_rows.is_empty() {
        ui.label(RichText::new("还没有事件").size(11.).color(MUTED));
    }
    let mut jump = None;
    let mut remove_event = None;
    for (graph, node, kind) in &trigger_rows {
        ui.horizontal(|ui| {
            if ui
                .button(format!("● {}", kind.label_for(project::block_use(&state))))
                .clicked()
            {
                jump = Some((*graph, *node));
            }
            if ui.small_button("移除").clicked() {
                remove_event = Some((*graph, *node));
            }
        });
    }
    let usage = project::block_use(&state);
    let available = project::available_events(&state);
    let mut requested_event = None;
    ui.menu_button("+ 创建事件", |ui| {
        for kind in available {
            let exists = trigger_rows.iter().any(|(_, _, current)| *current == kind);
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
                    if let Some(binding) = binding_id {
                        jump = editor.doc.meta.block_event_exists(binding, kind);
                    }
                } else {
                    requested_event = Some(kind);
                }
                ui.close_menu();
            }
        }
    });
    if let Some((graph, node)) = remove_event {
        editor.doc.dirty |= editor.doc.meta.remove_block_trigger(graph, node);
    }
    if let Some(kind) = requested_event {
        let binding = editor.bind_block(position, None).id;
        if let Some((graph, node)) = editor.doc.meta.add_block_event(binding, kind) {
            editor.doc.dirty = true;
            jump = Some((graph, node));
        }
    }
    if let Some(target) = jump {
        editor.jump(
            ui.ctx(),
            navigation::Location::Map,
            navigation::Location::Logic(target.0, Some(target.1)),
        );
    }
    if open_model || add_preset {
        let project_id = ensure_block_project(editor, position, atlas);
        let entry = editor
            .doc
            .meta
            .entry_mut(project_id)
            .expect("已关联方块项目");
        if open_model {
            if !entry.model.enabled && entry.block.pixels.len() == 256 {
                entry.model.texture.clone_from(&entry.block.pixels);
            }
            entry.model.enabled = true;
            editor.model_window = Some(project_id);
        } else {
            let preset = super::animation::new_preset(entry);
            editor.open_animation = Some(super::animation::Target::Preset(project_id, preset));
        }
        editor.doc.dirty = true;
    }
}

fn ensure_block_project(editor: &mut Editor, position: Pos, atlas: &Atlas) -> Uuid {
    if let Some(id) = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .and_then(|binding| binding.preset)
        .filter(|id| {
            editor
                .doc
                .meta
                .entry(*id)
                .is_some_and(|entry| entry.kind == Kind::Block)
        })
    {
        return id;
    }
    let current = editor.doc.world.block(position).to_owned();
    let block_id = minecraft::block_name(&current).to_owned();
    let mut entry = Entry::new(Kind::Block, atlas.block_name(&current), block_id);
    if let Some((_, state)) = current.split_once('[') {
        for (name, value) in state
            .trim_end_matches(']')
            .split(',')
            .filter_map(|part| part.split_once('='))
        {
            entry.block.state.insert(name.to_owned(), value.to_owned());
        }
    }
    entry.path = super::unique_entry_path(&editor.doc.meta, &entry.path);
    let id = entry.id;
    editor.doc.meta.entries.push(entry);
    editor.bind_block(position, Some(id));
    id
}

fn format_state(id: &str, properties: &BTreeMap<String, String>) -> String {
    if properties.is_empty() {
        return id.into();
    }
    let entries: Vec<_> = properties
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    format!("{id}[{}]", entries.join(","))
}

fn direction_label(value: &str) -> &str {
    match value {
        "up" => "上",
        "down" => "下",
        "north" => "北",
        "south" => "南",
        "east" => "东",
        "west" => "西",
        _ => value,
    }
}

fn override_choice(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    title: &str,
    on: &str,
    off: &str,
    value: &mut Option<bool>,
) {
    let chosen = match value {
        Some(true) => on,
        Some(false) => off,
        None => "原版",
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(format!("{title} · {chosen}"))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "原版");
            ui.selectable_value(value, Some(true), on);
            ui.selectable_value(value, Some(false), off);
        });
}
