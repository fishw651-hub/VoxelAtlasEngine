use super::*;
use crate::project::ChoiceDisplay;
use sha1::{Digest, Sha1};

#[derive(Default)]
pub(super) struct Choices {
    groups: BTreeMap<i32, (String, String)>,
    chat_codes: HashSet<i32>,
}

pub(super) struct Choice {
    pub label: Value,
    pub path: String,
    pub body: String,
}

pub(in crate::project) fn needs_rebuild(world: &Path, meta: &Meta) -> bool {
    let graph_choices = meta.stories.iter().any(|node| {
        node.fields
            .iter()
            .any(|field| field.kind == FieldKind::Option)
    });
    let legacy_choices = meta.dialogues().any(|entry| {
        entry
            .dialogue
            .lines
            .iter()
            .flat_map(|line| &line.options)
            .any(|option| option.next.is_some() || !option.actions.is_empty())
    });
    (graph_choices || legacy_choices)
        && fs::read_to_string(
            world
                .join("datapacks/voxel_atlas")
                .join(FUNCTIONS)
                .join("load.mcfunction"),
        )
        .map_or(true, |load| {
            !load.contains("scoreboard objectives add va_choice dummy")
        })
}

impl Pack {
    /// A group is opened for one player. Every branch checks the same active group and
    /// records its consumption before executing any effects or opening nested choices.
    pub(super) fn choice_group(
        &mut self,
        path: &str,
        options: Vec<Choice>,
        display: ChoiceDisplay,
    ) -> Result<String> {
        if options.is_empty() {
            return Ok(String::new());
        }
        let hash = Sha1::digest(path.as_bytes());
        let group = i32::from_be_bytes(hash[..4].try_into().unwrap()) & i32::MAX;
        let hash = format!("{hash:x}");
        let key = format!("va_done_{}", &hash[..24]);
        let pending = format!("va_pending_{}", &hash[..24]);
        ensure!(
            group != 0
                && self
                    .choices
                    .groups
                    .insert(group, (path.to_owned(), pending.clone()))
                    .is_none(),
            "剧情选项组编号冲突：{path}"
        );
        let count = options.len();
        let controls = match display {
            ChoiceDisplay::ActionBar => concat!(
                "scoreboard players set @s va_choice_i 0\n",
                "execute store result score @s va_choice_slot run data get entity @s SelectedItemSlot\n",
                "tag @s remove va_choice_armed\n",
            ),
            ChoiceDisplay::Chat => "scoreboard players set @s va_chat_pick 0\nscoreboard players enable @s va_chat_pick\n",
        };
        self.function(
            &format!("{path}/open"),
            format!(
                "tag @s remove {pending}\n\
             scoreboard players set @s va_choice {group}\n\
             {controls}function voxel_atlas:{path}/show\n"
            ),
        );
        if display == ChoiceDisplay::ActionBar {
            self.function(
                &format!("{path}/advance"),
                format!(
                    "scoreboard players operation @s va_choice_new -= @s va_choice_slot\n\
             scoreboard players operation @s va_choice_slot += @s va_choice_new\n\
             scoreboard players add @s[scores={{va_choice_new=1..4}}] va_choice_i 1\n\
             scoreboard players add @s[scores={{va_choice_new=..-5}}] va_choice_i 1\n\
             scoreboard players remove @s[scores={{va_choice_new=-4..-1}}] va_choice_i 1\n\
             scoreboard players remove @s[scores={{va_choice_new=5..}}] va_choice_i 1\n\
             scoreboard players set @s[scores={{va_choice_i={count}..}}] va_choice_i 0\n\
             scoreboard players set @s[scores={{va_choice_i=..-1}}] va_choice_i {}\n",
                    count - 1
                ),
            );
        }
        let mut show = String::new();
        let mut confirm = String::new();
        let clear = match display {
            ChoiceDisplay::ActionBar => {
                "tag @s remove va_choice_armed\ntitle @s actionbar {\"text\":\"\"}\n"
            }
            ChoiceDisplay::Chat => "scoreboard players reset @s va_chat_pick\nscoreboard players reset @s va_chat_menu\n",
        };
        for (index, option) in options.into_iter().enumerate() {
            let Choice {
                label,
                path: branch,
                body,
            } = option;
            let input = match display {
                ChoiceDisplay::ActionBar => {
                    let message = json!([
                        {"text":format!("[{}/{}] ", index + 1, count), "color":"gold"},
                        label,
                        {"text":"  滚轮切换 · 潜行确认", "color":"gray"},
                    ]);
                    show.push_str(&format!(
                        "execute if score @s va_choice_i matches {index} run title @s actionbar {message}\n"
                    ));
                    format!("va_choice_i matches {index}")
                }
                ChoiceDisplay::Chat => {
                    let hash = Sha1::digest(branch.as_bytes());
                    let code = i32::from_be_bytes(hash[..4].try_into().unwrap()) & i32::MAX;
                    ensure!(
                        code != 0 && self.choices.chat_codes.insert(code),
                        "聊天选项编号冲突：{branch}"
                    );
                    let message = json!({
                        "text": "", "color": "aqua",
                        "extra": [{"text": "["}, label, {"text": "]"}],
                        "clickEvent": {"action": "run_command", "value": format!("/trigger va_chat_pick set {code}")},
                        "hoverEvent": {"action": "show_text", "contents": {"text": "点击确认，每组只能选择一次"}},
                    });
                    show.push_str(&format!("tellraw @s {message}\n"));
                    format!("va_chat_pick matches {code}")
                }
            };
            confirm.push_str(&format!(
                "execute if score @s va_choice matches {group} if score @s {input} run function voxel_atlas:{branch}\n"
            ));
            self.function(
                &branch,
                format!(
                    "execute if entity @s[type=minecraft:player,tag=!{key}] if score @s va_choice matches {group} if score @s {input} run function voxel_atlas:{branch}/selected\n"
                ),
            );
            self.function(
                &format!("{branch}/selected"),
                format!(
                    "tag @s add {key}\n\
                 scoreboard players reset @s va_choice\n\
                 {clear}{body}"
                ),
            );
        }
        if display == ChoiceDisplay::Chat {
            show.push_str(&format!("scoreboard players set @s va_chat_menu {group}\n"));
        }
        self.function(&format!("{path}/show"), show);
        self.function(&format!("{path}/confirm"), confirm);
        let tick = match display {
            ChoiceDisplay::ActionBar => format!(
            "execute store result score @s va_choice_new run data get entity @s SelectedItemSlot\n\
             execute unless score @s va_choice_slot = @s va_choice_new run function voxel_atlas:{path}/advance\n\
             execute unless predicate voxel_atlas:choices/sneaking run tag @s add va_choice_armed\n\
             execute if predicate voxel_atlas:choices/sneaking if entity @s[tag=va_choice_armed] run function voxel_atlas:{path}/confirm\n\
             execute if score @s va_choice matches {group} run function voxel_atlas:{path}/show\n"
            ),
            ChoiceDisplay::Chat => format!(
                "execute unless score @s va_chat_menu matches {group} run function voxel_atlas:{path}/show\n\
                 execute if score @s va_chat_pick matches 1.. run function voxel_atlas:{path}/confirm\n"
            ),
        };
        self.function(&format!("{path}/tick"), tick);
        // A second scene can queue a group while the player answers the current one.
        Ok(format!(
            "execute if entity @s[type=minecraft:player,tag=!{key}] unless score @s va_choice matches {group} run tag @s add {pending}\n\
             execute if entity @s[tag={pending}] unless score @s va_choice matches 1.. run function voxel_atlas:{path}/open\n"
        ))
    }

