use super::{
    number, text_json, valid_identifier, valid_score, Action, BlockBinding, BlockEvent,
    BlockEventKind, Compare, Condition, Cover, CreatureKind, CreatureRole, Entry, FieldKind,
    GoalKind, HumanoidPart, Kind, LogicKind, Meta, StoryField, StoryGoal, StoryNode, StoryTrigger,
};
use crate::{minecraft, script};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Component, Path},
};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const FUNCTIONS: &str = "data/voxel_atlas/functions";
const BLOCK_MODEL_BASE: usize = 100_000;
const SKIN_MODEL_BASE: usize = 200_000;
const SKIN_PART_MODEL_BASE: usize = 250_000;
const MODEL_MODEL_BASE: usize = 280_000;

fn skin_part_model(model: usize, part: HumanoidPart) -> usize {
    SKIN_PART_MODEL_BASE + (model - SKIN_MODEL_BASE) * HumanoidPart::ALL.len() + part as usize
}

fn skin_texture_path(id: Uuid) -> String {
    format!("assets/voxel_atlas/textures/item/skins/{id}.png")
}

pub(super) fn needs_skin_rebuild(world: &Path, meta: &Meta) -> bool {
    let mut skins = meta
        .entries
        .iter()
        .filter(|entry| {
            entry.kind == Kind::Creature && entry.creature.kind == CreatureKind::Humanoid
        })
        .peekable();
    if skins.peek().is_none() {
        return false;
    }
    let Ok(resources) = File::open(world.join("resources.zip"))
        .and_then(|file| ZipArchive::new(file).map_err(io::Error::other))
    else {
        return true;
    };
    skins.any(|entry| {
        resources
            .index_for_name(&skin_texture_path(entry.id))
            .is_none()
    })
}

mod animation;
mod choices;
mod decorations;
mod items;
mod logic;
mod placed_blocks;
pub(super) use choices::needs_rebuild as needs_choice_rebuild;

#[derive(Default)]
pub(super) struct Pack {
    files: BTreeMap<String, Vec<u8>>,
    assets: BTreeMap<String, Vec<u8>>,
    overrides: Vec<Value>,
    item_overrides: BTreeMap<String, Vec<Value>>,
    choices: choices::Choices,
    map_art: super::map_art::MapFiles,
}

pub(super) fn write_project(project: &Path, meta: &Meta, cover: &Cover) -> Result<()> {
    build(meta, project)?.write(project, meta, cover)
}

pub(crate) fn write_logic_trace(meta: &Meta, world: &Path) -> Result<()> {
    Pack::write_logic_trace(meta, world)
}

pub(super) fn carrier(entry: &Entry) -> String {
    if !entry.block.diggable {
        if entry.block.pixels.is_empty() {
            "minecraft:bedrock".into()
        } else {
            "minecraft:barrier".into()
        }
    } else if entry.block.gravity && !is_falling(&entry.identifier) {
        "minecraft:sand".into()
    } else {
        entry.block_state()
    }
}

fn is_falling(id: &str) -> bool {
    matches!(
        id,
        "minecraft:sand"
            | "minecraft:red_sand"
            | "minecraft:gravel"
            | "minecraft:anvil"
            | "minecraft:chipped_anvil"
            | "minecraft:damaged_anvil"
            | "minecraft:dragon_egg"
            | "minecraft:suspicious_sand"
    ) || id.ends_with("_concrete_powder")
}

pub(super) fn build(meta: &Meta, project: &Path) -> Result<Pack> {
    // Packing is also reachable from imports and tests that did not pass
    // through Store::open. Normalize a private copy so no legacy camera or
    // free-form command record can reach generation through another route.
    let mut normalized = meta.clone();
    normalized.normalize();
    let meta = &normalized;
    let mut pack = Pack::default();
    let mut description = meta.details.description.clone();
    if !meta.details.author.trim().is_empty() {
        if !description.is_empty() {
            description.push('\n');
        }
        description.push_str(&format!("&r作者  {}", meta.details.author));
    }
    if description.is_empty() {
        description.clone_from(&meta.details.name);
    }
    pack.data_json(
        "pack.mcmeta",
        &json!({"pack": {"pack_format": 12, "description": super::component(&description)}}),
    )?;
    pack.function(
        "about",
        format!(
            "tellraw @s {}\n",
            super::component(&format!("{}&r\n{description}", meta.details.name))
        ),
    );

    // 贴图方块与人形皮肤各自占一段 CustomModelData，避免与原版道具冲突。
    let mut block_models = HashMap::new();
    let mut skin_models = HashMap::new();
    let mut custom_models = HashMap::new();
    let mut next_custom_model = MODEL_MODEL_BASE;
    for entry in &meta.entries {
        if !entry.model.enabled {
            continue;
        }
        let model = if entry.kind == Kind::Item {
            items::model_number(entry.id) as usize
        } else {
            let model = next_custom_model;
            let reserved_parts = if entry.kind == Kind::Creature && entry.model.nodes.len() > 1 {
                entry.model.nodes.len()
            } else {
                0
            };
            ensure!(
                model.saturating_add(1 + reserved_parts) <= 300_000,
                "统一模型超过资源包模型编号范围"
            );
            next_custom_model += 1 + reserved_parts;
            model
        };
        ensure!(
            entry.kind == Kind::Item || model < 300_000,
            "统一模型超过资源包模型编号范围"
        );
        let profile = crate::model::profile_for_kind(entry.kind);
        for issue in crate::model::validate_model(&entry.model, profile)
            .into_iter()
            .filter(|issue| issue.severity == crate::model::Severity::Error)
        {
            bail!("“{}”的模型无法导出：{}", entry.name, issue.message);
        }
        custom_models.insert(entry.id, model);
        pack.model_asset(entry, model)?;
        if entry.kind == Kind::Creature && entry.model.nodes.len() > 1 {
            pack.rig_part_assets(entry, model)?;
        }
    }
    let rigged: HashSet<_> = meta
        .entries
        .iter()
        .flat_map(|entry| {
            std::iter::once(&entry.animation).chain(
                entry
                    .animation_presets
                    .iter()
                    .map(|preset| &preset.animation),
            )
        })
        .filter_map(|animation| animation.timeline.as_ref())
        .flat_map(|timeline| &timeline.tracks)
        .filter_map(|track| {
            if let super::AnimationSubject::HumanoidPart(id, _) = track.subject {
                Some(id)
            } else {
                None
            }
        })
        .collect();
    let mut ids = HashSet::new();
    for entry in &meta.entries {
        ensure!(ids.insert(entry.id), "项目含有重复条目 ID");
        ensure!(
            !super::plain(&entry.name).trim().is_empty(),
            "项目文件需要名称"
        );
        match entry.kind {
            Kind::Block
                if entry.model.enabled
                    || entry.block.texture_enabled && !entry.block.pixels.is_empty() =>
            {
                let model = custom_models
                    .get(&entry.id)
                    .copied()
                    .unwrap_or(BLOCK_MODEL_BASE + block_models.len());
                block_models.insert(entry.id, model);
                pack.block_asset(entry, model)?;
            }
            Kind::Creature if entry.creature.kind == CreatureKind::Humanoid => {
                let model = SKIN_MODEL_BASE + skin_models.len();
                skin_models.insert(entry.id, model);
                pack.skin_asset(
                    entry,
                    model,
                    rigged.contains(&entry.id),
                    custom_models.get(&entry.id).copied(),
                )?;
            }
            _ => {}
        }
    }

    let entries: HashMap<_, _> = meta.entries.iter().map(|entry| (entry.id, entry)).collect();
    let mut animation_dispatch = String::new();
    let mut animation_stop = String::new();
    for entry in &meta.entries {
        let id = entry.id;
        let source = match entry.kind {
            Kind::Text => None,
            _ => pack.script(&format!("scripts/{id}"), &entry.name, &entry.script)?,
        };
        if let Some(graph) = entry.behavior {
            ensure!(
                meta.entry(graph)
                    .is_some_and(|target| target.kind == Kind::Script),
                "「{}」引用的逻辑图不存在",
                entry.name
            );
        }
        let mut body = String::new();
        match entry.kind {
            Kind::Block => {
                validate_block(entry)?;
                body.push_str(&format!("setblock ~ ~ ~ {}\n", carrier(entry)));
                if let Some(model) = block_models.get(&id) {
                    body.push_str(&format!(
                        "execute align xyz positioned ~0.5 ~0.5 ~0.5 run {}\n",
                        display(*model, "va_placed")
                    ));
                    pack.function(
                        &format!("objects/{id}_item"),
                        format!(
                            "give @s minecraft:paper{{CustomModelData:{model},display:{{Name:{}}}}}\n",
                            snbt_string(&super::component(&entry.name).to_string())
                        ),
                    );
                }
                if let Some(source) = source {
                    body.push_str(&format!("function voxel_atlas:{source}\n"));
                }
                body.push_str(&behavior_call(entry.behavior));
            }
            Kind::Creature => {
                let tag = format!("va_mob_{}", id.simple());
                if entry.creature.kind == CreatureKind::Humanoid {
                    let model = skin_models
                        .get(&id)
                        .copied()
                        .context("人形生物的皮肤模型未生成")?;
                    body.push_str(&pack.humanoid(
                        entry,
                        custom_models.get(&id).copied().unwrap_or(model),
                        &tag,
                        "~ ~ ~",
                    )?);
                    if let Some(source) = &source {
                        body.push_str(&format!("function voxel_atlas:{source}\n"));
                    }
                } else {
                    body.push_str(&creature(
                        entry,
                        &tag,
                        false,
                        false,
                        "~ ~ ~",
                        source.as_deref(),
                        custom_models.get(&id).copied(),
                    )?);
                }
                body.push_str(&behavior_call(entry.behavior));
            }
            Kind::Animation => {
                animation_dispatch.push_str(&format!(
                    "execute if entity @s[tag=va_animation_{},tag=!va_paused] run function voxel_atlas:animations/{id}/tick\n",
                    id.simple()
                ));
                animation_stop.push_str(&format!("function voxel_atlas:animations/{id}/stop\n"));
                let start = pack.timeline(
                    entry.id,
                    &entry.animation,
                    &entries,
                    &skin_models,
                    &block_models,
                    &custom_models,
                    None,
                )?;
                pack.function(&format!("animations/{id}/play"), start.clone());
                body.push_str(&start);
            }
            Kind::Script => body.push_str(&source.map_or_else(String::new, |source| {
                format!("function voxel_atlas:{source}\n")
            })),
            Kind::Dialogue => {
                pack.dialogue(entry, &entries)?;
                body.push_str(&format!("function voxel_atlas:dialogue/{id}/start\n"));
            }
            Kind::Region => pack.region(entry)?,
            Kind::Text => {}
            Kind::Item => body.push_str(&format!("function voxel_atlas:items/{id}/give\n")),
        }
        pack.function(&format!("objects/{id}"), body);
    }
    pack.items(meta)?;
    let (logic_load, logic_tick) = pack.logic(meta)?;
    for entry in &meta.entries {
        ensure!(
            entry.animation_presets.len() <= super::ANIMATION_PRESET_LIMIT,
            "“{}”的动画预设超过 20 个",
            entry.name
        );
    }
    for (owner, preset) in meta.animation_presets() {
        ensure!(ids.insert(preset.id), "动画预设 ID 重复");
        animation_dispatch.push_str(&format!(
            "execute if entity @s[tag=va_animation_{},tag=!va_paused] run function voxel_atlas:animations/{}/tick\n",
            preset.id.simple(), preset.id
        ));
        animation_stop.push_str(&format!(
            "function voxel_atlas:animations/{}/stop\n",
            preset.id
        ));
        let start = pack.timeline(
            preset.id,
            &preset.animation,
            &entries,
            &skin_models,
            &block_models,
            &custom_models,
            Some(owner),
        )?;
        pack.function(&format!("animations/{}/play", preset.id), start);
    }

    let story_actors: HashSet<_> = meta.stories.iter().filter_map(|node| node.actor).collect();

    for entry in &meta.entries {
        if entry.kind != Kind::Creature {
            continue;
        }
        let config = &entry.creature;
        let Some([x, y, z]) = config.spawn else {
            continue;
        };
        let id = entry.id;
        let tag = format!("va_npc_{}", id.simple());
        let position = format!("{x} {y} {z}");
        let mut body =
            format!("kill @e[tag={tag}]\nkill @e[tag={tag}_view]\nkill @e[tag={tag}_hit]\n");
        if config.kind == CreatureKind::Humanoid {
            body.push_str(&format!("kill @e[tag={}]\n", animation::rig_owner_tag(id)));
            let model = skin_models
                .get(&id)
                .copied()
                .context("人形生物的皮肤模型未生成")?;
            body.push_str(&pack.humanoid(
                entry,
                custom_models.get(&id).copied().unwrap_or(model),
                &tag,
                &position,
            )?);
        } else {
            // “不可移动”的动物用 NoAI 固定原地。
            body.push_str(&creature(
                entry,
                &tag,
                !config.movable,
                true,
                &position,
                None,
                custom_models.get(&id).copied(),
            )?);
        }
        // 交互时启用绑定的对话和这个生物身上的剧情内容。
        let mut starts: Vec<String> = Vec::new();
        if let Some(dialogue) = config.dialogue {
            let target = entries
                .get(&dialogue)
                .filter(|entry| entry.kind == Kind::Dialogue)
                .with_context(|| format!("“{}”绑定的剧情不存在", entry.name))?;
            starts.push(format!("function voxel_atlas:dialogue/{}/start", target.id));
        }
        if story_actors.contains(&id) {
            starts.push(format!("function voxel_atlas:stories/actor_{id}"));
        }
        if !starts.is_empty() {
            let start = starts.join("\n");
            if config.story_trigger() == StoryTrigger::Approach {
                let radius = number(f64::from(config.radius.clamp(1., 64.)));
                let simple = id.simple().to_string();
                pack.function(
                    &format!("creatures/{id}/near"),
                    format!(
                        "execute as @a[distance=..{radius},tag=!va_near_{simple}] run function voxel_atlas:creatures/{id}/approach\n\
                         execute as @a[tag=va_near_{simple}] unless entity @s[distance=..{radius}] run tag @s remove va_near_{simple}\n"
                    ),
                );
                pack.function(
                    &format!("creatures/{id}/approach"),
                    format!("tag @s add va_near_{simple}\n{start}\n"),
                );
            } else {
                let entity = match config.kind {
                    CreatureKind::Humanoid => {
                        json!({"type": "minecraft:interaction", "nbt": format!("{{Tags:[\"{tag}_hit\"]}}")})
                    }
                    CreatureKind::Animal => {
                        let model = if config.model.is_empty() {
                            &entry.identifier
                        } else {
                            &config.model
                        };
                        json!({"type": model, "nbt": format!("{{Tags:[\"{tag}\"]}}")})
                    }
                };
                pack.data_json(
                    &format!("data/voxel_atlas/advancements/creatures/{id}.json"),
                    &json!({
                        "criteria": {"click": {
                            "trigger": "minecraft:player_interacted_with_entity",
                            "conditions": {"entity": entity}
                        }},
                        "rewards": {"function": format!("voxel_atlas:creatures/{id}/click")}
                    }),
                )?;
                pack.function(
                    &format!("creatures/{id}/click"),
                    format!("advancement revoke @s only voxel_atlas:creatures/{id}\n{start}\n"),
                );
            }
        }
        if let Some(graph) = entry.behavior {
            body.push_str(&format!(
                "execute positioned {position} as @e[tag={tag},distance=..1,sort=nearest,limit=1] at @s run function voxel_atlas:objects/{graph}\n"
            ));
        }
        pack.function(&format!("creatures/{id}/spawn"), body);
    }

    // 剧情内容：每个节点一个入口函数，每个选项一个入口函数，后续任务在 tick 里检测。
    let (story_load, story_tick) = story_functions(&mut pack, meta)?;

    // 方块绑定：每个绑定一个 tick 函数，再在 bindings/loop 里逐个定位执行。
    let mut positions = HashSet::new();
    let mut binding_dispatch = String::from("tag @e[tag=va_bound] add va_stale\n");
    for binding in &meta.bindings {
        ensure!(
            positions.insert(binding.position) && ids.insert(binding.id),
            "项目包含重复的方块绑定"
        );
        let rules = meta
            .placed_blocks
            .iter()
            .find(|placed| placed.position == binding.position);
        pack.binding(
            binding,
            &entries,
            &block_models,
            rules.map(|rule| rule.id),
            &mut binding_dispatch,
        )?;
    }
    binding_dispatch.push_str("kill @e[tag=va_bound,tag=va_stale]\n");
    pack.function("bindings/loop", binding_dispatch);
    pack.decorations(meta, &project.join("world/data"))?;
    pack.placed_blocks(meta)?;

    let mut region_tick = String::new();
    for entry in meta.regions() {
        region_tick.push_str(&format!(
            "execute in minecraft:overworld run function voxel_atlas:regions/{}/tick\n",
            entry.id
        ));
    }
    pack.function("regions/tick", region_tick);

    let mut creature_spawn = String::new();
    let mut creature_tick = String::new();
    for entry in &meta.entries {
        if entry.kind != Kind::Creature || entry.creature.spawn.is_none() {
            continue;
        }
        creature_spawn.push_str(&format!(
            "function voxel_atlas:creatures/{}/spawn\n",
            entry.id
        ));
        let tag = format!("va_npc_{}", entry.id.simple());
        if entry.creature.story_trigger() == StoryTrigger::Approach
            && (entry.creature.dialogue.is_some() || story_actors.contains(&entry.id))
        {
            creature_tick.push_str(&format!(
                "execute in minecraft:overworld as @e[tag={tag}] at @s run function voxel_atlas:creatures/{}/near\n",
                entry.id,
            ));
        }
        if entry.creature.look_at_player {
            let distance = number(f64::from(entry.creature.look_distance.clamp(1., 128.)));
            let player = format!("@p[gamemode=!spectator,distance=..{distance}]");
            match entry.creature.kind {
                CreatureKind::Animal => creature_tick.push_str(&format!(
                    "execute in minecraft:overworld as @e[tag={tag}] at @s if entity {player} anchored eyes facing entity {player} eyes run tp @s ~ ~ ~ ~ ~\n"
                )),
                CreatureKind::Humanoid => creature_tick.push_str(&format!(
                    "execute in minecraft:overworld as @e[tag={tag}_view] at @s if entity {player} facing entity {player} eyes run tp @s ~ ~ ~ ~ 0\n"
                )),
            }
        }
    }
    pack.function("creatures/spawn", creature_spawn);
    pack.function("creatures/tick", creature_tick);

    let mut objectives = BTreeSet::new();
    objectives.insert("va_anim".to_owned());
    objectives.insert("va_anim_busy".to_owned());
    if !meta.placed_blocks.is_empty() {
        objectives.insert("va_block_hits".to_owned());
    }
    collect_variables(meta, &mut objectives);
    let mut load = String::from("gamerule sendCommandFeedback false\n");
    for objective in &objectives {
        load.push_str(&format!("scoreboard objectives add {objective} dummy\n"));
    }
    if !animation_stop.is_empty() {
        pack.function("animations/stop_all", animation_stop);
        // Starting a world or reloading data packs always tears down
        // controllers left by a previous run before new ticks can advance
        // them. This makes owner restoration and route chunk release
        // deterministic even when the generated functions have changed.
        load.push_str("function voxel_atlas:animations/stop_all\n");
    }
    load.push_str("function voxel_atlas:creatures/spawn\n");
    load.push_str("function voxel_atlas:items/load\n");
    load.push_str(&story_load);
    load.push_str(&logic_load);
    load.push_str(&pack.choice_load());
    pack.function("load", load);

    pack.function(
        "tick",
        format!(
            "{}execute in minecraft:overworld run function voxel_atlas:stories/tick\n{logic_tick}{}",
            concat!(
                "execute in minecraft:overworld run function voxel_atlas:bindings/loop\n",
                "execute in minecraft:overworld run function voxel_atlas:placed_blocks/tick\n",
                "execute in minecraft:overworld run function voxel_atlas:decorations/tick\n",
                "execute in minecraft:overworld run function voxel_atlas:regions/tick\n",
                "execute in minecraft:overworld run function voxel_atlas:creatures/tick\n",
                "function voxel_atlas:items/tick\n",
                "execute in minecraft:overworld as @e[type=minecraft:marker,tag=va_anim] at @s run function voxel_atlas:animations/tick\n",
                "execute in minecraft:the_nether as @e[type=minecraft:marker,tag=va_anim] at @s run function voxel_atlas:animations/tick\n",
                "execute in minecraft:the_end as @e[type=minecraft:marker,tag=va_anim] at @s run function voxel_atlas:animations/tick\n",
            ),
            pack.choice_tick(),
        ),
    );
    pack.function("stories/tick", story_tick);
    pack.function("animations/tick", animation_dispatch);

    // 数据文件最后写入，避免覆盖生成的函数。
    for entry in &meta.entries {
        if entry.kind == Kind::Text {
            pack.text_file(entry)?;
        }
    }

    for name in ["load", "tick"] {
        pack.data_json(
            &format!("data/minecraft/tags/functions/{name}.json"),
            &json!({"values":[format!("voxel_atlas:{name}")]}),
        )?;
    }
    Ok(pack)
}

