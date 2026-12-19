use super::*;
use crate::project::{Action, ActionKind, Compare, Condition};

const PALETTE: [(&str, Color32); 16] = [
    ("黑色", Color32::from_rgb(30, 30, 30)),
    ("深蓝", Color32::from_rgb(0, 0, 170)),
    ("深绿", Color32::from_rgb(0, 170, 0)),
    ("深青", Color32::from_rgb(0, 170, 170)),
    ("深红", Color32::from_rgb(170, 0, 0)),
    ("深紫", Color32::from_rgb(170, 0, 170)),
    ("金色", Color32::from_rgb(255, 170, 0)),
    ("灰色", Color32::from_rgb(170, 170, 170)),
    ("深灰", Color32::from_rgb(85, 85, 85)),
    ("蓝色", Color32::from_rgb(85, 85, 255)),
    ("绿色", Color32::from_rgb(85, 255, 85)),
    ("青色", Color32::from_rgb(85, 255, 255)),
    ("红色", Color32::from_rgb(255, 85, 85)),
    ("粉色", Color32::from_rgb(255, 85, 255)),
    ("黄色", Color32::from_rgb(255, 255, 85)),
    ("白色", Color32::from_rgb(255, 255, 255)),
];

pub(super) fn field(value: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .frame(true)
        .background_color(INSET)
        .text_color(TEXT)
        .margin(Margin::symmetric(7, 4))
}

fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(MUTED));
}

fn selector(ui: &mut Ui, value: &mut String) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        caption(ui, "目标");
        changed |= ui.add(field(value).desired_width(96.)).changed();
        ui.menu_button("…", |ui| {
            for (name, target) in [
                ("自己", "@s"),
                ("全体玩家", "@a"),
                ("最近玩家", "@p"),
                ("所有实体", "@e"),
                ("所有生物", "@e[type=!minecraft:player]"),
            ] {
                if ui.button(name).clicked() {
                    *value = target.into();
                    changed = true;
                    ui.close_menu();
                }
            }
        });
    });
    changed
}

fn text_with_color(ui: &mut Ui, value: &mut String, hint: &str) -> bool {
    let mut changed = ui
        .add(field(value).desired_width(f32::INFINITY).hint_text(hint))
        .changed();
    changed |= color_row(ui, value);
    changed
}

/// 写入行首的 16 种原版聊天颜色代码。
pub(super) fn color_row(ui: &mut Ui, text: &mut String) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        caption(ui, "颜色");
        for (index, (name, color)) in PALETTE.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(15., 15.), egui::Sense::click());
            ui.painter().rect(
                rect,
                3.,
                *color,
                Stroke::new(1_f32, LINE),
                StrokeKind::Inside,
            );
            if response.on_hover_text(*name).clicked() {
                let code = "0123456789abcdef".chars().nth(index).unwrap_or('f');
                let rest = match text.strip_prefix('&') {
                    Some(rest)
                        if rest
                            .chars()
                            .next()
                            .is_some_and(|first| "0123456789abcdefklmnor".contains(first)) =>
                    {
                        rest.chars().skip(1).collect::<String>()
                    }
                    _ => text.clone(),
                };
                *text = format!("&{code}{rest}");
                changed = true;
            }
        }
    });
    changed
}

/// 解释执行的代码输入框，带语法高亮、补全与诊断。
pub(super) fn code(ui: &mut Ui, value: &mut String, rows: usize) -> bool {
    let mut layouter = |ui: &Ui, text: &str, width: f32| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = width;
        crate::script::highlight(&mut job, text, FontId::monospace(13.));
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    let mut changed = ui
        .add(
            egui::TextEdit::multiline(value)
                .code_editor()
                .desired_rows(rows)
                .desired_width(f32::INFINITY)
                .background_color(Color32::from_rgb(10, 10, 12))
                .text_color(TEXT)
                .layouter(&mut layouter),
        )
        .changed();
    let prefix = value
        .lines()
        .last()
        .unwrap_or_default()
        .split_whitespace()
        .last()
        .unwrap_or_default()
        .to_owned();
    if !prefix.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for command in crate::script::completions(&prefix).into_iter().take(7) {
                if ui.small_button(command).clicked() {
                    if let Some((before, _)) = value.rsplit_once(char::is_whitespace) {
                        *value = format!("{before} {command}");
                    } else {
                        *value = command.into();
                    }
                    changed = true;
                }
            }
        });
    }
    let diagnostics: Vec<_> = crate::script::compile(Uuid::nil(), value)
        .diagnostics
        .iter()
        .take(4)
        .map(|error| (error.line, error.message.clone(), error.suggestion.clone()))
        .collect();
    for (line, message, suggestion) in diagnostics {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("第 {line} 行：{message}"))
                    .color(RED)
                    .size(12.),
            );
            if let Some(suggestion) = suggestion {
                if ui
                    .small_button(format!("自动修正为 {suggestion}"))
                    .clicked()
                {
                    changed |= crate::script::correct_command(value, line, &suggestion);
                }
            }
        });
    }
    changed
}

