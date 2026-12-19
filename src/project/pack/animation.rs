use super::*;
use crate::project::{
    AnimationConfig, AnimationOperation, AnimationPose, AnimationSampler, AnimationSubject,
    AnimationTrack,
};

impl Pack {
    pub(super) fn timeline(
        &mut self,
        id: Uuid,
        config: &AnimationConfig,
        entries: &HashMap<Uuid, &Entry>,
        skins: &HashMap<Uuid, usize>,
        blocks: &HashMap<Uuid, usize>,
        custom_models: &HashMap<Uuid, usize>,
        owner: Option<&Entry>,
    ) -> Result<String> {
        let root = format!("animations/{id}");
        let timeline = config.timeline.as_ref().context("动画缺少时间轴")?;
        ensure!(!timeline.camera, "动画仍含已删除的摄像头设置");
        ensure!(
            !timeline
                .tracks
                .iter()
                .any(|track| track.subject == AnimationSubject::Camera),
            "动画仍含已删除的摄像头对象"
        );
        config
            .validate_timeline()
            .with_context(|| format!("动画 {id} 无法编译"))?;
        if owner.is_none() {
            config
                .validate_stage()
                .with_context(|| format!("动画 {id} 超出舞台"))?;
        }
        if let Some(owner) = owner {
            for track in &timeline.tracks {
                if let Some(node) = track.model_part {
                    ensure!(
                        owner
                            .model
                            .nodes
                            .iter()
                            .any(|candidate| candidate.id == node),
                        "动画轨道“{}”引用的模型节点已删除，请重新链接或删除该轨道",
                        track.name
                    );
                }
            }
        }
        let tracks: HashMap<_, _> = timeline
            .tracks
            .iter()
            .map(|track| (track.id, track))
            .collect();
        let scene = format!("va_animation_{}", id.simple());
        let score = id.simple();
        let rig_base = owner.and_then(|owner| {
            (owner.kind == Kind::Creature
                && owner.creature.kind != CreatureKind::Humanoid
                && owner.model.enabled
                && owner.model.nodes.len() > 1)
                .then(|| custom_models.get(&owner.id).copied())
                .flatten()
        });
        let rig_active = owner.is_some_and(|owner| {
            rig_base.is_some()
                && timeline.tracks.iter().any(|track| {
                    rig_base.is_some() && rig_part_number(owner, track, rig_base.unwrap()).is_some()
                })
        });
        let mut start = format!("scoreboard players set {score} va_anim_busy 1\nsummon minecraft:marker ~ ~ ~ {{Tags:[\"va_anim\",\"{scene}\"]}}\n");
        let mut cleanup = String::new();
        let mut release = String::new();
        let mut rig_hide = String::new();
        let actor_roots: Vec<Uuid> = timeline
            .tracks
            .iter()
            .filter(|track| {
                track.parent.is_none()
                    && !matches!(track.subject, AnimationSubject::HumanoidPart(..))
                    && track.subject != AnimationSubject::Camera
            })
            .map(|track| track.id)
            .collect();
        if rig_active {
            if let (Some(owner), Some(base)) = (owner, rig_base) {
                let tag = format!("va_model_{}", owner.id.simple());
                rig_hide.push_str(&format!(
                    "execute as @e[type=minecraft:item_display,tag={tag}] run data modify entity @s item set value {{id:\"minecraft:air\",Count:1b}}\n"
                ));
                let restore = format!(
                    "data modify entity @e[type=minecraft:item_display,tag={tag},limit=1] item set value {{id:\"minecraft:paper\",Count:1b,tag:{{CustomModelData:{base}}}}}\n"
                );
                cleanup.push_str(&restore);
                release.push_str(&restore);
            }
        }
        let tag_for = |track: Uuid| format!("va_track_{}_{}", id.simple(), track.simple());
        let pose_on_start = timeline
            .tracks
            .iter()
            .any(|track| matches!(track.subject, AnimationSubject::HumanoidPart(..)))
            || rig_active;
        let placed = owner.filter(|owner| {
            owner.creature.spawn.is_some()
                && timeline
                    .tracks
                    .iter()
                    .any(|track| track.subject == AnimationSubject::HumanoidRig(owner.id))
        });
        ensure!(
            placed.is_none() || (timeline.motions.is_empty() && timeline.routes.is_empty()),
            "放在地图上的生物预设暂不支持路线移动；请改用从舞台位置播放的动画文件"
        );
        let looped = timeline.looped;
        let held_owner_rig = placed.is_some_and(|owner| {
            timeline.tracks.iter().any(|track| {
                track.subject == AnimationSubject::HumanoidRig(owner.id)
                    && (track.hold || timeline.hold)
            })
        });
        if let Some(owner) = placed {
            let view = npc_view(owner.id, "..0.05");
            let displays = rig_owner_tag(owner.id);
            start.push_str(&format!(
                "execute as @e[tag={scene},distance=0..,limit=1] run data modify entity @s data.va_owner.item set from entity {view} item\n\
                 execute if entity {view} rotated as {view} rotated ~180 0 run tp @e[tag={scene},distance=0..,limit=1] ~ ~ ~ ~ 0\n\
                 execute if entity {view} run kill @e[tag={displays},distance=0..]\n\
                 tag {view} add va_rig_playing\n\
                 data modify entity {view} item set value {{id:\"minecraft:air\",Count:1b}}\n"
            ));
            if !held_owner_rig {
                cleanup.push_str(&format!(
                    "data modify entity {view} item set from entity @s data.va_owner.item\n"
                ));
            }
            cleanup.push_str(&format!("tag {view} remove va_rig_playing\n"));
            release.push_str(&format!(
                "data modify entity {view} item set from entity @s data.va_owner.item\n\
                 tag {view} remove va_rig_playing\n"
            ));
        }
        for track in &timeline.tracks {
            let rig_part = owner
                .zip(rig_base)
                .and_then(|(owner, base)| rig_part_number(owner, track, base));
            if track.model_part.is_some() && rig_part.is_none() {
                continue;
            }
            let tag = tag_for(track.id);
            start.push_str(&format!("kill @e[tag={tag},distance=0..]\n"));
            if let Some(model_number) = rig_part {
                start.push_str(&item_display("minecraft:paper", Some(model_number), &tag));
            } else {
                match &track.subject {
                    AnimationSubject::HumanoidRig(reference) => {
                        ensure!(skins.contains_key(reference), "人形动画缺少皮肤模型");
                        start.push_str(&format!(
                            "summon minecraft:marker ~ ~ ~ {{Tags:[\"{tag}\"]}}\n"
                        ));
                    }
                    AnimationSubject::HumanoidPart(reference, part) => {
                        let model = skins
                            .get(reference)
                            .copied()
                            .context("人形动画部件缺少皮肤模型")?;
                        start.push_str(&item_display(
                            "minecraft:paper",
                            Some(skin_part_model(model, *part)),
                            &tag,
                        ));
                        if placed.is_some_and(|owner| owner.id == *reference) {
                            let view = npc_view(*reference, "..0.05");
                            let displays = rig_owner_tag(*reference);
                            start.push_str(&format!(
                            "execute if entity {view} run tag @e[tag={tag},distance=0..] add {displays}\n"
                        ));
                        }
                    }
                    AnimationSubject::Camera => continue,
                    AnimationSubject::Block(block) => start.push_str(&block_display(block, &tag)?),
                    AnimationSubject::Item(item) => {
                        ensure!(valid_identifier(item), "动画物品需要完整的资源 ID");
                        start.push_str(&item_display(item, None, &tag));
                    }
                    AnimationSubject::Project(reference) => {
                        let entry = entries.get(reference).context("动画引用的项目文件已删除")?;
                        match entry.kind {
                            Kind::Block => {
                                if let Some(model) = custom_models
                                    .get(reference)
                                    .or_else(|| blocks.get(reference))
                                {
                                    start.push_str(&item_display(
                                        "minecraft:paper",
                                        Some(*model),
                                        &tag,
                                    ));
                                } else {
                                    start.push_str(&block_display(&entry.block_state(), &tag)?);
                                }
                            }
                            Kind::Item => {
                                if let Some(model) = custom_models.get(reference) {
                                    start.push_str(&item_display(
                                        "minecraft:paper",
                                        Some(*model),
                                        &tag,
                                    ));
                                } else {
                                    let config = entry.item.as_ref();
                                    if let Some(vanilla) =
                                        config.and_then(|item| item.vanilla.as_ref())
                                    {
                                        let base = vanilla.base.trim_start_matches("minecraft:");
                                        start.push_str(&item_display(
                                            &format!("minecraft:{base}"),
                                            None,
                                            &tag,
                                        ));
                                    } else {
                                        let carrier = config
                                            .map_or("paper", super::super::ItemConfig::carrier);
                                        start.push_str(&item_display(
                                            &format!("minecraft:{carrier}"),
                                            Some(items::model_number(*reference) as usize),
                                            &tag,
                                        ));
                                    }
                                }
                            }
                            Kind::Creature if entry.creature.kind == CreatureKind::Humanoid => {
                                let model = custom_models
                                    .get(reference)
                                    .copied()
                                    .or(skins.get(reference).copied())
                                    .context("人形生物缺少皮肤或模型")?;
                                start.push_str(&item_display("minecraft:paper", Some(model), &tag));
                            }
                            Kind::Creature => start.push_str(&creature(
                                entry,
                                &tag,
                                true,
                                false,
                                "~ ~ ~",
                                None,
                                custom_models.get(reference).copied(),
                            )?),
                            _ => bail!("动画轨道需要方块、物品或生物"),
                        }
                    }
                }
            }
            let hold =
                rig_root(track, &tracks).map_or(track.hold, |root| root.hold) || timeline.hold;
            release.push_str(&format!("kill @e[tag={tag},distance=0..]\n"));
            if !hold {
                cleanup.push_str(&format!("kill @e[tag={tag},distance=0..]\n"));
            }
        }
        // Initial visibility is applied after all actors exist and before the
        // first pose. Tick 0 cues still run afterwards and can reveal them
        // without a visible spawn tick.
        for root in &actor_roots {
            let hidden = timeline
                .tracks
                .iter()
                .find(|track| track.id == *root)
                .and_then(|track| track.scene.as_ref())
                .is_some_and(|scene| !scene.initial_visible);
            if hidden {
                for member in config.actor_descendants(*root) {
                    let tag = tag_for(member);
                    if let Some(track) = tracks.get(&member) {
                        start.push_str(&visibility_command(
                            &tag,
                            track,
                            false,
                            &entries,
                            &custom_models,
                        ));
                    }
                }
            }
        }
        // Hide the static root display only after the preset's spawn commands
        // have run; at start it may have been created in this same function.
        start.push_str(&rig_hide);
        start.push_str(&format!(
            "scoreboard players set @e[tag={scene},distance=0..,limit=1] va_anim 0\n"
        ));
        if pose_on_start {
            start.push_str(&format!("execute as @e[tag={scene},distance=0..,limit=1] at @s run function voxel_atlas:{root}/pose_0\n"));
        }
        // Routes may leave the simulation distance. Reserve a rectangle large
        // enough for every authored waypoint around the stage anchor while the
        // performance owns its clock, then give the reservation back on every
        // terminal path (restore, hold, loop stop and explicit stop).
        let mut force_off = String::new();
        if owner.is_none() && !timeline.tracks.is_empty() {
            let [ax, _, az] = config.stage.anchor();
            let (min_x, min_z, max_x, max_z) = if let Some(chunks) = config.stage.chunks {
                (
                    chunks.min[0] * 16,
                    chunks.min[1] * 16,
                    (chunks.max[0] + 1) * 16 - 1,
                    (chunks.max[1] + 1) * 16 - 1,
                )
            } else {
                let roots = config.actor_roots();
                let mut min = [f32::INFINITY; 2];
                let mut max = [f32::NEG_INFINITY; 2];
                if let Some(sampler) = AnimationSampler::new(config) {
                    for tick in 0..=config.duration {
                        let poses = sampler.sample(tick as f32);
                        for root in &roots {
                            if let Some(pose) = poses.get(&root.id) {
                                min[0] = min[0].min(pose.position.x);
                                min[1] = min[1].min(pose.position.z);
                                max[0] = max[0].max(pose.position.x);
                                max[1] = max[1].max(pose.position.z);
                            }
                        }
                    }
                }
                if !min[0].is_finite() {
                    min = [0.; 2];
                    max = [0.; 2];
                }
                (
                    (ax + f64::from(min[0]) - 2.).floor() as i32,
                    (az + f64::from(min[1]) - 2.).floor() as i32,
                    (ax + f64::from(max[0]) + 2.).ceil() as i32,
                    (az + f64::from(max[1]) + 2.).ceil() as i32,
                )
            };
            start.push_str(&format!("forceload add {min_x} {min_z} {max_x} {max_z}\n"));
            force_off = format!("forceload remove {min_x} {min_z} {max_x} {max_z}\n");
        }
        cleanup = format!("{force_off}{cleanup}");
        release = format!("{force_off}{release}");
        self.function(&format!("{root}/start"), start);
        let mut events = BTreeMap::<u32, String>::new();
        for cue in &timeline.cues {
            let event = events.entry(cue.tick).or_default();
            match &cue.action {
                AnimationOperation::Visible { visible } => {
                    let target = cue.target.context("显示/隐藏操作需要对象")?;
                    for related in track_subtree(target, &tracks) {
                        let tag = tag_for(related);
                        if let Some(track) = tracks.get(&related) {
                            event.push_str(&visibility_command(
                                &tag,
                                track,
                                *visible,
                                &entries,
                                &custom_models,
                            ));
                        }
                    }
                }
                AnimationOperation::Sound {
                    sound,
                    source,
                    volume,
                    pitch,
                } => {
                    ensure!(valid_identifier(sound), "动画声音 ID 无效");
                    let location = cue.target.map(tag_for).unwrap_or_else(|| scene.clone());
                    event.push_str(&format!(
                        "execute at @e[tag={location},distance=0..,limit=1] run playsound {sound} {} @a[distance=0..] ~ ~ ~ {volume:.3} {pitch:.3}\n",
                        source.id()
                    ));
                }
                AnimationOperation::Broadcast { channel } => {
                    let channel = super::logic::broadcast(channel)?;
                    event.push_str(&format!("function voxel_atlas:logic/broadcast/{channel}\n"));
                }
            }
        }
        let sampler = AnimationSampler::new(config).unwrap();
        let mut previous = HashMap::new();
        let mut functions = Vec::new();
        for tick in 0..=config.duration {
            let poses = sampler.sample(tick as f32);
            let mut commands = String::new();
            for track in &timeline.tracks {
                let rig_part = owner
                    .zip(rig_base)
                    .and_then(|(owner, base)| rig_part_number(owner, track, base));
                if track.model_part.is_some() && rig_part.is_none() {
                    continue;
                }
                let Some(pose) = poses.get(&track.id) else {
                    continue;
                };
                let tag = tag_for(track.id);
                let actor_scale = actor_scale(track.id, &tracks);
                let command = if matches!(track.subject, AnimationSubject::HumanoidPart(..)) {
                    part_pose_command(&tag, *pose, placed.is_some(), actor_scale)
                } else if rig_part.is_some() {
                    let scale = owner.map_or(1.0, |owner| owner.creature.scale) * actor_scale;
                    rig_part_pose_command(&tag, *pose, placed.is_some(), scale)
                } else {
                    let mut command = pose_command(&tag, *pose, placed.is_some());
                    if (actor_scale - 1.).abs() > 1e-5
                        && matches!(
                            track.subject,
                            AnimationSubject::Block(_)
                                | AnimationSubject::Item(_)
                                | AnimationSubject::Project(_)
                        )
                    {
                        command.push_str(&scale_command(&tag, actor_scale));
                    }
                    command
                };
                if previous.get(&track.id) != Some(&command) {
                    commands.push_str(&command);
                    previous.insert(track.id, command);
                }
            }
            if tick == 0 && pose_on_start {
                self.function(&format!("{root}/pose_0"), std::mem::take(&mut commands));
            }
            if let Some(event) = events.remove(&tick) {
                commands.push_str(&event);
            }
            if !commands.is_empty() {
                let name = format!("{root}/frames/{tick}");
                self.function(&name, commands);
                functions.push((tick, name));
            }
        }
        let dispatch = self.timeline_dispatch(&root, &functions);
        let has_hold = looped
            || timeline.tracks.iter().any(|track| {
                !(track.model_part.is_some()
                    && owner
                        .zip(rig_base)
                        .and_then(|(owner, base)| rig_part_number(owner, track, base))
                        .is_none())
                    && track.subject != AnimationSubject::Camera
                    && (rig_root(track, &tracks).map_or(track.hold, |root| root.hold)
                        || timeline.hold)
            });
        let rewind = if looped {
            format!(
                "execute if score @s va_anim matches {}.. run scoreboard players set @s va_anim 0\n",
                config.duration + 1
            )
        } else {
            String::new()
        };
        let finish = if looped {
            String::new()
        } else {
            format!(
                "execute if score @s va_anim matches {}.. run function voxel_atlas:{root}/end\n",
                config.duration + 1
            )
        };
        self.function(
            &format!("{root}/tick"),
            format!("{rewind}{dispatch}scoreboard players add @s va_anim 1\n{finish}"),
        );
        if has_hold {
            // A held controller remains alive (with the busy score set) so it
            // can release static roots and owned displays later. Its playback
            // clock stops because the animation marker tag is removed.
            self.function(
                &format!("{root}/end"),
                format!("{cleanup}tag @s remove va_anim\ntag @s add va_held\n"),
            );
        } else {
            self.function(
                &format!("{root}/end"),
                format!("{cleanup}scoreboard players set {score} va_anim_busy 0\nkill @s\n"),
            );
        }
        self.function(
            &format!("{root}/release"),
            format!("{release}scoreboard players set {score} va_anim_busy 0\nkill @s\n"),
        );
        self.function(
            &format!("{root}/pause"),
            format!("tag @e[tag={scene},tag=va_anim] add va_paused\n"),
        );
        self.function(
            &format!("{root}/resume"),
            format!("tag @e[tag={scene},tag=va_anim] remove va_paused\n"),
        );
        self.function(
            &format!("{root}/stop"),
            format!(
                "execute as @e[tag={scene},tag=va_anim] at @s run function voxel_atlas:{root}/release\n\
                 execute as @e[tag={scene},tag=va_held] at @s run function voxel_atlas:{root}/release\n"
            ),
        );
        if let Some(owner) = placed {
            let nearby = npc_view(owner.id, "0..");
            let busy = format!(
                "@e[tag=va_npc_{}_view,tag=va_rig_playing,distance=0..]",
                owner.id.simple()
            );
            return Ok(format!(
                "execute unless score {score} va_anim_busy matches 1 if entity {nearby} unless entity {busy} at {nearby} run function voxel_atlas:{root}/start\n\
                 execute unless score {score} va_anim_busy matches 1 unless entity {nearby} run function voxel_atlas:{root}/start\n"
            ));
        }
        let [ax, ay, az] = config.stage.anchor();
        Ok(format!(
            "execute in minecraft:overworld positioned {ax:.4} {ay:.4} {az:.4} unless score {score} va_anim_busy matches 1 run function voxel_atlas:{root}/start\n"
        ))
    }