/// 收集剧情条件与设置变量动作用到的记分板变量。
fn collect_variables(meta: &Meta, set: &mut BTreeSet<String>) {
    for entry in &meta.entries {
        if !entry.dialogue.condition.variable.trim().is_empty() {
            let name = entry.dialogue.condition.variable.trim();
            if valid_score(name) {
                set.insert(name.to_owned());
            }
        }
        for line in &entry.dialogue.lines {
            for option in &line.options {
                action_variables(&option.actions, set);
            }
        }
        action_variables(&entry.region.enter, set);
        action_variables(&entry.region.exit, set);
        for node in &entry.logic.nodes {
            if node.kind != LogicKind::Commands {
                continue;
            }
            for line in node.arg(0).lines() {
                let tokens: Vec<_> = line.split_whitespace().collect();
                for window in tokens.windows(5) {
                    if window[0] == "scoreboard"
                        && window[1] == "players"
                        && matches!(window[2], "set" | "add" | "remove" | "operation" | "reset")
                        && valid_score(window[4])
                    {
                        set.insert(window[4].to_owned());
                    }
                }
            }
        }
    }
}

fn action_variables(actions: &[Action], set: &mut BTreeSet<String>) {
    for action in actions {
        if let Action::Variable { name, .. } = action {
            if valid_score(name.trim()) {
                set.insert(name.trim().to_owned());
            }
        }
    }
}

/// 生成剧情内容：每个内容一个入口函数，每个选项一个入口函数，后续任务在 tick 里检测。
fn story_functions(pack: &mut Pack, meta: &Meta) -> Result<(String, String)> {
    if meta.stories.is_empty() {
        return Ok((String::new(), String::new()));
    }
    let mut load = String::from(
        "scoreboard objectives add va_story dummy\n\
         scoreboard objectives add va_goal dummy\n\
         scoreboard objectives add va_goal_base dummy\n\
         scoreboard objectives add va_goal_tmp dummy\n\
         scoreboard objectives add va_kills minecraft.custom:minecraft.mob_kills\n\
         scoreboard objectives add va_chat_wait dummy\n",
    );
    let mut tick = String::new();
    let mut pending_chat = 0;
    let incoming: HashSet<Uuid> = meta
        .stories
        .iter()
        .flat_map(|node| std::iter::once(node.next).chain(option_outs(&node.fields)))
        .flatten()
        .collect();
    for node in &meta.stories {
        if !incoming.contains(&node.id) {
            load.push_str(&format!(
                "scoreboard players set {} va_story 1\n",
                node.id.simple()
            ));
        }
    }
    for node in &meta.stories {
        let mut body = String::new();
        let path = format!("stories/{}", node.id);
        let prefix = chat_prefix(meta, node);
        let mut dialogue = story_lines(&node.fields, &prefix);
        for field in &node.fields {
            for command in &field.commands {
                if !command.trim().is_empty() {
                    dialogue.push_str(&format!("{}\n", clean_command(command)));
                }
            }
        }
        for item in &node.items {
            if let Some((id, count)) = parse_item(item) {
                body.push_str(&format!("give @s {id} {count}\n"));
            }
        }
        for command in &node.commands {
            if !command.trim().is_empty() {
                body.push_str(&format!("{}\n", clean_command(command)));
            }
        }
        if let Some(goal) = &node.goal {
            body.push_str(&format!(
                "scoreboard players set {}_goal va_goal 1\nscoreboard players operation @s va_goal_base = @s va_kills\n",
                node.id.simple()
            ));
            tick.push_str(&format!(
                "execute if score {}_goal va_goal matches 1 as @a run function voxel_atlas:stories/{}/goal\n",
                node.id.simple(),
                node.id
            ));
            pack.function(&format!("stories/{}/goal", node.id), goal_check(node, goal));
            pack.function(
                &format!("stories/{}/goal_done", node.id),
                goal_done(node, goal),
            );
        }
        if let Some(next) = node.next {
            body.push_str(&format!(
                "scoreboard players set {} va_story 1\n",
                next.simple()
            ));
        }
        body.push_str(&format!(
            "scoreboard players set {} va_story 2\n",
            node.id.simple()
        ));
        let mut waits = ChatWaits {
            next: &mut pending_chat,
            tick: &mut tick,
            display: node.choice_display,
        };
        if node.fields.iter().any(|field| !field.actions.is_empty()) {
            pack.chat_sequence(meta, &node.fields, &prefix, &path, &body, &mut waits)?;
            body = format!(
                "scoreboard players set {} va_story 2\nfunction voxel_atlas:{path}/chat/0\n",
                node.id.simple()
            );
        } else {
            dialogue.push_str(&pack.story_choices(
                meta,
                &node.fields,
                &prefix,
                &path,
                &mut waits,
            )?);
            body = dialogue + &body;
        }
        if let Some(guard) = condition_guard(&node.condition) {
            pack.function(&format!("{path}/content"), body);
            body = format!("execute {guard}run function voxel_atlas:{path}/content\n");
        }
        pack.function(&path, body);
        pack.function(
            &format!("{path}/trigger"),
            format!(
                "execute if score {} va_story matches 1 run function voxel_atlas:{path}\n",
                node.id.simple()
            ),
        );
    }
    // 每个生物的调度器：交互时依次检查挂在这个生物上的内容。
    let mut actors: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for node in &meta.stories {
        if let Some(actor) = node.actor {
            actors.entry(actor).or_default().push(node.id);
        }
    }
    for (actor, nodes) in actors {
        let mut body = String::new();
        for node in nodes {
            body.push_str(&format!(
                "execute if score {} va_story matches 1 run function voxel_atlas:stories/{node}\n",
                node.simple()
            ));
        }
        pack.function(&format!("stories/actor_{actor}"), body);
    }
    if tick.is_empty() {
        tick.push_str("# 没有后续任务\n");
    }
    Ok((load, tick))
}

/// 所有选项的 out 字段。
fn option_outs(fields: &[StoryField]) -> Vec<Option<Uuid>> {
    let mut outs = Vec::new();
    for field in fields {
        if field.kind == FieldKind::Option {
            outs.push(field.out);
        }
        outs.extend(option_outs(&field.children));
    }
    outs
}

struct ChatWaits<'a> {
    next: &'a mut u32,
    tick: &'a mut String,
    display: super::ChoiceDisplay,
}

