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
    let name = atlas.block_name(&state);
    heading(ui, &name, 17.);
    let [x, y, z] = position;
    ui.label(
        RichText::new(format!("{x}  {y}  {z}"))
            .color(MUTED)
            .monospace(),
    );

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
                editor.doc.meta.placed_blocks[index].state = state;
            }
        }
    } else if rules != PlacedBlockRules::default() {
        editor.doc.meta.placed_blocks.push(PlacedBlock {
            id: Uuid::new_v4(),
            position,
            state,
            rules,
        });
        changed = true;
    }
    editor.doc.dirty |= changed;
    ui.separator();
    let preset = editor
        .doc
        .meta
        .bindings
        .iter()
        .find(|binding| binding.position == position)
        .and_then(|binding| binding.preset)
        .and_then(|id| editor.doc.meta.entry_index(id))
        .filter(|index| editor.doc.meta.entries[*index].kind == Kind::Block);
    if let Some(index) = preset {
        editor.doc.dirty |= super::animation::presets(
            ui,
            &mut editor.doc.meta.entries[index],
            &mut editor.open_animation,
        );
    } else if ui.button("为此处方块新建动画预设").clicked() {
        let mut entry = Entry::new(
            Kind::Block,
            atlas.block_name(editor.doc.world.block(position)),
            block_id,
        );
        if let Some((_, state)) = editor.doc.world.block(position).split_once('[') {
            for (name, value) in state
                .trim_end_matches(']')
                .split(',')
                .filter_map(|part| part.split_once('='))
            {
                entry.block.state.insert(name.to_owned(), value.to_owned());
            }
        }
        entry.path = super::unique_entry_path(&editor.doc.meta, &entry.path);
        let preset_id = super::animation::new_preset(&mut entry);
        editor.bind_block(position, Some(entry.id));
        editor.open_animation = Some(super::animation::Target::Preset(entry.id, preset_id));
        editor.doc.meta.entries.push(entry);
        editor.doc.dirty = true;
    }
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