    fn timeline_dispatch(&mut self, root: &str, functions: &[(u32, String)]) -> String {
        if functions.len() <= 24 {
            return functions
                .iter()
                .map(|(time, function)| {
                    format!(
                "execute if score @s va_anim matches {time} run function voxel_atlas:{function}\n"
            )
                })
                .collect();
        }
        let (left, right) = functions.split_at(functions.len() / 2);
        [left, right].into_iter().map(|range| {
            let min = range.first().unwrap().0;
            let max = range.last().unwrap().0;
            let path = format!("{root}/dispatch/{min}_{max}");
            let body = self.timeline_dispatch(root, range);
            self.function(&path, body);
            format!("execute if score @s va_anim matches {min}..{max} run function voxel_atlas:{path}\n")
        }).collect()
    }
}

fn visibility_command(
    tag: &str,
    track: &AnimationTrack,
    visible: bool,
    entries: &HashMap<Uuid, &Entry>,
    custom_models: &HashMap<Uuid, usize>,
) -> String {
    let view = if visible { "1.0" } else { "0.0" };
    match &track.subject {
        AnimationSubject::HumanoidRig(_) | AnimationSubject::Camera => String::new(),
        AnimationSubject::Project(id)
            if entries.get(id).is_some_and(|entry| {
                entry.kind == Kind::Creature && entry.creature.kind != CreatureKind::Humanoid
            }) =>
        {
            let mut commands = String::new();
            // Actors carrying a custom model keep their mob carrier invisible
            // at all times. Visibility belongs to the display passengers.
            if custom_models.get(id).is_none() {
                commands.push_str(&format!(
                    "execute as @e[tag={tag},distance=0..] run data merge entity @s {{Invisible:{}}}\n",
                    if visible { "0b" } else { "1b" }
                ));
            }
            commands.push_str(&format!(
                "execute as @e[tag={tag}_part,distance=0..] run data merge entity @s {{view_range:{view}f}}\n"
            ));
            commands
        }
        _ => format!(
            "execute as @e[tag={tag},distance=0..] run data merge entity @s {{view_range:{view}f}}\n"
        ),
    }
}