/// 可视化动作列表：传送、效果、标题、消息、音效、物品、变量与自定义命令。
pub(super) fn actions_editor(
    ui: &mut Ui,
    actions: &mut Vec<Action>,
    graphs: &[(Uuid, String)],
) -> bool {
    let mut changed = false;
    let mut remove = None;
    let mut move_up = None;
    for (index, action) in actions.iter_mut().enumerate() {
        Frame::new()
            .fill(INSET)
            .stroke(Stroke::new(1_f32, LINE))
            .corner_radius(6.)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{}. {}", index + 1, action.kind().label()))
                            .size(12.)
                            .strong()
                            .color(GREEN),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("移除").size(11.).color(RED))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            remove = Some(index);
                        }
                        if index > 0
                            && ui
                                .add(
                                    egui::Button::new(RichText::new("上移").size(11.).color(MUTED))
                                        .frame(false),
                                )
                                .clicked()
                        {
                            move_up = Some(index);
                        }
                    });
                });
                ui.label(RichText::new(action.summary()).size(10.5).color(MUTED));
                changed |= ui.push_id(index, |ui| fields(ui, action, graphs)).inner;
            });
        ui.add_space(3.);
    }
    let count = actions.len();
    ui.horizontal(|ui| {
        ui.menu_button(
            RichText::new("+  添加动作").size(12.).color(GREEN),
            |ui| {
                for kind in ActionKind::ALL {
                    if ui.button(kind.label()).clicked() {
                        actions.push(kind.create());
                        changed = true;
                        ui.close_menu();
                    }
                }
            },
        );
        if count > 0 {
            ui.label(
                RichText::new(format!("{count} 个动作"))
                    .size(11.)
                    .color(MUTED),
            );
        }
    });
    if let Some(index) = move_up {
        actions.swap(index, index - 1);
        changed = true;
    }
    if let Some(index) = remove {
        actions.remove(index);
        changed = true;
    }
    changed
}