impl Pack {
    #[allow(clippy::too_many_arguments)]
    fn chat_sequence(
        &mut self,
        meta: &Meta,
        fields: &[StoryField],
        prefix: &str,
        path: &str,
        ending: &str,
        waits: &mut ChatWaits<'_>,
    ) -> Result<()> {
        let mut steps = Vec::new();
        let mut commands = String::new();
        let presets: HashMap<_, _> = meta
            .animation_presets()
            .map(|(entry, preset)| (preset.id, entry))
            .collect();
        for field in fields.iter().filter(|field| field.kind == FieldKind::Text) {
            commands.push_str(&story_lines(std::slice::from_ref(field), prefix));
            for command in field
                .commands
                .iter()
                .filter(|command| !command.trim().is_empty())
            {
                commands.push_str(&format!("{}\n", clean_command(command)));
            }
            for action in &field.actions {
                let Some(id) = action.preset else { continue };
                let Some(owner) = presets.get(&id) else {
                    continue;
                };
                let anchor = owner.creature.spawn.or_else(|| {
                    let mut locations = meta
                        .bindings
                        .iter()
                        .filter(|binding| binding.preset == Some(owner.id));
                    let first = locations.next()?;
                    locations.next().is_none().then_some(first.position)
                });
                if let Some([x, y, z]) = anchor {
                    commands.push_str(&format!("execute in minecraft:overworld positioned {x}.0 {y}.0 {z}.0 run function voxel_atlas:animations/{id}/play\n"));
                } else {
                    commands.push_str(&format!("function voxel_atlas:animations/{id}/play\n"));
                }
                if action.wait {
                    steps.push((std::mem::take(&mut commands), id));
                }
            }
        }
        commands.push_str(&self.story_choices(meta, fields, prefix, path, waits)?);
        commands.push_str(ending);
        let last = steps.len();
        for (index, (mut body, preset)) in steps.into_iter().enumerate() {
            *waits.next += 1;
            let wait = *waits.next;
            let resume = format!("{path}/chat/{}", index + 1);
            let wake = format!("{path}/wake/{wait}");
            body.push_str(&format!("scoreboard players set @s va_chat_wait {wait}\n"));
            self.function(&format!("{path}/chat/{index}"), body);
            self.function(
                &wake,
                format!(
                    "scoreboard players reset @s va_chat_wait\nfunction voxel_atlas:{resume}\n"
                ),
            );
            waits.tick.push_str(&format!(
                "execute as @a[scores={{va_chat_wait={wait}}}] at @s unless score {} va_anim_busy matches 1 run function voxel_atlas:{wake}\n",
                preset.simple()
            ));
        }
        self.function(&format!("{path}/chat/{last}"), commands);
        Ok(())
    }

    fn story_choices(
        &mut self,
        meta: &Meta,
        fields: &[StoryField],
        prefix: &str,
        path: &str,
        waits: &mut ChatWaits<'_>,
    ) -> Result<String> {
        let mut options = Vec::new();
        for field in fields
            .iter()
            .filter(|field| field.kind == FieldKind::Option)
            .take(20)
        {
            let branch = format!("{path}/opt_{}", field.id.simple());
            let mut body = story_commands(&field.option_commands);
            let finish = field.out.map_or_else(String::new, |target| {
                format!("scoreboard players set {} va_story 1\n", target.simple())
            });
            if field.children.iter().any(|child| !child.actions.is_empty()) {
                self.chat_sequence(meta, &field.children, prefix, &branch, &finish, waits)?;
                body.push_str(&format!("function voxel_atlas:{branch}/chat/0\n"));
            } else {
                body.push_str(&story_lines(&field.children, prefix));
                for child in &field.children {
                    body.push_str(&story_commands(&child.commands));
                }
                body.push_str(&self.story_choices(
                    meta,
                    &field.children,
                    prefix,
                    &branch,
                    waits,
                )?);
                body.push_str(&finish);
            }
            let label = if field.text.trim().is_empty() {
                "选项"
            } else {
                &field.text
            };
            options.push(choices::Choice {
                label: styled(field, label.to_owned()),
                path: branch,
                body,
            });
        }
        self.choice_group(&format!("{path}/choices"), options, waits.display)
    }
}

fn story_commands(commands: &[String]) -> String {
    commands
        .iter()
        .filter(|command| !command.trim().is_empty())
        .map(|command| format!("{}\n", clean_command(command)))
        .collect()
}