fn pose_command(tag: &str, pose: AnimationPose, relative: bool) -> String {
    let [x, y, z] = pose.position.to_array();
    let [yaw, pitch] = pose.angles();
    let prefix = if relative { '^' } else { '~' };
    let yaw_prefix = if relative { "~" } else { "" };
    format!("tp @e[tag={tag},distance=0..,limit=1] {prefix}{x:.5} {prefix}{y:.5} {prefix}{z:.5} {yaw_prefix}{yaw:.4} {pitch:.4}\n")
}

fn part_pose_command(tag: &str, pose: AnimationPose, relative: bool, scale: f32) -> String {
    let [x, y, z] = pose.position.to_array();
    let [qx, qy, qz, qw] = pose.rotation.to_array();
    let entity = format!("@e[type=minecraft:item_display,tag={tag},distance=0..,limit=1]");
    let (prefix, yaw) = if relative { ('^', "~") } else { ('~', "0") };
    // The 1.19.4 item-display renderer rotates the item by 180° around Y.
    format!(
        "tp {entity} {prefix}{x:.5} {prefix}{y:.5} {prefix}{z:.5} {yaw} 0\n\
         data merge entity {entity} {{transformation:{{translation:[0f,0f,0f],scale:[{scale:.5}f,{scale:.5}f,{scale:.5}f],left_rotation:[{qx:.6}f,{qy:.6}f,{qz:.6}f,{qw:.6}f],right_rotation:[0f,1f,0f,0f]}}}}\n"
    )
}