fn fields(ui: &mut Ui, action: &mut Action, graphs: &[(Uuid, String)]) -> bool {
    let mut changed = false;
    match action {
        Action::Teleport {
            selector: target,
            position,
            relative,
        } => {
            changed |= selector(ui, target);
            ui.horizontal(|ui| {
                for (axis, value) in ["X", "Y", "Z"].into_iter().zip(position.iter_mut()) {
                    changed |= ui
                        .add(
                            egui::DragValue::new(value)
                                .prefix(format!("{axis} "))
                                .speed(0.25),
                        )
                        .changed();
                }
            });
            changed |= ui
                .checkbox(
                    relative,
                    RichText::new("相对触发位置（~）").size(11.5).color(MUTED),
                )
                .changed();
        }
        Action::Effect {
            selector: target,
            effect,
            seconds,
            amplifier,
            hide_particles,
        } => {
            changed |= selector(ui, target);
            ui.horizontal(|ui| {
                caption(ui, "效果");
                changed |= ui.add(field(effect).desired_width(150.)).changed();
                ui.menu_button("…", |ui| {
                    for (name, id) in [
                        ("生命恢复", "minecraft:regeneration"),
                        ("速度", "minecraft:speed"),
                        ("力量", "minecraft:strength"),
                        ("抗性提升", "minecraft:resistance"),
                        ("夜视", "minecraft:night_vision"),
                        ("发光", "minecraft:glowing"),
                        ("跳跃提升", "minecraft:jump_boost"),
                        ("隐身", "minecraft:invisibility"),
                    ] {
                        if ui.button(name).clicked() {
                            *effect = id.into();
                            changed = true;
                            ui.close_menu();
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                changed |= ui
                    .add(
                        egui::DragValue::new(seconds)
                            .range(1..=100_000)
                            .suffix(" 秒"),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::DragValue::new(amplifier)
                            .range(0..=49)
                            .prefix("等级 +"),
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        hide_particles,
                        RichText::new("隐藏粒子").size(11.5).color(MUTED),
                    )
                    .changed();
            });
        }
        Action::Title {
            selector: target,
            text,
            subtitle,
            fade_in,
            stay,
            fade_out,
            actionbar,
        } => {
            changed |= selector(ui, target);
            caption(ui, "标题文字");
            changed |= text_with_color(ui, text, "支持 &a 颜色代码");
            caption(ui, "副标题");
            changed |= ui
                .add(field(subtitle).desired_width(f32::INFINITY))
                .changed();
            ui.horizontal(|ui| {
                changed |= ui
                    .add(egui::DragValue::new(fade_in).range(0..=200).prefix("淡入 "))
                    .changed();
                changed |= ui
                    .add(egui::DragValue::new(stay).range(1..=1200).prefix("停留 "))
                    .changed();
                changed |= ui
                    .add(
                        egui::DragValue::new(fade_out)
                            .range(0..=200)
                            .prefix("淡出 "),
                    )
                    .changed();
            });
            changed |= ui
                .checkbox(
                    actionbar,
                    RichText::new("显示为动作栏文字").size(11.5).color(MUTED),
                )
                .changed();
        }
        Action::Message {
            selector: target,
            text,
        } => {
            changed |= selector(ui, target);
            changed |= text_with_color(ui, text, "聊天栏文字，支持 & 颜色代码");
        }
        Action::Sound {
            selector: target,
            sound,
            volume,
            pitch,
        } => {
            changed |= selector(ui, target);
            ui.horizontal(|ui| {
                caption(ui, "音效");
                changed |= ui.add(field(sound).desired_width(190.)).changed();
                ui.menu_button("…", |ui| {
                    for (name, id) in [
                        ("钟声", "minecraft:block.note_block.bell"),
                        ("点击", "minecraft:ui.button.click"),
                        ("经验", "minecraft:entity.experience_orb.pickup"),
                        ("升级", "minecraft:entity.player.levelup"),
                        ("爆炸", "minecraft:entity.generic.explode"),
                        ("开门", "minecraft:block.wooden_door.open"),
                    ] {
                        if ui.button(name).clicked() {
                            *sound = id.into();
                            changed = true;
                            ui.close_menu();
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                changed |= ui
                    .add(egui::Slider::new(volume, 0.1..=5.).text("音量"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(pitch, 0.5..=2.).text("音调"))
                    .changed();
            });
        }
        Action::Give {
            selector: target,
            item,
            count,
        } => {
            changed |= selector(ui, target);
            ui.horizontal(|ui| {
                caption(ui, "物品");
                changed |= ui.add(field(item).desired_width(170.)).changed();
                changed |= ui
                    .add(egui::DragValue::new(count).range(1..=64).prefix("× "))
                    .changed();
            });
        }
        Action::Variable {
            selector: target,
            name,
            value,
        } => {
            changed |= selector(ui, target);
            ui.horizontal(|ui| {
                caption(ui, "变量");
                changed |= ui.add(field(name).desired_width(130.)).changed();
                changed |= ui.add(egui::DragValue::new(value).prefix("= ")).changed();
            });
            ui.label(
                RichText::new("变量保存在记分板上，可在剧情条件里比较。")
                    .size(10.5)
                    .color(MUTED),
            );
        }
        Action::Command { text } => {
            ui.monospace(text.as_str());
        }
        Action::Graph { graph } => {
            changed |= super::logic_editor::resource_picker(ui, "event graph", graph, graphs);
        }
    }
    changed
}

/// 展示自动生成的命令，方便确认事件最终会被编译成什么。
pub(super) fn code_preview(ui: &mut Ui, actions: &[Action]) {
    let mut text = String::new();
    for action in actions {
        if action.validate().is_err() {
            text.push_str("# 上面有无效的参数，保存前请修正\n");
            break;
        }
        for command in action.commands() {
            text.push_str(&command);
            text.push('\n');
        }
    }
    if text.is_empty() {
        return;
    }
    Frame::new()
        .fill(Color32::from_rgb(10, 10, 12))
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(5.)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text.trim_end())
                    .monospace()
                    .size(11.)
                    .color(Color32::from_rgb(190, 198, 194)),
            );
        });
}

/// 剧情触发条件：需要物品、变量比较、前置剧情。
pub(super) fn condition_editor(
    ui: &mut Ui,
    condition: &mut Condition,
    dialogues: &[(Uuid, String)],
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        caption(ui, "需要物品");
        changed |= ui
            .add(
                field(&mut condition.item)
                    .desired_width(170.)
                    .hint_text("minecraft:emerald"),
            )
            .changed();
    });
    ui.label(
        RichText::new("只判断背包里是否持有该物品。")
            .size(10.)
            .color(MUTED),
    );
    ui.horizontal(|ui| {
        caption(ui, "变量");
        changed |= ui
            .add(
                field(&mut condition.variable)
                    .desired_width(105.)
                    .hint_text("coins"),
            )
            .changed();
        egui::ComboBox::from_id_salt(("compare", condition as *const Condition))
            .selected_text(condition.compare.label())
            .width(60.)
            .show_ui(ui, |ui| {
                for compare in Compare::ALL {
                    if ui
                        .selectable_label(condition.compare == compare, compare.label())
                        .clicked()
                    {
                        condition.compare = compare;
                        changed = true;
                    }
                }
            });
        changed |= ui.add(egui::DragValue::new(&mut condition.value)).changed();
    });
    ui.horizontal(|ui| {
        caption(ui, "前置剧情");
        let current = condition
            .story
            .and_then(|id| dialogues.iter().find(|(dialogue, _)| *dialogue == id))
            .map_or("无", |(_, name)| name.as_str());
        egui::ComboBox::from_id_salt(("story", condition as *const Condition))
            .selected_text(current)
            .width(165.)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(condition.story.is_none(), "无")
                    .clicked()
                {
                    condition.story = None;
                    changed = true;
                }
                for (id, name) in dialogues {
                    if ui
                        .selectable_label(condition.story == Some(*id), name)
                        .clicked()
                    {
                        condition.story = Some(*id);
                        changed = true;
                    }
                }
            });
    });
    ui.label(
        RichText::new(format!("触发条件：{}", condition.summary()))
            .size(10.5)
            .color(MUTED),
    );
    changed
}