    pub(super) fn choice_load(&mut self) -> String {
        if self.choices.groups.is_empty() {
            return String::new();
        }
        let predicate = json!({
            "condition": "minecraft:entity_properties",
            "entity": "this",
            "predicate": {"flags": {"is_sneaking": true}}
        });
        self.files.insert(
            "data/voxel_atlas/predicates/choices/sneaking.json".to_owned(),
            predicate.to_string().into_bytes(),
        );
        let mut dispatch = String::from("tag @a[tag=va_choice_known] remove va_choice_known\n");
        for id in self.choices.groups.keys() {
            dispatch.push_str(&format!(
                "tag @a[scores={{va_choice={id}}}] add va_choice_known\n"
            ));
        }
        dispatch.push_str(
            "execute as @a[tag=!va_choice_known,scores={va_choice=1..}] run scoreboard players reset @s va_choice\n",
        );
        for (id, (path, _)) in &self.choices.groups {
            dispatch.push_str(&format!(
                "execute as @a[scores={{va_choice={id}}}] at @s run function voxel_atlas:{path}/tick\n"
            ));
        }
        for (path, pending) in self.choices.groups.values() {
            dispatch.push_str(&format!(
                "execute as @a[tag={pending}] at @s unless score @s va_choice matches 1.. run function voxel_atlas:{path}/open\n"
            ));
        }
        if !self.choices.chat_codes.is_empty() {
            // Accept stale clicks as inert input so the client does not show a disabled-trigger error.
            dispatch.push_str("scoreboard players set @a[scores={va_chat_pick=1..}] va_chat_pick 0\nscoreboard players enable @a va_chat_pick\n");
        }
        self.function("choices/tick", dispatch);
        let mut load: String = [
            "va_choice",
            "va_choice_i",
            "va_choice_slot",
            "va_choice_new",
        ]
        .iter()
        .map(|name| format!("scoreboard objectives add {name} dummy\n"))
        .collect();
        if !self.choices.chat_codes.is_empty() {
            load.push_str("scoreboard objectives add va_chat_pick trigger\nscoreboard objectives add va_chat_menu dummy\n");
        }
        load
    }

    pub(super) fn choice_tick(&self) -> &'static str {
        if self.choices.groups.is_empty() {
            ""
        } else {
            "function voxel_atlas:choices/tick\n"
        }
    }
}