fn actor_scale(track: Uuid, tracks: &HashMap<Uuid, &AnimationTrack>) -> f32 {
    let Some(mut current) = tracks.get(&track).copied() else {
        return 1.;
    };
    let mut guard = 0;
    while let Some(parent) = current.parent {
        guard += 1;
        if guard > tracks.len() {
            break;
        }
        let Some(next) = tracks.get(&parent).copied() else {
            break;
        };
        current = next;
    }
    current
        .scene
        .as_ref()
        .map_or(1., |scene| scene.scale.clamp(0.25, 4.))
}

fn scale_command(tag: &str, scale: f32) -> String {
    format!(
        "execute as @e[tag={tag},distance=0..] run data merge entity @s {{transformation:{{scale:[{scale:.5}f,{scale:.5}f,{scale:.5}f]}}}}\n"
    )
}

/// Resolve the reserved part-model number for a model-owned track. The number
/// is root + 1 + the node's stable document index, matching rig_part_assets.
fn rig_part_number(owner: &Entry, track: &AnimationTrack, base: usize) -> Option<usize> {
    if track.subject != AnimationSubject::Project(owner.id) {
        return None;
    }
    let node_id = track.model_part?;
    let index = owner
        .model
        .nodes
        .iter()
        .position(|node| node.id == node_id && node.kind.cube().is_some())?;
    Some(base + 1 + index)
}