/// 聊天栏里的说话人前缀：`<名字> : `。有触发生物就用生物名，否则用内容名。
fn chat_prefix(meta: &Meta, node: &StoryNode) -> String {
    let name = node
        .actor
        .and_then(|actor| meta.entries.iter().find(|entry| entry.id == actor))
        .map(|entry| entry.name.as_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(node.name.as_str());
    format!("<{name}> : ")
}

fn styled(field: &StoryField, text: String) -> Value {
    let mut value = json!({"text": text});
    if !field.color.trim().is_empty() {
        value["color"] = json!(field.color.trim());
    }
    if field.bold {
        value["bold"] = json!(true);
    }
    if field.underline {
        value["underlined"] = json!(true);
    }
    value
}

fn push_chat_line(parts: &mut Vec<Value>, line: Vec<Value>, spacing: f32) {
    if !parts.is_empty() {
        parts.push(json!({"text": "\n"}));
    }
    parts.extend(line);
    let extra = (spacing / 10.).round() as i32;
    for _ in 0..extra {
        parts.push(json!({"text": "\n"}));
    }
}

fn story_lines(fields: &[StoryField], prefix: &str) -> String {
    let mut parts: Vec<Value> = Vec::new();
    for field in fields.iter().filter(|field| field.kind == FieldKind::Text) {
        let mut line = vec![json!({"text": prefix})];
        for (text, note) in super::annotated_segments(&field.text, &field.annotations) {
            line.push(with_annotation(styled(field, text.to_owned()), note));
        }
        push_chat_line(&mut parts, line, field.spacing);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("tellraw @s {}\n", Value::Array(parts))
    }
}

/// 把全部已配置的前提条件拼成 execute 条件链。
fn condition_guard(condition: &Condition) -> Option<String> {
    let mut parts = Vec::new();
    if !condition.item.trim().is_empty() {
        let item = condition.item.trim();
        parts.push(format!("data entity @s Inventory[{{id:\"{item}\"}}]"));
    }
    if !condition.variable.trim().is_empty() {
        let variable = condition.variable.trim();
        let range = match condition.compare {
            Compare::AtLeast => format!("{}..", condition.value),
            Compare::AtMost => format!("..{}", condition.value),
            Compare::Equal => format!("{}", condition.value),
        };
        parts.push(format!("score @s {variable} matches {range}"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.iter().map(|part| format!("if {part} ")).collect())
    }
}

fn goal_check(node: &StoryNode, goal: &StoryGoal) -> String {
    let done = format!("function voxel_atlas:stories/{}/goal_done", node.id);
    let count = goal.count.max(0);
    match goal.kind {
        GoalKind::KillMob => format!(
            "scoreboard players operation @s va_goal_tmp = @s va_kills\n\
             scoreboard players operation @s va_goal_tmp -= @s va_goal_base\n\
             execute if score @s va_goal_tmp matches {count}.. run {done}\n"
        ),
        GoalKind::Item => format!(
            "execute store result score @s va_goal_tmp run clear @s {} 0\n\
             execute if score @s va_goal_tmp matches {count}.. run {done}\n",
            goal.target.trim()
        ),
        GoalKind::Reach => {
            let parts: Vec<&str> = goal.target.split_whitespace().collect();
            if parts.len() >= 3 {
                let radius = parts.get(3).copied().unwrap_or("3");
                format!(
                    "execute if entity @s[x={},y={},z={},distance=..{radius}] run {done}\n",
                    parts[0], parts[1], parts[2]
                )
            } else {
                "# 到达位置需要填 x y z（可选半径）\n".into()
            }
        }
        GoalKind::Score => format!(
            "execute if score @s {} matches {count}.. run {done}\n",
            goal.target.trim()
        ),
    }
}

fn goal_done(node: &StoryNode, goal: &StoryGoal) -> String {
    let message = serde_json::to_string(&json!({"text": goal.message, "color": "green"}))
        .unwrap_or_else(|_| "\"任务完成\"".into());
    format!(
        "tellraw @s {message}\n\
         scoreboard players set {}_goal va_goal 0\n\
         scoreboard players set {} va_story 2\n",
        node.id.simple(),
        node.id.simple()
    )
}

fn clean_command(command: &str) -> String {
    command.trim().trim_start_matches('/').to_owned()
}

fn behavior_call(graph: Option<Uuid>) -> String {
    graph.map_or_else(String::new, |id| {
        format!("function voxel_atlas:objects/{id}\n")
    })
}

fn block_trigger_calls(
    entries: &HashMap<Uuid, &Entry>,
    binding: Uuid,
    kind: BlockEventKind,
) -> Vec<String> {
    let mut calls = Vec::new();
    for entry in entries.values().filter(|entry| entry.kind == Kind::Script) {
        for node in &entry.logic.nodes {
            if node.kind == LogicKind::BlockEvent
                && node.binding == Some(binding)
                && node.block_event_kind() == Some(kind)
            {
                calls.push(format!(
                    "function voxel_atlas:logic/{}/{}\n",
                    entry.id,
                    node.id.simple()
                ));
            }
        }
    }
    calls
}

fn parse_item(item: &str) -> Option<(String, u32)> {
    let mut parts = item.split_whitespace();
    let id = parts.next()?.trim();
    if !valid_identifier(id) {
        return None;
    }
    let count = parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    Some((id.to_owned(), count))
}

impl Pack {
    fn function(&mut self, name: &str, body: impl Into<String>) {
        self.files.insert(
            format!("{FUNCTIONS}/{name}.mcfunction"),
            body.into().into_bytes(),
        );
    }

    fn data_json(&mut self, path: &str, value: &Value) -> Result<()> {
        self.files
            .insert(path.into(), serde_json::to_vec_pretty(value)?);
        Ok(())
    }

    fn script(&mut self, folder: &str, label: &str, text: &str) -> Result<Option<String>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let compiled = script::compile_at(folder, text);
        if let Some(issue) = compiled.diagnostics.first() {
            bail!("{label} 第 {} 行：{}", issue.line, issue.message);
        }
        for (name, text) in compiled.files {
            self.function(&name, text);
        }
        Ok(Some(format!("{folder}/main")))
    }

    /// 编译事件里的动作，按顺序编译成命令。
    fn event(&mut self, folder: &str, label: &str, event: &BlockEvent) -> Result<String> {
        let mut body = String::new();
        for (index, action) in event.actions.iter().enumerate() {
            action
                .validate()
                .with_context(|| format!("{label} 的第 {} 个动作无效", index + 1))?;
            for command in action.commands() {
                body.push_str(&command);
                body.push('\n');
            }
        }
        if let Some(source) = self.script(folder, label, &event.script)? {
            body.push_str(&format!("function voxel_atlas:{source}\n"));
        }
        Ok(body)
    }

    /// tick 触发的事件（按下 / 松开 / 挖掘）没有执行者。
    /// 用最近的玩家作为 `@s`，否则动作里的 `@s` 会静默失败。
    fn player_event(
        &mut self,
        folder: &str,
        label: &str,
        event: &BlockEvent,
        radius: u32,
    ) -> Result<Option<String>> {
        let body = self.event(folder, label, event)?;
        if body.trim().is_empty() {
            return Ok(None);
        }
        self.function(folder, body);
        Ok(Some(format!(
            "execute as @p[distance=..{radius}] run function voxel_atlas:{folder}\n"
        )))
    }

    fn block_asset(&mut self, entry: &Entry, model: usize) -> Result<()> {
        if entry.model.enabled {
            self.overrides.push(json!({
                "predicate": {"custom_model_data": model},
                "model": format!("voxel_atlas:item/models/{}", entry.id)
            }));
            return Ok(());
        }
        let id = entry.id;
        let bytes = entry.block.pixels.iter().flatten().copied().collect();
        let image = image::RgbaImage::from_raw(16, 16, bytes)
            .filter(|_| entry.block.pixels.len() == 256)
            .with_context(|| format!("“{}”的纹理必须是 16 × 16 像素", entry.name))?;
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut png, image::ImageFormat::Png)?;
        self.assets.insert(
            format!("assets/voxel_atlas/textures/block/{id}.png"),
            png.into_inner(),
        );
        let name = format!("voxel_atlas:item/blocks/{id}");
        self.assets.insert(
            format!("assets/voxel_atlas/models/item/blocks/{id}.json"),
            serde_json::to_vec_pretty(&json!({
                "parent": "minecraft:block/cube_all",
                "textures": {"all": format!("voxel_atlas:block/{id}")}
            }))?,
        );
        self.overrides
            .push(json!({"predicate":{"custom_model_data":model}, "model":name}));
        Ok(())
    }

    /// 玩家皮肤：贴图 + 人形方块模型 + paper 的模型覆盖。
    fn skin_asset(
        &mut self,
        entry: &Entry,
        model: usize,
        rigged: bool,
        custom_model: Option<usize>,
    ) -> Result<()> {
        let id = entry.id;
        let skin = &entry.creature.skin;
        let fallback = (custom_model.is_some() || rigged).then(|| super::default_skin("steve"));
        let pixels = if skin.pixels.len() == super::skin::PIXELS {
            &skin.pixels
        } else if let Some(fallback) = fallback.as_ref() {
            fallback
        } else {
            super::skin::validate_pixels(&skin.pixels)?;
            unreachable!()
        };
        self.assets
            .insert(skin_texture_path(id), super::skin::png(pixels)?);
        let texture = format!("voxel_atlas:item/skins/{id}");
        let body = super::skin::model(pixels, skin.slim, &texture)?;
        self.assets.insert(
            format!("assets/voxel_atlas/models/skins/{id}.json"),
            serde_json::to_vec_pretty(&body)?,
        );
        self.overrides.push(json!({
            "predicate": {"custom_model_data": custom_model.unwrap_or(model)},
            "model": custom_model.map_or_else(|| format!("voxel_atlas:skins/{id}"), |_| format!("voxel_atlas:item/models/{id}"))
        }));
        if rigged {
            for part in HumanoidPart::ALL {
                let model = skin_part_model(model, part);
                ensure!(model < 300_000, "人形动画部件超过材质编号范围");
                let path = format!("skins/{id}/{}", part.asset());
                let body = super::skin::part_model(skin.slim, &texture, part);
                self.assets.insert(
                    format!("assets/voxel_atlas/models/{path}.json"),
                    serde_json::to_vec(&body)?,
                );
                self.overrides.push(json!({
                    "predicate": {"custom_model_data": model},
                    "model": format!("voxel_atlas:{path}")
                }));
            }
        }
        Ok(())
    }

    fn model_asset(&mut self, entry: &Entry, model: usize) -> Result<()> {
        let width = entry.model.texture_width;
        let height = entry.model.texture_height;
        ensure!(
            (1..=2048).contains(&width)
                && (1..=2048).contains(&height)
                && entry.model.texture.len() == (width * height) as usize,
            "模型纹理尺寸无效或像素数不完整"
        );
        let pixels: Vec<_> = entry.model.texture.iter().flatten().copied().collect();
        let image = image::RgbaImage::from_raw(width, height, pixels).context("模型纹理无效")?;
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut png, image::ImageFormat::Png)?;
        self.assets.insert(
            format!("assets/voxel_atlas/textures/item/models/{}.png", entry.id),
            png.into_inner(),
        );
        let texture = format!("voxel_atlas:item/models/{}", entry.id);
        self.assets.insert(
            format!("assets/voxel_atlas/models/item/models/{}.json", entry.id),
            serde_json::to_vec_pretty(
                &crate::model::java_model_json(
                    &entry.model,
                    crate::model::profile_for_kind(entry.kind),
                    &texture,
                )
                .map_err(|message| anyhow::anyhow!("“{}”的模型无法导出：{message}", entry.name))?,
            )?,
        );
        if entry.kind == Kind::Item {
            let carrier = entry
                .item
                .as_ref()
                .map_or("paper", super::ItemConfig::carrier);
            let override_value = json!({"predicate":{"custom_model_data":model},"model":format!("voxel_atlas:item/models/{}", entry.id)});
            if carrier == "paper" {
                self.overrides.push(override_value);
            } else {
                self.item_overrides
                    .entry(carrier.to_owned())
                    .or_default()
                    .push(override_value.clone());
                self.overrides.push(override_value);
            }
        } else if entry.kind == Kind::Creature && entry.creature.kind != CreatureKind::Humanoid {
            self.overrides.push(json!({
                "predicate": {"custom_model_data": model},
                "model": format!("voxel_atlas:item/models/{}", entry.id)
            }));
        }
        Ok(())
    }

    /// Write the single-cube models consumed by the future rig display
    /// compiler. Model numbers are contiguous after the root model so a track
    /// can address its node without an extra persisted lookup table.
    fn rig_part_assets(&mut self, entry: &Entry, root_model: usize) -> Result<()> {
        let texture = format!("voxel_atlas:item/models/{}", entry.id);
        for (index, node) in entry.model.nodes.iter().enumerate() {
            let Some(cube) = node.kind.cube() else {
                continue;
            };
            let number = root_model + 1 + index;
            let value = crate::model::rig_part_model_json(&entry.model, cube, &texture);
            self.assets.insert(
                format!(
                    "assets/voxel_atlas/models/item/models/{}/part-{index}.json",
                    entry.id
                ),
                serde_json::to_vec_pretty(&value)?,
            );
            self.overrides.push(json!({
                "predicate": {"custom_model_data": number},
                "model": format!("voxel_atlas:item/models/{}/part-{index}", entry.id)
            }));
        }
        Ok(())
    }

    fn text_file(&mut self, entry: &Entry) -> Result<()> {
        let relative = super::normalize_path(&entry.identifier);
        ensure!(
            !relative.is_empty(),
            "“{}”缺少导出路径，例如 functions/init.mcfunction",
            entry.name
        );
        let relative = if super::file_label(&relative).contains('.') {
            relative
        } else {
            format!("{relative}.mcfunction")
        };
        ensure!(
            valid_datapack_path(&relative),
            "“{}”的导出路径只能使用小写字母、数字、下划线、连字符、点和斜线",
            entry.name
        );
        let path = format!("data/voxel_atlas/{relative}");
        ensure!(
            !self.files.contains_key(&path),
            "“{}”的导出路径与生成的文件冲突：{relative}",
            entry.name
        );
        self.files.insert(path, entry.text.clone().into_bytes());
        Ok(())
    }

    fn binding(
        &mut self,
        binding: &BlockBinding,
        entries: &HashMap<Uuid, &Entry>,
        models: &HashMap<Uuid, usize>,
        placed: Option<Uuid>,
        dispatch: &mut String,
    ) -> Result<()> {
        if minecraft::is_air(&binding.block) {
            return Ok(());
        }
        let [x, y, z] = binding.position;
        let position = format!("{x} {y} {z}");
        let id = binding.id;
        let simple = id.simple().to_string();
        let tag = format!("va_bind_{simple}");
        let base = binding
            .block
            .split('[')
            .next()
            .unwrap_or(&binding.block)
            .trim()
            .to_owned();
        ensure!(valid_identifier(&base), "方块绑定使用了无效的方块 ID");
        let label = format!("方块 {x} {y} {z}");
        let proxy = placed.map(|id| format!(
            "if block ~ ~ ~ minecraft:barrier if entity @e[type=minecraft:block_display,tag=va_rule_{},distance=..2]",
            id.simple()
        ));
        let preset = binding
            .preset
            .and_then(|preset| entries.get(&preset).copied());
        let trigger_calls = |kind: BlockEventKind| block_trigger_calls(entries, binding.id, kind);

        let mut click = String::new();
        if let Some(preset) = preset.filter(|entry| {
            matches!(entry.kind, Kind::Block | Kind::Script) && !entry.script.trim().is_empty()
        }) {
            click.push_str(&format!(
                "function voxel_atlas:scripts/{}/main\n",
                preset.id
            ));
        }
        if let Some(preset) = preset {
            click.push_str(&behavior_call(preset.behavior));
        }
        for call in trigger_calls(BlockEventKind::Click) {
            click.push_str(&call);
        }

        let mut tick = format!("tag @e[tag={tag},distance=..2] remove va_stale\n");
        if !click.is_empty() {
            let (min, max) = preset
                .filter(|entry| entry.kind == Kind::Block)
                .map_or(([0.; 3], [1.; 3]), |entry| {
                    (entry.block.collision_min, entry.block.collision_max)
                });
            let width = (max[0] - min[0]).max(max[2] - min[2]).max(0.02) + 0.045;
            let height = (max[1] - min[1]).max(0.02) + 0.04;
            let center_x = (min[0] + max[0]) * 0.5;
            let center_z = (min[2] + max[2]) * 0.5;
            tick.push_str(&format!(
                "execute unless entity @e[type=minecraft:interaction,tag={tag},distance=..2] run summon minecraft:interaction ~{center_x:.4} ~{:.4} ~{center_z:.4} {{width:{width:.4}f,height:{height:.4}f,response:1b,Tags:[\"va_bound\",\"{tag}\"]}}\n",
                min[1] - 0.02
            ));
            self.data_json(
                &format!("data/voxel_atlas/advancements/bindings/{id}.json"),
                &json!({
                    "criteria":{"click":{
                        "trigger":"minecraft:player_interacted_with_entity",
                        "conditions":{"entity":{"type":"minecraft:interaction","nbt":format!("{{Tags:[\"{tag}\"]}}")}}
                    }},
                    "rewards":{"function":format!("voxel_atlas:bindings/{id}/dispatch")}
                }),
            )?;
            let mut dispatch_click = format!(
                "advancement revoke @s only voxel_atlas:bindings/{id}\n\
                 execute in minecraft:overworld positioned {position} if block ~ ~ ~ {base} run function voxel_atlas:bindings/{id}/click\n"
            );
            if let Some(proxy) = &proxy {
                dispatch_click.push_str(&format!(
                    "execute in minecraft:overworld positioned {position} unless block ~ ~ ~ {base} {proxy} run function voxel_atlas:bindings/{id}/click\n"
                ));
            }
            self.function(&format!("bindings/{id}/dispatch"), dispatch_click);
            self.function(&format!("bindings/{id}/click"), click);
        }

        // 按钮、压力板：powered 属性的上升沿与下降沿。
        let press = trigger_calls(BlockEventKind::Press);
        let release = trigger_calls(BlockEventKind::Release);
        if !press.is_empty() || !release.is_empty() {
            let Some((pressed, _released)) = powered_states(&binding.block) else {
                bail!("{label} 的方块状态没有 powered 属性，无法检测按下 / 松开事件");
            };
            let flag = format!("va_prs_{simple}");
            let mut press_body = format!("summon minecraft:marker ~ ~ ~ {{Tags:[\"{flag}\"]}}\n");
            for call in press {
                press_body.push_str(&format!("execute as @p[distance=..8] run {call}"));
            }
            self.function(&format!("bindings/{id}/press"), press_body);
            let mut release_body = format!("kill @e[tag={flag}]\n");
            for call in release {
                release_body.push_str(&format!("execute as @p[distance=..8] run {call}"));
            }
            self.function(&format!("bindings/{id}/release"), release_body);
            tick.push_str(&format!(
                "execute if block ~ ~ ~ {pressed} unless entity @e[tag={flag},distance=..3] run function voxel_atlas:bindings/{id}/press\n"
            ));
            tick.push_str(&format!(
                "execute unless block ~ ~ ~ {pressed} if entity @e[tag={flag},distance=..3] run function voxel_atlas:bindings/{id}/release\n"
            ));
        }

        // 挖掘：方块不再是原方块时触发一次。
        let breaks = trigger_calls(BlockEventKind::Break);
        if !breaks.is_empty() {
            let flag = format!("va_brk_{simple}");
            let mut body = format!("summon minecraft:marker ~ ~ ~ {{Tags:[\"{flag}\"]}}\n");
            for call in breaks {
                body.push_str(&format!("execute as @p[distance=..16] run {call}"));
            }
            self.function(&format!("bindings/{id}/break"), body);
            let ignore_proxy = placed.map_or_else(String::new, |id| {
                format!(
                    " unless entity @e[type=minecraft:block_display,tag=va_rule_{},distance=..2]",
                    id.simple()
                )
            });
            tick.push_str(&format!(
                "execute unless block ~ ~ ~ {base}{ignore_proxy} unless entity @e[tag={flag},distance=..3] run function voxel_atlas:bindings/{id}/break\n"
            ));
        }

        if let Some(model) = preset.and_then(|entry| models.get(&entry.id).copied()) {
            tick.push_str(&format!(
                "execute unless entity @e[type=minecraft:item_display,tag={tag},distance=..2] positioned ~0.5 ~0.5 ~0.5 run {}\n",
                display(model, &format!("{tag}\",\"va_bound"))
            ));
        }

        self.function(&format!("bindings/{id}/tick"), tick);
        dispatch.push_str(&format!(
            "execute in minecraft:overworld if loaded {position} positioned {position} run function voxel_atlas:bindings/{id}/tick\n"
        ));
        Ok(())
    }

    fn region(&mut self, entry: &Entry) -> Result<()> {
        let id = entry.id;
        let simple = id.simple().to_string();
        let region = &entry.region;
        let (min, max) = region.bounds();
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        let filter = format!(
            "x={x0},dx={},y={y0},dy={},z={z0},dz={}",
            x1 - x0 + 1,
            y1 - y0 + 1,
            z1 - z0 + 1
        );
        let mut enter = format!("tag @s add va_in_{simple}\n");
        enter.push_str(&event_actions(
            &format!("{} 进入区域", entry.name),
            &region.enter,
        )?);
        if let Some(source) = self.script(
            &format!("regions/{id}/enter_code"),
            &entry.name,
            &region.enter_script,
        )? {
            enter.push_str(&format!("function voxel_atlas:{source}\n"));
        }
        self.function(&format!("regions/{id}/enter"), enter);

        let mut leave = format!("tag @s remove va_in_{simple}\n");
        leave.push_str(&event_actions(
            &format!("{} 离开区域", entry.name),
            &region.exit,
        )?);
        if let Some(source) = self.script(
            &format!("regions/{id}/leave_code"),
            &entry.name,
            &region.exit_script,
        )? {
            leave.push_str(&format!("function voxel_atlas:{source}\n"));
        }
        self.function(&format!("regions/{id}/leave"), leave);

        self.function(
            &format!("regions/{id}/tick"),
            format!(
                "execute as @a[{filter},tag=!va_in_{simple},distance=0..] at @s run function voxel_atlas:regions/{id}/enter\n\
                 execute as @a[tag=va_in_{simple}] unless entity @s[{filter},distance=0..] at @s run function voxel_atlas:regions/{id}/leave\n"
            ),
        );
        Ok(())
    }

    fn dialogue(&mut self, entry: &Entry, entries: &HashMap<Uuid, &Entry>) -> Result<()> {
        let id = entry.id;
        let simple = id.simple().to_string();
        let config = &entry.dialogue;
        let speaker = config.speaker(entry);
        let clauses = conditions(entry, entries)?;

        let mut start = String::new();
        if !config.locked.trim().is_empty() {
            for index in 0..clauses.len() {
                let mut line = String::from("execute ");
                for clause in &clauses[..index] {
                    line.push_str(&format!("if {clause} "));
                }
                line.push_str(&format!(
                    "unless {} run function voxel_atlas:dialogue/{id}/locked\n",
                    clauses[index]
                ));
                start.push_str(&line);
            }
            self.function(
                &format!("dialogue/{id}/locked"),
                format!("tellraw @s {}\n", chat(&speaker, &config.locked, "gray")),
            );
        }
        let guard: String = clauses
            .iter()
            .map(|clause| format!("if {clause} "))
            .collect();
        if config.once {
            start.push_str(&format!(
                "execute {guard}if entity @s[tag=va_seen_{simple}] run function voxel_atlas:dialogue/{id}/repeat\n"
            ));
            start.push_str(&format!(
                "execute {guard}unless entity @s[tag=va_seen_{simple}] run function voxel_atlas:dialogue/{id}/main\n"
            ));
            let repeat = if config.repeat.trim().is_empty() {
                String::new()
            } else {
                format!("tellraw @s {}\n", chat(&speaker, &config.repeat, "gray"))
            };
            self.function(&format!("dialogue/{id}/repeat"), repeat);
        } else {
            start.push_str(&format!(
                "execute {guard}run function voxel_atlas:dialogue/{id}/main\n"
            ));
        }
        self.function(&format!("dialogue/{id}/start"), start);

        let mut main = format!("tag @s add va_seen_{simple}\n");
        let mut choices = Vec::new();
        for (line_index, line) in config.lines.iter().enumerate() {
            main.push_str(&format!("tellraw @s {}\n", chat_line(&speaker, line)));
            for (option_index, option) in line.options.iter().enumerate() {
                let label = if option.label.trim().is_empty() {
                    format!("选项 {}", option_index + 1)
                } else {
                    option.label.clone()
                };
                let mut body = event_actions(&format!("{} 的选项", entry.name), &option.actions)?;
                if let Some(next) = option.next {
                    ensure!(
                        entries
                            .get(&next)
                            .is_some_and(|entry| entry.kind == Kind::Dialogue),
                        "“{}”的选项链接了不存在的剧情",
                        entry.name
                    );
                    body.push_str(&format!("function voxel_atlas:dialogue/{next}/start\n"));
                }
                if !body.is_empty() {
                    choices.push(choices::Choice {
                        label: super::component(&label),
                        path: format!("dialogue/{id}/option_{line_index}_{option_index}"),
                        body,
                    });
                }
            }
        }
        main.push_str(&self.choice_group(
            &format!("dialogue/{id}/choices"),
            choices,
            config.choice_display,
        )?);
        if let Some(next) = config.next {
            ensure!(
                entries
                    .get(&next)
                    .is_some_and(|entry| entry.kind == Kind::Dialogue),
                "“{}”的后续剧情不存在",
                entry.name
            );
            main.push_str(&format!("function voxel_atlas:dialogue/{next}/start\n"));
        }
        self.function(&format!("dialogue/{id}/main"), main);
        Ok(())
    }

    /// 人形生物：隐形盔甲架做锚点，item_display 展示皮肤模型，interaction 处理右键。
    fn humanoid(
        &mut self,
        entry: &Entry,
        model: usize,
        tag: &str,
        position: &str,
    ) -> Result<String> {
        let config = &entry.creature;
        super::skin::validate_pixels(&config.skin.pixels)
            .with_context(|| format!("“{}”还没有导入皮肤", entry.name))?;
        let name = snbt_string(&super::component(&entry.name).to_string());
        let mut body = format!(
            "summon minecraft:armor_stand {position} {{Invisible:1b,Marker:1b,NoGravity:1b,Invulnerable:1b,CustomName:{name},Tags:[\"{tag}\",\"va_npc\"]}}\n\
             summon minecraft:item_display {position} {{item:{{id:\"minecraft:paper\",Count:1b,tag:{{CustomModelData:{model}}}}},item_display:\"fixed\",Tags:[\"{tag}_view\"]}}\n"
        );
        if config.story_trigger() == StoryTrigger::Interact {
            body.push_str(&format!(
                "summon minecraft:interaction {position} {{width:0.9f,height:2f,response:1b,Tags:[\"{tag}_hit\"]}}\n"
            ));
        }
        Ok(body)
    }

    pub(super) fn write(self, project: &Path, meta: &Meta, cover: &Cover) -> Result<()> {
        let world = project.join("world");
        let pack = world.join("datapacks/voxel_atlas");
        fs::create_dir_all(&world)?;
        fs::create_dir_all(&pack)?;
        self.write_resources(&world)?;
        self.map_art.write(&world.join("data"))?;
        let manifest_path = pack.join("atlas_generated.json");
        let previous: Vec<String> = fs::read(&manifest_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for (name, bytes) in &self.files {
            minecraft::atomic_write(&pack.join(name), bytes)?;
        }
        for name in previous {
            if !self.files.contains_key(&name)
                && name.starts_with("data/voxel_atlas/")
                && Path::new(&name)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                && !name.contains('\\')
            {
                remove_file(&pack.join(name))?;
            }
        }
        minecraft::atomic_write(
            &manifest_path,
            &serde_json::to_vec(&self.files.keys().collect::<Vec<_>>())?,
        )?;
        match cover {
            Cover::Keep => {}
            Cover::Replace(bytes) => minecraft::atomic_write(&world.join("icon.png"), bytes)?,
            Cover::Remove => remove_file(&world.join("icon.png"))?,
        }
        minecraft::save_level(&world, &super::legacy(&meta.details.name))?;
        let serialized = serde_json::to_vec_pretty(meta)?;
        minecraft::atomic_write(&world.join(super::INFO), &serialized)?;
        minecraft::atomic_write(&project.join("project.json"), &serialized)
    }

    pub(super) fn write_resources(&self, world: &Path) -> Result<()> {
        let path = world.join("resources.zip");
        let existing = match File::open(&path) {
            Ok(file) => {
                Some(ZipArchive::new(file).context("无法读取原有世界资源包 resources.zip")?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let has_atlas = existing.as_ref().is_some_and(|pack| {
            pack.index_for_name("assets/voxel_atlas/atlas_generated.json")
                .is_some()
        });
        if self.assets.is_empty() && !has_atlas {
            return Ok(());
        }
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut assets = self.assets.clone();
        let mut carrier_models: BTreeMap<String, Value> = BTreeMap::new();
        let mut output = tempfile::NamedTempFile::new_in(world)?;
        {
            let mut zip = ZipWriter::new(output.as_file_mut());
            let mut has_header = false;
            if let Some(mut existing) = existing {
                for index in 0..existing.len() {
                    let mut file = existing.by_index(index)?;
                    if file.is_dir() {
                        continue;
                    }
                    let name = file.name().to_owned();
                    if has_atlas && name.starts_with("assets/voxel_atlas/") {
                        continue;
                    }
                    let carrier = name
                        .strip_prefix("assets/minecraft/models/item/")
                        .and_then(|name| name.strip_suffix(".json"))
                        .filter(|carrier| items::CARRIERS.contains(carrier));
                    if let Some(carrier) = carrier {
                        let mut bytes = Vec::new();
                        file.read_to_end(&mut bytes)?;
                        let model = serde_json::from_slice(&bytes)
                            .with_context(|| format!("原资源包中 {name} 格式无效"))?;
                        carrier_models.insert(carrier.to_owned(), model);
                    } else {
                        has_header |= name == "pack.mcmeta";
                        zip.start_file(
                            name,
                            options.large_file(file.size() >= u64::from(u32::MAX)),
                        )?;
                        io::copy(&mut file, &mut zip)?;
                    }
                }
            }
            if !has_header {
                assets.insert(
                    "pack.mcmeta".into(),
                    serde_json::to_vec(&json!({
                        "pack":{"pack_format":13,"description":"Voxel Atlas 地图材质"}
                    }))?,
                );
            }
            for &carrier in items::CARRIERS {
                let parent = match carrier {
                    "carrot_on_a_stick" => "handheld_rod",
                    "wooden_sword" => "handheld",
                    _ => "generated",
                };
                let original = json!({"parent":format!("minecraft:item/{parent}"),
                    "textures":{"layer0":format!("minecraft:item/{carrier}")}});
                let mut model = carrier_models
                    .remove(carrier)
                    .unwrap_or_else(|| original.clone());
                let mut overrides = model["overrides"].as_array().cloned().unwrap_or_default();
                overrides.retain(|item| {
                    !item["model"].as_str().is_some_and(|path| {
                        path.starts_with("voxel_atlas:item/blocks/")
                            || path.starts_with("voxel_atlas:skins/")
                            || path.starts_with("voxel_atlas:item/items/")
                            || path.starts_with("voxel_atlas:item/models/")
                    })
                });
                let mut generated = if carrier == "paper" {
                    self.overrides.clone()
                } else {
                    self.item_overrides
                        .get(carrier)
                        .cloned()
                        .unwrap_or_default()
                };
                generated.sort_by_key(|value| value["predicate"]["custom_model_data"].as_u64());
                overrides.extend(generated);
                if overrides.is_empty() {
                    model
                        .as_object_mut()
                        .context("原物品模型必须是 JSON 对象")?
                        .remove("overrides");
                } else {
                    model["overrides"] = json!(overrides);
                }
                if model != original {
                    assets.insert(
                        format!("assets/minecraft/models/item/{carrier}.json"),
                        serde_json::to_vec_pretty(&model)?,
                    );
                }
            }
            assets.insert(
                "assets/voxel_atlas/atlas_generated.json".into(),
                b"{}".to_vec(),
            );
            for (name, bytes) in assets {
                zip.start_file(name, options)?;
                zip.write_all(&bytes)?;
            }
            zip.finish()?;
        }
        output.as_file().sync_all()?;
        output.persist(path)?;
        Ok(())
    }
}

fn event_actions(label: &str, actions: &[Action]) -> Result<String> {
    let mut body = String::new();
    for (index, action) in actions.iter().enumerate() {
        action
            .validate()
            .with_context(|| format!("{label} 的第 {} 个动作无效", index + 1))?;
        for command in action.commands() {
            body.push_str(&command);
            body.push('\n');
        }
    }
    Ok(body)
}

/// 剧情（或区域）的触发条件，返回可以接在 `if` 后面的子句。
fn conditions(entry: &Entry, entries: &HashMap<Uuid, &Entry>) -> Result<Vec<String>> {
    let condition: &Condition = &entry.dialogue.condition;
    let mut clauses = Vec::new();
    if !condition.item.trim().is_empty() {
        let item = condition
            .item
            .split('[')
            .next()
            .unwrap_or(&condition.item)
            .trim();
        ensure!(
            valid_identifier(item),
            "“{}”要求的物品 ID 无效：{}",
            entry.name,
            condition.item
        );
        // 1.19.4 的 data 条件只能判断“是否持有”，读不到数量。
        clauses.push(format!("data entity @s Inventory[{{id:\"{item}\"}}]"));
    }
    if !condition.variable.trim().is_empty() {
        let name = condition.variable.trim();
        ensure!(
            valid_score(name),
            "“{}”的变量名只能包含小写字母、数字、下划线和连字符",
            entry.name
        );
        let value = condition.value;
        let range = match condition.compare {
            Compare::AtLeast => format!("{value}.."),
            Compare::AtMost => format!("..{value}"),
            Compare::Equal => format!("{value}..{value}"),
        };
        clauses.push(format!("score @s {name} matches {range}"));
    }
    if let Some(story) = condition.story {
        ensure!(
            entries
                .get(&story)
                .is_some_and(|entry| entry.kind == Kind::Dialogue),
            "“{}”的前置剧情不存在",
            entry.name
        );
        clauses.push(format!("entity @s[tag=va_seen_{}]", story.simple()));
    }
    Ok(clauses)
}

fn chat(speaker: &str, text: &str, fallback: &str) -> Value {
    let mut parts = vec![json!({"text": "<", "color": "gray"})];
    parts.extend(text_json(speaker, Some("gold")));
    parts.push(json!({"text": "> ", "color": "gray"}));
    parts.extend(text_json(text, Some(fallback)));
    Value::Array(parts)
}

fn with_annotation(mut component: Value, note: Option<&str>) -> Value {
    if let Some(note) = note {
        component["hoverEvent"] = json!({"action":"show_text", "contents":{"text":note}});
        component["underlined"] = json!(true);
    }
    component
}

fn chat_line(speaker: &str, line: &super::DialogueLine) -> Value {
    if line.annotations.is_empty() {
        return chat(speaker, &line.text, "white");
    }
    // Translate the selected editor ranges to visible spans while keeping legacy colors.
    let mut from = 0;
    let mut ranges = Vec::new();
    for (span, note) in super::annotated_segments(&line.text, &line.annotations) {
        let to = from + span.len();
        if let Some(note) = note {
            ranges.push(super::StoryAnnotation {
                start: super::plain(&line.text[..from]).chars().count(),
                end: super::plain(&line.text[..to]).chars().count(),
                note: note.to_owned(),
            });
        }
        from = to;
    }
    let Value::Array(mut result) = chat(speaker, "", "white") else {
        unreachable!()
    };
    let mut offset = 0;
    for component in text_json(&line.text, Some("white")) {
        let text = component["text"].as_str().unwrap_or_default();
        let len = text.chars().count();
        let local: Vec<_> = ranges
            .iter()
            .filter(|note| note.start < offset + len && note.end > offset)
            .map(|note| super::StoryAnnotation {
                start: note.start.saturating_sub(offset),
                end: (note.end - offset).min(len),
                note: note.note.clone(),
            })
            .collect();
        for (fragment, note) in super::annotated_segments(text, &local) {
            let mut fragment_component = component.clone();
            fragment_component["text"] = json!(fragment);
            result.push(with_annotation(fragment_component, note));
        }
        offset += len;
    }
    Value::Array(result)
}

fn powered_states(state: &str) -> Option<(String, String)> {
    let (id, props) = state.split_once('[')?;
    let props = props.trim_end_matches(']');
    let mut values = Vec::new();
    let mut found = false;
    for pair in props.split(',') {
        let (key, value) = pair.split_once('=')?;
        let key = key.trim().to_owned();
        if key == "powered" {
            found = true;
        }
        values.push((key, value.trim().to_owned()));
    }
    if !found {
        return None;
    }
    let render = |target: &str| {
        let rendered: Vec<String> = values
            .iter()
            .map(|(key, value)| {
                if key == "powered" {
                    format!("powered={target}")
                } else {
                    format!("{key}={value}")
                }
            })
            .collect();
        format!("{id}[{}]", rendered.join(","))
    };
    Some((render("true"), render("false")))
}

fn valid_datapack_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        !segment.is_empty()
            && segment.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
            })
    })
}

fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn validate_block(entry: &Entry) -> Result<()> {
    let block = &entry.block;
    ensure!(
        valid_identifier(&entry.identifier),
        "“{}”的方块 ID 无效",
        entry.name
    );
    ensure!(
        block.hardness.is_finite() && block.hardness >= 0.,
        "“{}”的硬度无效",
        entry.name
    );
    ensure!(
        block.diggable || !block.gravity,
        "“{}”的重力载体必须可挖掘",
        entry.name
    );
    for (min, max) in block.collision_min.into_iter().zip(block.collision_max) {
        ensure!(
            (0.0..=1.0).contains(&min) && (min..=1.0).contains(&max),
            "“{}”的交互范围须在 0 到 1 方块内",
            entry.name
        );
    }
    Ok(())
}

fn display(model: usize, tags: &str) -> String {
    format!("summon minecraft:item_display ~ ~ ~ {{item:{{id:\"minecraft:paper\",Count:1b,tag:{{CustomModelData:{model}}}}},item_display:\"fixed\",Tags:[\"{tags}\"]}}")
}

fn snbt_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn creature(
    entry: &Entry,
    tag: &str,
    no_ai: bool,
    npc: bool,
    position: &str,
    source: Option<&str>,
    custom_model: Option<usize>,
) -> Result<String> {
    let mob = &entry.creature;
    let model = if mob.model.is_empty() {
        &entry.identifier
    } else {
        &mob.model
    };
    ensure!(
        valid_identifier(model),
        "“{}”的原版生物模型 ID 无效",
        entry.name
    );
    let ai_entity =
        custom_model.and_then(|_| mob.pathfinding.map(super::CreaturePathfinding::entity));
    if let Some(entity) = ai_entity {
        ensure!(
            valid_identifier(entity),
            "“{}”的寻路逻辑实体 ID 无效",
            entry.name
        );
    }
    let spawn_entity = ai_entity.unwrap_or(model);
    ensure!(
        (0.5..=1024.).contains(&mob.health) && (0.25..=3.).contains(&mob.scale),
        "“{}”的生命值或模型尺寸无效",
        entry.name
    );
    let role = match mob.role {
        CreatureRole::Friendly => "friendly",
        CreatureRole::Neutral => "neutral",
        CreatureRole::Hostile => "hostile",
    };
    let name = snbt_string(&super::component(&entry.name).to_string());
    let mut tags = vec![
        tag.to_owned(),
        format!("va_{role}"),
        "va_new_mob".to_owned(),
    ];
    if npc {
        tags.push("va_npc".into());
    }
    let tags = tags
        .iter()
        .map(|tag| format!("\"{tag}\""))
        .collect::<Vec<_>>()
        .join(",");
    let mut parts = Vec::new();
    for part in &mob.parts {
        ensure!(
            valid_identifier(&part.block)
                && part.origin.iter().all(|value| value.is_finite())
                && part.size.iter().all(|value| (0.05..=2.0).contains(value)),
            "“{}”的模型部件无效",
            entry.name
        );
        let [x, y, z] = part.origin.map(|value| value * mob.scale);
        let [sx, sy, sz] = part.size.map(|value| value * mob.scale);
        parts.push(format!(
            "{{id:\"minecraft:block_display\",block_state:{{Name:\"{}\"}},transformation:{{translation:[{x:.4}f,{y:.4}f,{z:.4}f],scale:[{sx:.4}f,{sy:.4}f,{sz:.4}f],left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f]}},Tags:[\"{tag}_part\"]}}", part.block
        ));
    }
    if let Some(model) = custom_model {
        let scale = mob.scale;
        parts.push(format!("{{id:\"minecraft:item_display\",item:{{id:\"minecraft:paper\",Count:1b,tag:{{CustomModelData:{model}}}}},item_display:\"fixed\",transformation:{{translation:[0f,0f,0f],scale:[{scale:.4}f,{scale:.4}f,{scale:.4}f],left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f]}},Tags:[\"va_model_{}\",\"{tag}_part\"]}}", entry.id.simple()));
    }
    let mut extra = String::new();
    if custom_model.is_some() {
        extra.push_str("Invisible:1b,");
    }
    if no_ai {
        extra.push_str("NoAI:1b,NoGravity:1b,");
    }
    if npc {
        extra.push_str("Invulnerable:1b,PersistenceRequired:1b,");
    }
    let health = mob.health;
    let mut command = format!(
        "summon {spawn_entity} {position} {{{extra}CustomName:{name},Health:{health}f,Attributes:[{{Name:\"minecraft:generic.max_health\",Base:{health}d}}],Tags:[{tags}],Passengers:[{}]}}\n",
        parts.join(",")
    );
    if let Some(source) = source {
        command.push_str(&format!("execute as @e[tag={tag},tag=va_new_mob,sort=nearest,limit=1,distance=..2] at @s run function voxel_atlas:{source}\n"));
    }
    command.push_str(&format!(
        "tag @e[tag={tag},tag=va_new_mob,distance=..2] remove va_new_mob\n"
    ));
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(state: &str, kinds: &[BlockEventKind]) -> BlockBinding {
        BlockBinding {
            id: Uuid::nil(),
            position: [0, 64, 0],
            block: state.into(),
            preset: None,
            script: String::new(),
            events: kinds
                .iter()
                .map(|kind| BlockEvent {
                    kind: *kind,
                    actions: vec![Action::message()],
                    script: String::new(),
                })
                .collect(),
        }
    }

    fn pack_of(binding: BlockBinding) -> Result<Pack> {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "测试".into();
        meta.bindings.push(binding);
        meta.migrate_block_events_to_graphs();
        build(&meta, Path::new("."))
    }

    #[test]
    fn rig_parts_get_contiguous_model_numbers_and_shared_atlas_assets() -> Result<()> {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "骨架资源".into();
        let mut creature = Entry::new(Kind::Creature, "双立方体生物", "minecraft:pig");
        creature.model.enabled = true;
        creature.model.nodes.push(crate::model::ModelNode::cube(
            "测试立方体".into(),
            crate::model::CubeNode {
                from: [3.0, 0.0, 3.0],
                to: [6.0, 4.0, 6.0],
                origin: [4.5, 2.0, 4.5],
                ..Default::default()
            },
            None,
        ));
        let id = creature.id;
        meta.entries.push(creature);
        let pack = build(&meta, Path::new("."))?;
        let root = MODEL_MODEL_BASE;
        for index in 0..2 {
            let key = format!("assets/voxel_atlas/models/item/models/{id}/part-{index}.json");
            assert!(pack.assets.contains_key(&key), "missing {key}");
            let json: Value = serde_json::from_slice(&pack.assets[&key])?;
            assert_eq!(json["elements"].as_array().unwrap().len(), 1);
            assert!(json["textures"]["model"]
                .as_str()
                .unwrap()
                .ends_with(&id.to_string()));
        }
        for number in [root + 1, root + 2] {
            assert!(pack.overrides.iter().any(|entry| {
                entry["predicate"]["custom_model_data"] == number
                    && entry["model"]
                        .as_str()
                        .is_some_and(|model| model.contains("/part-"))
            }));
        }
        Ok(())
    }

    #[test]
    fn model_part_tracks_emit_plus_pose_and_hide_restore_commands() -> Result<()> {
        use crate::project::{
            AnimationConfig, AnimationPreset, AnimationTimeline, AnimationTrack, Keyframe,
        };
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "骨架运动".into();
        let mut creature = Entry::new(Kind::Creature, "步态测试", "minecraft:pig");
        creature.creature.kind = CreatureKind::Animal;
        creature.model.enabled = true;
        creature.model.nodes.clear();
        let bone = crate::model::ModelNode::group("腿部".into(), None);
        let bone_id = bone.id;
        let first = crate::model::CubeNode {
            origin: [8.0, 8.0, 8.0],
            ..Default::default()
        };
        let cube_node = crate::model::ModelNode::cube("左腿".into(), first, Some(bone_id));
        let cube_id = cube_node.id;
        creature.model.nodes = vec![bone, cube_node];
        let owner = creature.id;
        let root = AnimationTrack::new(
            "root",
            crate::project::AnimationSubject::Project(owner),
            None,
        );
        let mut bone_track = AnimationTrack::new(
            "腿部",
            crate::project::AnimationSubject::Project(owner),
            Some(root.id),
        );
        bone_track.model_part = Some(bone_id);
        bone_track.offset = [0.5, 0.5, 0.5];
        let mut cube_track = AnimationTrack::new(
            "左腿",
            crate::project::AnimationSubject::Project(owner),
            Some(bone_track.id),
        );
        cube_track.model_part = Some(cube_id);
        cube_track.offset = [0.0, 0.0, 0.0];
        let preset_id = Uuid::new_v4();
        let mut animation = AnimationConfig::default();
        animation.timeline = Some(AnimationTimeline {
            tracks: vec![root, bone_track, cube_track.clone()],
            ..Default::default()
        });
        animation.keyframes.push(Keyframe {
            actor: Some(cube_track.id),
            tick: 0,
            roll: 30.0,
            ..Default::default()
        });
        creature.animation_presets.push(AnimationPreset {
            id: preset_id,
            name: "测试动作".into(),
            animation,
        });
        meta.entries.push(creature);
        let pack = build(&meta, Path::new("."))?;
        let prefix = format!("data/voxel_atlas/functions/animations/{preset_id}");
        let start = std::str::from_utf8(&pack.files[&format!("{prefix}/start.mcfunction")])?;
        let pose0 = std::str::from_utf8(&pack.files[&format!("{prefix}/pose_0.mcfunction")])?;
        let part_number = MODEL_MODEL_BASE + 1 + 1;
        assert!(
            start.contains(&format!("CustomModelData:{part_number}")),
            "start:\n{start}"
        );
        assert!(
            start.contains(&format!("va_model_{}", owner.simple())),
            "start:\n{start}"
        );
        assert!(
            start.contains("scale:[1.0000f,1.0000f,1.0000f],left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f]"),
            "root display passenger must carry a complete display transformation:\n{start}"
        );
        assert!(
            start.contains("item set value {id:\"minecraft:air\",Count:1b}"),
            "start:\n{start}"
        );
        let spawned = start
            .find(&format!("CustomModelData:{part_number}"))
            .expect("part summon");
        let hidden = start
            .find("item set value {id:\"minecraft:air\",Count:1b}")
            .expect("root hide");
        let posed = start.find("pose_0").expect("initial pose");
        assert!(
            spawned < hidden && hidden < posed,
            "root must be hidden after spawning it and before posing parts:\n{start}"
        );
        assert!(start.contains(&format!("voxel_atlas:animations/{preset_id}/pose_0")));
        assert!(
            pose0.contains("type=minecraft:item_display"),
            "pose0:\n{pose0}"
        );
        assert!(pose0.contains("left_rotation:["), "pose0:\n{pose0}");
        assert!(
            pose0.contains("left_rotation:[0.000000f,0.000000f,0.258819f,0.965926f]"),
            "roll 30 degrees must become the actual Z quaternion:\n{pose0}"
        );
        assert!(
            pose0.contains("scale:[1.00000f,1.00000f,1.00000f]"),
            "pose0:\n{pose0}"
        );
        assert!(
            pose0.contains("tp @e[type=minecraft:item_display"),
            "pose0:\n{pose0}"
        );
        let end = std::str::from_utf8(&pack.files[&format!("{prefix}/end.mcfunction")])?;
        assert!(
            end.contains(&format!(
                "type=minecraft:item_display,tag=va_model_{}",
                owner.simple()
            )),
            "end:\n{end}"
        );
        assert!(
            end.contains(&format!("CustomModelData:{MODEL_MODEL_BASE}")),
            "end:\n{end}"
        );
        assert!(end.contains("kill @e[tag=va_track_"), "end:\n{end}");
        Ok(())
    }

    #[test]
    fn story_nodes_emit_chat_options_and_followups() {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "剧情测试".into();
        let mut guide = Entry::new(Kind::Creature, "向导", "minecraft:villager");
        guide.creature.kind = CreatureKind::Animal;
        guide.creature.model = "minecraft:villager".into();
        let guide_id = guide.id;
        meta.entries.push(guide);
        let mut node = StoryNode {
            id: Uuid::nil(),
            name: "任务".into(),
            actor: Some(guide_id),
            ..StoryNode::default()
        };
        let mut option = StoryField {
            id: Uuid::from_u128(1),
            kind: FieldKind::Option,
            text: "接受任务".into(),
            ..StoryField::default()
        };
        option.option_commands.push("say accepted".into());
        option.children.push(StoryField {
            text: "谢谢".into(),
            color: "green".into(),
            bold: true,
            ..StoryField::default()
        });
        option.out = Some(Uuid::from_u128(2));
        node.fields.push(StoryField {
            text: "你好".into(),
            underline: true,
            spacing: 10.,
            ..StoryField::default()
        });
        node.fields.push(option);
        node.items.push("minecraft:bread 2".into());
        node.commands.push("say start".into());
        node.goal = Some(StoryGoal {
            kind: GoalKind::Item,
            target: "minecraft:bread".into(),
            count: 3,
            message: "拿到面包".into(),
        });
        node.next = Some(Uuid::from_u128(2));
        meta.stories.push(node);
        let pack = build(&meta, Path::new(".")).unwrap();
        let entry = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/stories/{}.mcfunction",
                    Uuid::nil()
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(entry.contains("tellraw @s"), "{entry}");
        assert!(entry.contains("<向导> : "), "{entry}");
        assert!(entry.contains("你好"), "{entry}");
        assert!(entry.contains("/choices/open"), "{entry}");
        assert!(entry.contains("give @s minecraft:bread 2"), "{entry}");
        assert!(entry.contains("say start"), "{entry}");
        assert!(entry.contains("va_story 1"), "{entry}");
        let option_fn = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/stories/{}/opt_{}/selected.mcfunction",
                    Uuid::nil(),
                    Uuid::from_u128(1).simple()
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(option_fn.contains("say accepted"), "{option_fn}");
        assert!(option_fn.contains("tellraw @s"), "{option_fn}");
        assert!(pack.files.contains_key(&format!(
            "data/voxel_atlas/functions/stories/{}/goal.mcfunction",
            Uuid::nil()
        )));
        assert!(pack.files.contains_key(&format!(
            "data/voxel_atlas/functions/stories/{}/goal_done.mcfunction",
            Uuid::nil()
        )));
        let tick = String::from_utf8(
            pack.files
                .get("data/voxel_atlas/functions/stories/tick.mcfunction")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(
            tick.contains(&format!("stories/{}/goal", Uuid::nil())),
            "{tick}"
        );
    }

    #[test]
    fn story_field_reads_old_single_command() {
        let field: StoryField = serde_json::from_str(
            r#"{"id":"00000000-0000-0000-0000-000000000001","kind":"text","text":"旧文本","command":"say hi"}"#,
        )
        .unwrap();
        assert_eq!(field.commands, vec!["say hi".to_owned()]);
        let empty: StoryField = serde_json::from_str(
            r#"{"id":"00000000-0000-0000-0000-000000000002","kind":"text","text":"没有命令"}"#,
        )
        .unwrap();
        assert!(empty.commands.is_empty());
    }

    #[test]
    fn creature_movement_and_look_at_player_export() {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "生物行为测试".into();
        let mut pig = Entry::new(Kind::Creature, "猪", "minecraft:pig");
        pig.creature.kind = CreatureKind::Animal;
        pig.creature.model = "minecraft:pig".into();
        pig.creature.spawn = Some([0, 65, 0]);
        pig.creature.movable = false;
        pig.creature.look_at_player = true;
        pig.creature.look_distance = 12.5;
        let id = pig.id;
        meta.entries.push(pig);
        let pack = build(&meta, Path::new(".")).unwrap();
        let spawn = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/creatures/{id}/spawn.mcfunction"
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(spawn.contains("NoAI:1b"), "{spawn}");
        let tick = String::from_utf8(
            pack.files
                .get("data/voxel_atlas/functions/creatures/tick.mcfunction")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(tick.contains("anchored eyes facing entity @p[gamemode=!spectator,distance=..12.5] eyes run tp @s ~ ~ ~ ~ ~"), "{tick}");
        assert!(
            tick.contains(&format!("tag=va_npc_{}", id.simple())),
            "{tick}"
        );
    }

    #[test]
    fn chat_lines_keep_the_speaker_and_the_actionbar_limits_choices_to_twenty() {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "聊天测试".into();
        let mut node = StoryNode {
            id: Uuid::nil(),
            name: "对话".into(),
            ..StoryNode::default()
        };
        for index in 1..=2 {
            node.fields.push(StoryField {
                text: format!("第{index}行"),
                ..StoryField::default()
            });
        }
        for index in 1..=25 {
            let mut option = StoryField {
                kind: FieldKind::Option,
                text: format!("选项{index}"),
                ..StoryField::default()
            };
            option.commands.push("say ignored".into());
            node.fields.push(option);
        }
        meta.stories.push(node);
        let pack = build(&meta, Path::new(".")).unwrap();
        let entry = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/stories/{}.mcfunction",
                    Uuid::nil()
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(entry.contains("<对话> : "), "{entry}");
        assert!(
            entry.contains("第1行") && entry.contains("第2行"),
            "{entry}"
        );
        let show = std::str::from_utf8(
            &pack.files[&format!(
                "{FUNCTIONS}/stories/{}/choices/show.mcfunction",
                Uuid::nil()
            )],
        )
        .unwrap();
        assert!(show.contains("选项1") && show.contains("选项20"), "{show}");
        assert!(!show.contains("选项21"), "{show}");
        assert!(!entry.contains("选项1"), "{entry}");
        assert!(entry.contains("\\n"), "{entry}");
    }

    #[test]
    fn button_events_use_powered_edges() {
        let mut pack = pack_of(binding(
            "minecraft:oak_button[powered=false,facing=north]",
            &[BlockEventKind::Press, BlockEventKind::Release],
        ))
        .unwrap();
        let tick = String::from_utf8(
            pack.files
                .remove("data/voxel_atlas/functions/bindings/00000000-0000-0000-0000-000000000000/tick.mcfunction")
                .unwrap(),
        )
        .unwrap();
        assert!(tick.contains("minecraft:oak_button[powered=true,facing=north]"));
        assert!(tick.contains("va_prs_0000000000000000"));
        let press = String::from_utf8(
            pack.files
                .remove("data/voxel_atlas/functions/bindings/00000000-0000-0000-0000-000000000000/press.mcfunction")
                .unwrap(),
        )
        .unwrap();
        assert!(press.contains("summon minecraft:marker"));
        assert!(
            press.contains("execute as @p[distance=..8] run function voxel_atlas:logic/"),
            "tick 触发的事件要补一个执行者，否则 @s 动作会静默失败"
        );
        assert!(pack.files.iter().any(|(name, body)| {
            name.contains("/logic/") && String::from_utf8_lossy(body).contains("tellraw @s")
        }));
        let dispatch = String::from_utf8(
            pack.files
                .remove("data/voxel_atlas/functions/bindings/loop.mcfunction")
                .unwrap(),
        )
        .unwrap();
        assert!(dispatch.contains("if loaded 0 64 0"));
    }

    #[test]
    fn break_events_only_fire_once_per_removal() {
        let pack = pack_of(binding("minecraft:stone", &[BlockEventKind::Break])).unwrap();
        let tick = String::from_utf8(
            pack.files
                .get("data/voxel_atlas/functions/bindings/00000000-0000-0000-0000-000000000000/tick.mcfunction")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(tick.contains("unless block ~ ~ ~ minecraft:stone"));
        assert!(tick.contains("va_brk_0000000000000000"));
    }

    #[test]
    fn press_without_powered_state_fails_loudly() {
        let result = pack_of(binding("minecraft:stone", &[BlockEventKind::Press]));
        assert!(result.is_err());
    }

    #[test]
    fn bindings_on_air_are_skipped() {
        let pack = pack_of(binding("minecraft:air", &[BlockEventKind::Click])).unwrap();
        assert!(!pack
            .files
            .keys()
            .any(|name| name.contains("/bindings/00000000")));
    }

    #[test]
    fn dialogue_puts_the_speaker_in_angle_brackets() {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "测试".into();
        let mut entry = Entry::new(Kind::Dialogue, "向导", "");
        entry.dialogue.speaker = "向导".into();
        entry.dialogue.lines = vec![super::super::DialogueLine {
            annotations: Vec::new(),
            text: "&a欢迎来到村庄。".into(),
            options: vec![super::super::DialogueOption {
                label: "接受任务".into(),
                next: None,
                actions: vec![Action::give()],
            }],
        }];
        meta.entries.push(entry);
        let pack = build(&meta, Path::new(".")).unwrap();
        let main = pack
            .files
            .iter()
            .find(|(name, _)| name.contains("/dialogue/") && name.ends_with("/main.mcfunction"))
            .and_then(|(_, bytes)| String::from_utf8(bytes.clone()).ok())
            .unwrap();
        assert!(main.contains("\"<\""));
        assert!(main.contains("向导"));
        assert!(main.contains("/choices/open"));
        assert!(main.contains("\"green\""), "&a 应被编译成绿色");
    }

    #[test]
    fn a_selection_consumes_siblings_before_effects_and_opens_child_choices() {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "Choices".into();
        let child = StoryField {
            kind: FieldKind::Option,
            text: "继续".into(),
            ..Default::default()
        };
        let left = StoryField {
            kind: FieldKind::Option,
            text: "左".into(),
            children: vec![child],
            option_commands: vec!["give @s minecraft:diamond".into()],
            ..Default::default()
        };
        let right = StoryField {
            kind: FieldKind::Option,
            text: "右".into(),
            ..Default::default()
        };
        let mut node = StoryNode::default();
        let root = format!("stories/{}", node.id);
        let left_path = format!("{root}/opt_{}", left.id.simple());
        let right_path = format!("{root}/opt_{}", right.id.simple());
        node.fields.extend([left, right]);
        meta.stories.push(node);
        let pack = build(&meta, Path::new(".")).unwrap();
        let read = |path| {
            std::str::from_utf8(&pack.files[&format!("{FUNCTIONS}/{path}.mcfunction")]).unwrap()
        };
        let left_guard = read(left_path.clone());
        let right_guard = read(right_path);
        let tag = left_guard
            .split("tag=!")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap();
        assert!(right_guard.contains(tag));
        let chosen = read(format!("{left_path}/selected"));
        assert!(chosen.starts_with(&format!(
            "tag @s add {tag}\nscoreboard players reset @s va_choice\n"
        )));
        let clear = chosen.find("title @s actionbar {\"text\":\"\"}").unwrap();
        let effect = chosen.find("give @s").unwrap();
        assert!(clear < effect);
        assert!(chosen.contains(&format!("{left_path}/choices/open")));
        assert!(!left_guard.contains("give @s"));
        assert!(read("choices/tick".into()).contains("execute as @a[scores={va_choice="));
    }

    #[test]
    fn chat_choices_bind_unique_clicks_to_the_current_group_and_export_hover_notes() {
        let mut meta = Meta::new(super::super::Details {
            name: "剧情".into(),
            ..Default::default()
        });
        let option = StoryField {
            kind: FieldKind::Option,
            text: "继续".into(),
            option_commands: vec!["give @s minecraft:bread".into()],
            ..Default::default()
        };
        let first = StoryNode {
            choice_display: super::super::ChoiceDisplay::Chat,
            fields: vec![
                StoryField {
                    text: "去旧城门等我".into(),
                    annotations: vec![super::super::StoryAnnotation {
                        start: 1,
                        end: 4,
                        note: "村子北边的门".into(),
                    }],
                    ..Default::default()
                },
                option.clone(),
            ],
            ..Default::default()
        };
        let second = StoryNode {
            choice_display: super::super::ChoiceDisplay::Chat,
            fields: vec![option.clone()],
            ..Default::default()
        };
        let root = format!("stories/{}", first.id);
        let second_root = format!("stories/{}", second.id);
        meta.stories.extend([first, second]);
        let pack = build(&meta, Path::new(".")).unwrap();
        let read = |name: &str| {
            std::str::from_utf8(&pack.files[&format!("{FUNCTIONS}/{name}.mcfunction")]).unwrap()
        };
        let code = |root: &str| {
            let show = read(&format!("{root}/choices/show"));
            let button: Value = serde_json::from_str(
                show.lines()
                    .next()
                    .unwrap()
                    .strip_prefix("tellraw @s ")
                    .unwrap(),
            )
            .unwrap();
            button["clickEvent"]["value"]
                .as_str()
                .unwrap()
                .split_whitespace()
                .last()
                .unwrap()
                .parse::<i32>()
                .unwrap()
        };
        let old = code(&root);
        let current = code(&second_root);
        assert_ne!(old, current);
        let second = read(&format!("{second_root}/choices/confirm"));
        assert!(second.contains(&format!("va_chat_pick matches {current}")));
        assert!(!second.contains(&format!("va_chat_pick matches {old} ")));
        let branch = format!("{root}/opt_{}", option.id.simple());
        assert!(read(&branch).contains("tag=!va_done_"));
        let selected = read(&format!("{branch}/selected"));
        assert!(
            selected
                .find("scoreboard players reset @s va_chat_pick")
                .unwrap()
                < selected.find("give @s").unwrap()
        );
        assert!(read("load").contains("scoreboard objectives add va_chat_pick trigger"));
        let line = read(&root)
            .lines()
            .next()
            .unwrap()
            .strip_prefix("tellraw @s ")
            .unwrap();
        let components: Vec<Value> = serde_json::from_str(line).unwrap();
        let annotated = components
            .iter()
            .find(|component| component["text"] == "旧城门")
            .unwrap();
        assert_eq!(annotated["hoverEvent"]["contents"]["text"], "村子北边的门");
        assert!(components
            .iter()
            .filter(|component| component["text"] != "旧城门")
            .all(|component| component.get("hoverEvent").is_none()));
    }

    fn sample_project() -> Meta {
        let mut meta = Meta::new(super::super::Details::default());
        meta.details.name = "完整测试".into();

        let mut block = Entry::new(Kind::Block, "按钮", "minecraft:oak_button");
        block.block.state.insert("powered".into(), "false".into());
        block.script = "say preset".into();
        let block_id = block.id;

        let mut first = Entry::new(Kind::Dialogue, "向导", "");
        first.dialogue.speaker = "向导".into();
        first.dialogue.once = true;
        first.dialogue.locked = "&c你还没有绿宝石。".into();
        first.dialogue.repeat = "&7我们聊过了。".into();
        first.dialogue.condition.item = "minecraft:emerald".into();
        first.dialogue.condition.variable = "coins".into();
        first.dialogue.condition.compare = Compare::AtLeast;
        first.dialogue.condition.value = 10;
        first.dialogue.lines[0].text = "&a欢迎来到村庄。".into();
        let first_id = first.id;

        let mut second = Entry::new(Kind::Dialogue, "任务", "");
        second.dialogue.speaker = "向导".into();
        second.dialogue.lines[0].text = "&6去东边看看。".into();
        let second_id = second.id;
        first.dialogue.lines[0]
            .options
            .push(super::super::DialogueOption {
                label: "接受任务".into(),
                next: Some(second_id),
                actions: Vec::new(),
            });
        first.dialogue.lines[0]
            .options
            .push(super::super::DialogueOption {
                label: "给我提示".into(),
                next: None,
                actions: vec![Action::message()],
            });

        let mut humanoid = Entry::new(Kind::Creature, "村民向导", "minecraft:armor_stand");
        humanoid.creature.kind = CreatureKind::Humanoid;
        humanoid.creature.model = "minecraft:armor_stand".into();
        humanoid.creature.skin = super::super::SkinConfig {
            preset: "steve".into(),
            slim: false,
            pixels: super::super::preset_skin("steve").unwrap(),
        };
        humanoid.creature.spawn = Some([8, 64, -3]);
        humanoid.creature.dialogue = Some(first_id);
        humanoid.creature.radius = 6.;

        let mut region = Entry::new(Kind::Region, "村口", "");
        region.region.min = [-3, 60, -3];
        region.region.max = [3, 68, 3];
        region.region.enter = vec![Action::title()];
        region.region.exit = vec![Action::teleport()];

        meta.entries
            .extend([block, first, second, humanoid, region]);

        // 点击 / 按下 / 松开 / 挖掘四种事件。
        meta.bindings.push(BlockBinding {
            id: Uuid::new_v4(),
            position: [0, 64, 0],
            block: "minecraft:oak_button[powered=false,facing=north]".into(),
            preset: Some(block_id),
            script: String::new(),
            events: [
                BlockEventKind::Click,
                BlockEventKind::Press,
                BlockEventKind::Release,
                BlockEventKind::Break,
            ]
            .iter()
            .map(|kind| BlockEvent {
                kind: *kind,
                actions: vec![Action::effect(), Action::variable()],
                script: String::new(),
            })
            .collect(),
        });

        let mut text = Entry::new(Kind::Text, "手写自定义函数", "");
        text.identifier = "functions/custom.mcfunction".into();
        text.text = "say custom\n".into();
        meta.entries.push(text);

        meta.normalize();
        meta
    }

    /// 所有 `function voxel_atlas:` 引用都必须指向生成出来的文件。
    fn dangling_functions(pack: &Pack) -> Vec<String> {
        let mut missing = Vec::new();
        for bytes in pack.files.values() {
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            for (index, _) in text.match_indices("voxel_atlas:") {
                let rest = &text[index + "voxel_atlas:".len()..];
                let end = rest
                    .find(|character: char| {
                        !(character.is_ascii_lowercase()
                            || character.is_ascii_digit()
                            || "_/.-".contains(character))
                    })
                    .unwrap_or(rest.len());
                let path = &rest[..end];
                if path.is_empty() {
                    continue;
                }
                let before = &text[..index];
                let tail = &before[before.len().saturating_sub(24)..];
                if !tail.contains("function") {
                    continue;
                }
                if !pack
                    .files
                    .contains_key(&format!("{FUNCTIONS}/{path}.mcfunction"))
                {
                    missing.push(path.to_owned());
                }
            }
        }
        missing
    }

    #[test]
    fn full_project_generates_consistent_references() {
        let meta = sample_project();
        let pack = build(&meta, Path::new(".")).unwrap();
        assert_eq!(dangling_functions(&pack), Vec::<String>::new());

        // 数据文件原样导出，JSON 都能解析。
        let custom = pack
            .files
            .get("data/voxel_atlas/functions/custom.mcfunction")
            .unwrap();
        assert_eq!(custom.as_slice(), b"say custom\n");
        for (name, bytes) in &pack.files {
            if name.ends_with(".json") {
                serde_json::from_slice::<Value>(bytes)
                    .unwrap_or_else(|error| panic!("{name} 不是合法 JSON：{error}"));
            }
        }
    }

    #[test]
    fn humanoid_writes_a_skin_model_and_an_npc_anchor() {
        let meta = sample_project();
        let pack = build(&meta, Path::new(".")).unwrap();
        let creature = meta
            .entries
            .iter()
            .find(|entry| entry.kind == Kind::Creature)
            .unwrap();
        let body = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/creatures/{}/spawn.mcfunction",
                    creature.id
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(body.contains("minecraft:armor_stand 8 64 -3"));
        assert!(body.contains("minecraft:item_display 8 64 -3"));
        assert!(body.contains("CustomModelData:200000"));
        assert!(body.contains("minecraft:interaction 8 64 -3"));
        let skin_path = skin_texture_path(creature.id);
        assert!(pack.assets.contains_key(&skin_path));
        assert!(pack.assets.contains_key(&format!(
            "assets/voxel_atlas/models/skins/{}.json",
            creature.id
        )));
        let model: Value = serde_json::from_slice(
            pack.assets
                .get(&format!(
                    "assets/voxel_atlas/models/skins/{}.json",
                    creature.id
                ))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            model["textures"]["skin"],
            format!("voxel_atlas:item/skins/{}", creature.id)
        );
        let png = image::load_from_memory(&pack.assets[&skin_path]).unwrap();
        assert_eq!((png.width(), png.height()), (64, 64));
        assert!(!pack.files.contains_key(&format!(
            "data/voxel_atlas/functions/creatures/{}/near.mcfunction",
            creature.id
        )));
        assert!(pack.files.contains_key(&format!(
            "data/voxel_atlas/advancements/creatures/{}.json",
            creature.id
        )));
    }

    #[test]
    fn graph_story_uses_only_the_selected_creature_trigger() {
        let mut meta = sample_project();
        let creature = meta
            .entries
            .iter_mut()
            .find(|entry| entry.kind == Kind::Creature)
            .unwrap();
        let id = creature.id;
        creature.creature.dialogue = None;
        creature.creature.set_story_trigger(StoryTrigger::Approach);
        meta.stories.push(StoryNode {
            actor: Some(id),
            ..StoryNode::default()
        });

        let near = format!("{FUNCTIONS}/creatures/{id}/near.mcfunction");
        let approach = format!("{FUNCTIONS}/creatures/{id}/approach.mcfunction");
        let click = format!("{FUNCTIONS}/creatures/{id}/click.mcfunction");
        let spawn = format!("{FUNCTIONS}/creatures/{id}/spawn.mcfunction");
        let advancement = format!("data/voxel_atlas/advancements/creatures/{id}.json");
        let tick = format!("{FUNCTIONS}/creatures/tick.mcfunction");
        let start = format!("function voxel_atlas:stories/actor_{id}");
        let pack = build(&meta, Path::new(".")).unwrap();
        let file = |name: &str| std::str::from_utf8(&pack.files[name]).unwrap();
        assert!(file(&tick).contains(&format!("creatures/{id}/near")));
        assert!(file(&near).contains("distance=..6"));
        assert!(file(&approach).contains(&start));
        assert!(!file(&spawn).contains("minecraft:interaction"));
        assert!(!pack.files.contains_key(&click));
        assert!(!pack.files.contains_key(&advancement));

        // 旧项目允许两个开关同时开启，仍按旧的右键方式生成。
        meta.entry_mut(id).unwrap().creature.trigger_click = true;
        let pack = build(&meta, Path::new(".")).unwrap();
        let file = |name: &str| std::str::from_utf8(&pack.files[name]).unwrap();
        assert!(!file(&tick).contains(&format!("creatures/{id}/near")));
        assert!(!pack.files.contains_key(&near));
        assert!(!pack.files.contains_key(&approach));
        assert!(file(&spawn).contains("minecraft:interaction"));
        assert!(file(&click).contains(&start));
        assert!(pack.files.contains_key(&advancement));
    }

    #[test]
    fn region_codes_use_a_cuboid_selector_for_enter_and_leave() {
        let meta = sample_project();
        let pack = build(&meta, Path::new(".")).unwrap();
        let region = meta.regions().next().unwrap();
        let tick = String::from_utf8(
            pack.files
                .get(&format!(
                    "data/voxel_atlas/functions/regions/{}/tick.mcfunction",
                    region.id
                ))
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert!(tick.contains("x=-3,dx=7,y=60,dy=9,z=-3,dz=7"));
        assert!(tick.contains("run function voxel_atlas:regions/"));
        assert!(tick.contains("enter"));
        assert!(tick.contains("leave"));
    }

    #[test]
    fn generated_commands_all_start_with_a_vanilla_root() {
        let meta = sample_project();
        let pack = build(&meta, Path::new(".")).unwrap();
        let mut unknown = Vec::new();
        for (name, bytes) in &pack.files {
            if !name.ends_with(".mcfunction") {
                continue;
            }
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let root = line
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .trim_start_matches('/');
                if !crate::script::ROOTS.contains(&root) {
                    unknown.push((name.clone(), line.to_owned()));
                }
            }
        }
        assert!(unknown.is_empty(), "生成了未知命令：{unknown:?}");
    }

    #[test]
    fn block_event_trigger_calls_the_graph_once() -> Result<()> {
        let mut meta = Meta::new(super::super::Details::default());
        let binding = Uuid::new_v4();
        meta.bindings.push(BlockBinding {
            id: binding,
            position: [0, 64, 0],
            block: "minecraft:stone".into(),
            preset: None,
            script: String::new(),
            events: Vec::new(),
        });
        let (graph, trigger) = meta
            .add_block_event(binding, BlockEventKind::Click)
            .expect("事件节点");
        let node = meta
            .entry_mut(graph)
            .unwrap()
            .logic
            .add(LogicKind::Commands);
        {
            let graph = &mut meta.entry_mut(graph).unwrap().logic;
            let message = graph.node_mut(node).unwrap();
            message.args[0] = "say triggered once".into();
            graph.node_mut(trigger).unwrap().next = Some(node);
        }
        let pack = build(&meta, Path::new("."))?;
        let click = String::from_utf8(
            pack.files[&format!(
                "data/voxel_atlas/functions/bindings/{}/click.mcfunction",
                binding
            )]
                .clone(),
        )?;
        assert_eq!(
            click
                .matches(&format!(
                    "function voxel_atlas:logic/{}/{}",
                    graph,
                    trigger.simple()
                ))
                .count(),
            1
        );
        assert!(pack.files.iter().any(|(path, body)| {
            path.contains("/logic/") && String::from_utf8_lossy(body).contains("say triggered once")
        }));
        Ok(())
    }

    #[test]
    fn item_gain_event_compiles_rising_edge_detection() -> Result<()> {
        let mut meta = Meta::new(super::super::Details::default());
        let graph = meta.default_graph.expect("默认图");
        let trigger = meta
            .entry_mut(graph)
            .unwrap()
            .logic
            .add(LogicKind::ItemGain);
        let command = meta
            .entry_mut(graph)
            .unwrap()
            .logic
            .add(LogicKind::Commands);
        {
            let logic = &mut meta.entry_mut(graph).unwrap().logic;
            let trigger_node = logic.node_mut(trigger).unwrap();
            trigger_node.item = Some(crate::project::ItemChoice::Vanilla(
                "minecraft:diamond".into(),
            ));
            trigger_node.next = Some(command);
            logic.node_mut(command).unwrap().args[0] = "say gained".into();
        }
        let pack = build(&meta, Path::new("."))?;
        let text: String = pack
            .files
            .values()
            .map(|body| String::from_utf8_lossy(body).into_owned())
            .collect();
        assert!(text.contains("clear @s minecraft:diamond 0"));
        assert!(text.contains("say gained"));
        assert!(text.contains("if score @s vc"));
        Ok(())
    }

    #[test]
    fn written_book_exports_title_author_and_component_pages() -> Result<()> {
        let mut meta = Meta::new(super::super::Details::default());
        let mut entry = Entry::new(Kind::Item, "旅行手记", "");
        let id = entry.id;
        entry.item.as_mut().unwrap().vanilla = Some(super::super::VanillaItem {
            base: "minecraft:written_book".into(),
            nbt: "{title:\"raw\",Other:1b}".into(),
            book: Some(crate::project::BookContent {
                title: "海边的\"灯塔\"".into(),
                author: "记录者".into(),
                pages: vec!["第一行\n第二行".into(), "&a绿色一页".into()],
            }),
            ..Default::default()
        });
        meta.entries.push(entry);
        let pack = build(&meta, Path::new("."))?;
        let body = String::from_utf8(
            pack.files[&format!("data/voxel_atlas/functions/items/{id}/give.mcfunction")].clone(),
        )?;
        assert!(body.starts_with("give @s minecraft:written_book{"));
        assert!(body.contains("Other:1b"));
        assert!(body.contains("title:\"海边的\\\"灯塔\\\"\""));
        assert!(body.contains("author:\"记录者\""));
        assert!(body.contains("pages:["));
        assert!(body.contains("第一行"));
        assert!(body.contains("第二行"));
        assert!(body.contains("generation:0"));
        assert!(body.rfind("title:\"海边的").unwrap() > body.find("title:\"raw\"").unwrap());
        Ok(())
    }

    #[test]
    fn invalid_written_book_fails_with_a_field_error() {
        let mut meta = Meta::new(super::super::Details::default());
        let mut entry = Entry::new(Kind::Item, "坏书", "");
        entry.item.as_mut().unwrap().vanilla = Some(super::super::VanillaItem {
            base: "minecraft:written_book".into(),
            book: Some(crate::project::BookContent::new("有标题")),
            ..Default::default()
        });
        meta.entries.push(entry);
        let error = match build(&meta, Path::new(".")) {
            Err(error) => format!("{error:#}"),
            Ok(_) => panic!("无效成书应该导出失败"),
        };
        assert!(error.contains("著作人"), "{error}");
    }

    #[test]
    fn custom_animal_uses_selected_vanilla_ai_carrier_only_when_moved_by_ai() -> Result<()> {
        let mut entry = Entry::new(Kind::Creature, "巡林者", "minecraft:pig");
        entry.creature.model = "minecraft:pig".into();
        entry.creature.pathfinding = Some(super::super::CreaturePathfinding::Villager);
        let villager = creature(&entry, "va_tag", false, true, "0 64 0", None, Some(901))?;
        assert!(villager.contains("summon minecraft:villager 0 64 0"));
        assert!(villager.contains("Invisible:1b"));
        assert!(villager.contains("item_display"));
        assert!(!villager.contains("summon minecraft:pig"));
        entry.creature.pathfinding = Some(super::super::CreaturePathfinding::Zombie);
        let zombie = creature(&entry, "va_tag", true, true, "0 64 0", None, Some(901))?;
        assert!(zombie.contains("summon minecraft:zombie 0 64 0"));
        assert!(zombie.contains("NoAI:1b"));
        entry.creature.pathfinding = None;
        let fallback = creature(&entry, "va_tag", false, true, "0 64 0", None, Some(901))?;
        assert!(fallback.contains("summon minecraft:pig 0 64 0"));
        let no_custom_model = creature(&entry, "va_tag", false, true, "0 64 0", None, None)?;
        assert!(no_custom_model.contains("summon minecraft:pig 0 64 0"));
        Ok(())
    }
}