fn rig_part_pose_command(tag: &str, pose: AnimationPose, relative: bool, scale: f32) -> String {
    let [x, y, z] = (pose.position * scale).to_array();
    let [qx, qy, qz, qw] = pose.rotation.to_array();
    let entity = format!("@e[type=minecraft:item_display,tag={tag},distance=0..,limit=1]");
    let (prefix, yaw) = if relative { ('^', "~") } else { ('~', "0") };
    format!(
        "tp {entity} {prefix}{x:.5} {prefix}{y:.5} {prefix}{z:.5} {yaw} 0\n\
         data merge entity {entity} {{transformation:{{translation:[0f,0f,0f],scale:[{scale:.5}f,{scale:.5}f,{scale:.5}f],left_rotation:[{qx:.6}f,{qy:.6}f,{qz:.6}f,{qw:.6}f],right_rotation:[0f,1f,0f,0f]}}}}\n"
    )
}

fn rig_root<'a>(
    track: &AnimationTrack,
    tracks: &HashMap<Uuid, &'a AnimationTrack>,
) -> Option<&'a AnimationTrack> {
    if !matches!(track.subject, AnimationSubject::HumanoidPart(..)) {
        return None;
    }
    let mut parent = track.parent;
    while let Some(track) = parent.and_then(|id| tracks.get(&id).copied()) {
        if matches!(track.subject, AnimationSubject::HumanoidRig(_)) {
            return Some(track);
        }
        parent = track.parent;
    }
    None
}

fn track_subtree(root: Uuid, tracks: &HashMap<Uuid, &AnimationTrack>) -> Vec<Uuid> {
    let mut result = vec![root];
    let mut cursor = 0;
    while cursor < result.len() {
        let parent = result[cursor];
        result.extend(
            tracks
                .values()
                .filter(|track| track.parent == Some(parent))
                .map(|track| track.id),
        );
        cursor += 1;
    }
    result
}

fn npc_view(id: Uuid, distance: &str) -> String {
    format!("@e[type=minecraft:item_display,tag=va_npc_{}_view,distance={distance},sort=nearest,limit=1]", id.simple())
}

pub(super) fn rig_owner_tag(id: Uuid) -> String {
    format!("va_rig_owner_{}", id.simple())
}

fn block_display(state: &str, tag: &str) -> Result<String> {
    let name = minecraft::block_name(state);
    ensure!(
        valid_identifier(name) && minecraft::vanilla_block(name).is_some(),
        "动画方块 ID 无效"
    );
    let mut nbt = format!("Name:{}", snbt_string(name));
    if let Some((_, properties)) = state.split_once('[') {
        minecraft::palette_tag(state)?;
        let properties = properties
            .trim_end_matches(']')
            .split(',')
            .filter_map(|part| part.split_once('='))
            .map(|(key, value)| format!("{key}:{}", snbt_string(value)))
            .collect::<Vec<_>>()
            .join(",");
        nbt.push_str(&format!(",Properties:{{{properties}}}"));
    }
    Ok(format!(
        "summon minecraft:block_display ~ ~ ~ {{block_state:{{{nbt}}},Tags:[\"{tag}\"]}}\n"
    ))
}

fn item_display(item: &str, model: Option<usize>, tag: &str) -> String {
    let model = model.map_or_else(String::new, |model| {
        format!(",tag:{{CustomModelData:{model}}}")
    });
    format!("summon minecraft:item_display ~ ~ ~ {{item:{{id:\"{item}\",Count:1b{model}}},item_display:\"fixed\",Tags:[\"{tag}\"]}}\n")
}
