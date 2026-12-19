use anyhow::{ensure, Context, Result};
use std::{collections::HashMap, fs, io::Read};
use uuid::Uuid;
use voxel_atlas::{
    minecraft::{self, Pos},
    project::{
        BlockBinding, Cover, Decoration, DecorationContent, Details, Entry, Face, ItemType, Kind,
        PlacedBlock, PlacedBlockRules, Store,
    },
};
use zip::ZipArchive;

#[test]
fn timeline_hierarchy_and_story_wait_export_without_camera_actions() -> Result<()> {
    use voxel_atlas::project::{
        AnimationConfig, AnimationPreset, AnimationSampler, AnimationSubject, AnimationTimeline,
        AnimationTrack, Keyframe, StoryAnimation, StoryField, StoryNode,
    };

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Timeline".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let mut owner = Entry::new(Kind::Block, "Animated block", "minecraft:stone");
    let root = AnimationTrack::new("Base", AnimationSubject::Project(owner.id), None);
    let mut child = AnimationTrack::new(
        "Child",
        AnimationSubject::Item("minecraft:diamond".into()),
        Some(root.id),
    );
    child.offset = [2., 0., 0.];
    child.hold = true;
    let root_id = root.id;
    let child_id = child.id;
    let preset = Uuid::new_v4();
    owner.animation_presets.push(AnimationPreset {
        id: preset,
        name: "Turn".into(),
        animation: AnimationConfig {
            duration: 20,
            keyframes: vec![
                Keyframe {
                    actor: Some(root_id),
                    ..Default::default()
                },
                Keyframe {
                    actor: Some(root_id),
                    tick: 20,
                    rotation: [90., 0.],
                    position: [2., 0., 0.],
                    ..Default::default()
                },
            ],
            timeline: Some(AnimationTimeline {
                tracks: vec![root, child],
                ..Default::default()
            }),
            ..Default::default()
        },
    });
    let poses = AnimationSampler::new(&owner.animation_presets[0].animation)
        .unwrap()
        .sample(10.);
    assert!(
        (poses[&child_id].position - glam::vec3(1. + 2_f32.sqrt(), 0., 2_f32.sqrt())).length()
            < 0.001
    );

    let mut scene = Entry::new(Kind::Animation, "Legacy camera scene", "");
    scene.animation.timeline = Some(AnimationTimeline {
        camera: true,
        tracks: vec![AnimationTrack::new(
            "Camera",
            AnimationSubject::Camera,
            None,
        )],
        ..Default::default()
    });
    let scene_id = scene.id;
    doc.meta.entries.extend([owner, scene]);
    let node = StoryNode {
        name: "Conversation".into(),
        fields: vec![
            StoryField {
                text: "Before".into(),
                actions: vec![StoryAnimation {
                    preset: Some(preset),
                    wait: true,
                }],
                ..Default::default()
            },
            StoryField {
                text: "After".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let node_id = node.id;
    doc.meta.stories.push(node);
    store.save(&mut doc, &Cover::Keep)?;

    let functions = store
        .world(doc.meta.id)
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions");
    let read = |path: &str| fs::read_to_string(functions.join(format!("{path}.mcfunction")));
    let start = read(&format!("animations/{preset}/start"))?;
    assert!(start.contains("summon minecraft:block_display"));
    assert!(start.contains("summon minecraft:item_display"));
    let end = read(&format!("animations/{preset}/end"))?;
    assert!(end.contains(&root_id.simple().to_string()));
    assert!(!end.contains(&child_id.simple().to_string()));
    let legacy_scene = read(&format!("animations/{scene_id}/start"))?;
    assert!(!legacy_scene.contains("spectate"));
    assert!(!legacy_scene.contains("type=minecraft:player"));
    assert!(!functions.join("animations/camera").exists());
    let line = read(&format!("stories/{node_id}/chat/0"))?;
    assert!(line.contains("Before") && line.contains("va_chat_wait") && !line.contains("After"));
    assert!(read(&format!("stories/{node_id}/chat/1"))?.contains("After"));
    assert!(read("stories/tick")?.contains(&format!(
        "unless score {} va_anim_busy matches 1",
        preset.simple()
    )));
    let reloaded = store.open(store.list()?.remove(0))?;
    assert_eq!(reloaded.meta.animation_presets().count(), 1);
    Ok(())
}

#[test]
fn humanoid_tracks_round_trip_and_export_as_vanilla_displays() -> Result<()> {
    use glam::{vec3, Quat, Vec3};
    use voxel_atlas::project::{
        preset_skin, AnimationConfig, AnimationPreset, AnimationSampler, AnimationSubject,
        AnimationTrack, CreatureKind, HumanoidPart, Keyframe,
    };

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Humanoid animation".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let mut steve = Entry::new(Kind::Creature, "Steve", "minecraft:armor_stand");
    steve.creature.kind = CreatureKind::Humanoid;
    steve.creature.skin.pixels = preset_skin("steve").unwrap();
    steve.creature.spawn = Some([0, -60, 0]);
    steve.creature.look_at_player = true;
    steve.creature.look_distance = 24.;

    let npc = steve.id;
    let root = AnimationTrack::new("Steve", AnimationSubject::Project(npc), None);
    let root_id = root.id;
    let attachment = AnimationTrack::new(
        "Existing attachment",
        AnimationSubject::Item("minecraft:diamond".into()),
        Some(root_id),
    );
    let attachment_id = attachment.id;
    let mut config = AnimationConfig {
        duration: 10,
        timeline: Some(voxel_atlas::project::AnimationTimeline {
            tracks: vec![root, attachment],
            ..Default::default()
        }),
        keyframes: vec![Keyframe {
            actor: Some(root_id),
            position: [1., 0., 0.],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(config.add_humanoid_joints(root_id, &steve));
    assert!(!config.add_humanoid_joints(root_id, &steve));
    let tracks = &config.timeline.as_ref().unwrap().tracks;
    assert_eq!(tracks.len(), 8);
    assert!(tracks[0].subject == AnimationSubject::HumanoidRig(npc));
    assert_eq!(tracks[1].parent, Some(root_id));
    let body = tracks[2].id;
    assert!(tracks[2].subject == AnimationSubject::HumanoidPart(npc, HumanoidPart::Body));
    let joints: Vec<_> = HumanoidPart::ALL
        .into_iter()
        .map(|part| {
            let track = tracks
                .iter()
                .find(|track| track.subject == AnimationSubject::HumanoidPart(npc, part))
                .unwrap();
            assert_eq!(
                track.parent,
                Some(if part == HumanoidPart::Body {
                    root_id
                } else {
                    body
                })
            );
            assert!(config
                .keyframes
                .iter()
                .any(|frame| frame.actor == Some(track.id) && frame.tick == 0));
            track.id
        })
        .collect();
    let arm = joints[2];
    config.keyframes.extend([
        Keyframe {
            actor: Some(body),
            tick: 10,
            rotation: [90., 0.],
            ..Default::default()
        },
        Keyframe {
            actor: Some(arm),
            tick: 10,
            roll: 90.,
            ..Default::default()
        },
    ]);
    let poses = AnimationSampler::new(&config).unwrap().sample(5.);
    let yaw = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_4);
    let roll = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
    let arm_origin = vec3(1., 0.75, 0.) + yaw * vec3(-0.375, 0.625, 0.);
    assert!(poses[&arm].position.abs_diff_eq(arm_origin, 0.0001));
    assert!((poses[&arm].rotation * Vec3::Y).abs_diff_eq(yaw * roll * Vec3::Y, 0.0001));
    assert!(poses[&attachment_id].position.abs_diff_eq(Vec3::X, 0.0001));

    let preset = Uuid::new_v4();
    let held = Uuid::new_v4();
    steve.animation_presets.push(AnimationPreset {
        id: preset,
        name: "Wave".into(),
        animation: config.clone(),
    });
    config.timeline.as_mut().unwrap().tracks[0].hold = true;
    steve.animation_presets.push(AnimationPreset {
        id: held,
        name: "Hold pose".into(),
        animation: config,
    });
    doc.meta.entries.push(steve);
    store.save(&mut doc, &Cover::Keep)?;

    let world = store.world(doc.meta.id);
    let functions = world.join("datapacks/voxel_atlas/data/voxel_atlas/functions");
    let read = |path: &str| fs::read_to_string(functions.join(format!("{path}.mcfunction")));
    let view = format!("tag=va_npc_{}_view", npc.simple());
    let play = read(&format!("animations/{preset}/play"))?;
    assert!(play.contains(&format!("at @e[type=minecraft:item_display,{view}")));
    let start = read(&format!("animations/{preset}/start"))?;
    assert!(start.contains("item set value {id:\"minecraft:air\",Count:1b}"));
    assert!(start.contains("run function voxel_atlas:") && start.contains("/pose_0"));
    assert_eq!(start.matches("summon minecraft:item_display").count(), 7);
    let intermediate = read(&format!("animations/{preset}/frames/5"))?;
    assert!(intermediate.contains(&format!(
        "tag=va_track_{}_{}",
        preset.simple(),
        arm.simple()
    )));
    assert!(intermediate.contains("left_rotation:["));
    let end = read(&format!("animations/{preset}/end"))?;
    assert!(end.contains("item set from entity @s data.va_owner.item"));
    assert!(start.contains("data.va_owner.item"));
    let held_end = read(&format!("animations/{held}/end"))?;
    assert!(!held_end.contains("data.va_owner.item"));
    for joint in joints {
        assert!(end.contains(&joint.simple().to_string()));
        assert!(!held_end.contains(&joint.simple().to_string()));
    }
    let look = read("creatures/tick")?;
    assert!(look.contains(&view));
    assert!(look.contains("distance=..24] eyes run tp @s ~ ~ ~ ~ 0"));

    let mut resources = ZipArchive::new(fs::File::open(world.join("resources.zip"))?)?;
    let paper: serde_json::Value =
        serde_json::from_reader(resources.by_name("assets/minecraft/models/item/paper.json")?)?;
    for part in [
        "body",
        "head",
        "right_arm",
        "left_arm",
        "right_leg",
        "left_leg",
    ] {
        let path = format!("skins/{npc}/{part}");
        let model: serde_json::Value = serde_json::from_reader(
            resources.by_name(&format!("assets/voxel_atlas/models/{path}.json"))?,
        )?;
        assert_eq!(
            model["textures"]["skin"],
            format!("voxel_atlas:item/skins/{npc}")
        );
        assert!(paper["overrides"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["model"] == format!("voxel_atlas:{path}") }));
    }
    let reopened = store.open(store.list()?.remove(0))?;
    let preset = &reopened.meta.entry(npc).unwrap().animation_presets[0].animation;
    assert_eq!(preset.timeline.as_ref().unwrap().tracks.len(), 8);
    assert!(preset
        .keyframes
        .iter()
        .any(|frame| frame.actor == Some(arm) && frame.roll == 90.));
    Ok(())
}

#[test]
fn shared_cube_models_round_trip_and_export_for_items_blocks_and_creatures() -> Result<()> {
    use voxel_atlas::project::{preset_skin, CreatureKind, CubeNode, ModelNode};

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Shared models".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let mut block = Entry::new(Kind::Block, "Custom stone", "minecraft:stone");
    block.model.enabled = true;
    block.model.texture[3 * 16 + 3] = [235, 84, 72, 255];
    block.model.nodes[0].name = "Body".into();
    if let Some(cube) = block.model.nodes[0].kind.cube_mut() {
        cube.rotation = [0.0, 22.5, 0.0];
    }
    let block_id = block.id;

    let mut item = Entry::new(Kind::Item, "Crystal relic", "gallery:crystal_relic");
    item.model.enabled = true;
    item.model.nodes[0].name = "Core".into();
    let folder = ModelNode::group("Assembly".into(), None);
    let folder_id = folder.id;
    item.model.nodes[0].parent = Some(folder_id);
    let mut child_cube = CubeNode::default();
    child_cube.from = [7., 5., 7.];
    child_cube.to = [11., 11., 11.];
    child_cube.origin = [9., 8., 9.];
    child_cube.rotation = [0., 0., -22.5];
    child_cube.uv_faces = std::array::from_fn(|_| voxel_atlas::project::FaceUv {
        rect: [2., 3., 8., 8.],
        rotation: 0,
    });
    let child = ModelNode::cube("Floating shard".into(), child_cube, Some(folder_id));
    let child_id = child.id;
    item.model.nodes.push(folder);
    item.model.nodes.push(child);
    let item_id = item.id;

    let mut animal = Entry::new(Kind::Creature, "Clockwork pig", "minecraft:pig");
    animal.creature.model = "minecraft:pig".into();
    animal.model.enabled = true;
    animal.model.nodes[0].name = "Chassis".into();
    let animal_id = animal.id;

    let mut npc = Entry::new(Kind::Creature, "Crystal guide", "minecraft:armor_stand");
    npc.creature.kind = CreatureKind::Humanoid;
    npc.creature.skin.pixels = preset_skin("steve").unwrap();
    npc.model.enabled = true;
    npc.model.nodes[0].name = "Guide body".into();
    let npc_id = npc.id;

    doc.meta.entries.extend([block, item, animal, npc]);
    store
        .save(&mut doc, &Cover::Keep)
        .context("save four shared models")?;

    let world = store.world(doc.meta.id);
    let mut resources = ZipArchive::new(
        fs::File::open(world.join("resources.zip")).context("open shared model resources.zip")?,
    )?;
    for id in [block_id, item_id, animal_id, npc_id] {
        let path = format!("assets/voxel_atlas/models/item/models/{id}.json");
        let model: serde_json::Value = serde_json::from_reader(resources.by_name(&path)?)?;
        assert_eq!(model["parent"], "minecraft:block/block");
        assert_eq!(
            model["textures"]["model"],
            format!("voxel_atlas:item/models/{id}")
        );
        assert!(!model["elements"].as_array().unwrap().is_empty());
        if id == item_id {
            assert_eq!(
                model["elements"][1]["faces"]["north"]["uv"],
                serde_json::json!([2., 3., 10., 11.])
            );
        }
        let mut texture = Vec::new();
        resources
            .by_name(&format!("assets/voxel_atlas/textures/item/models/{id}.png"))?
            .read_to_end(&mut texture)?;
        assert_eq!(
            image::load_from_memory(&texture)?.to_rgba8().dimensions(),
            (16, 16)
        );
    }
    let paper: serde_json::Value =
        serde_json::from_reader(resources.by_name("assets/minecraft/models/item/paper.json")?)?;
    for id in [block_id, item_id, animal_id, npc_id] {
        let count = paper["overrides"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["model"] == format!("voxel_atlas:item/models/{id}"))
            .count();
        assert_eq!(count, 1, "each saved model has exactly one paper override");
    }

    let functions = world.join("datapacks/voxel_atlas/data/voxel_atlas/functions");
    let block_spawn = fs::read_to_string(functions.join(format!("objects/{block_id}.mcfunction")))
        .context("read custom model block function")?;
    assert!(block_spawn.contains("CustomModelData:280000"));
    let animal_spawn =
        fs::read_to_string(functions.join(format!("objects/{animal_id}.mcfunction")))
            .context("read custom model animal function")?;
    assert!(animal_spawn.contains("Invisible:1b") && animal_spawn.contains("item_display"));
    let npc_spawn = fs::read_to_string(functions.join(format!("objects/{npc_id}.mcfunction")))?;
    assert!(npc_spawn.contains(&format!("CustomModelData:280002")));

    let reopened = store.open(store.list()?.remove(0))?;
    let restored = reopened.meta.entry(item_id).unwrap();
    assert!(restored.model.enabled);
    assert_eq!(restored.model.cube_count(), 2);
    let restored_child = restored.model.node(child_id).unwrap();
    assert_eq!(restored_child.parent, Some(folder_id));
    assert_eq!(
        restored_child.kind.cube().unwrap().rotation,
        [0., 0., -22.5]
    );
    Ok(())
}

#[test]
fn custom_items_roundtrip_with_textures_and_vanilla_functions() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Custom Items".into(),
            ..Details::default()
        },
        &Cover::Keep,
    )?;
    let mut document = store.open(meta.clone())?;
    let mut ammo = Entry::new(Kind::Item, "弹药", "gallery:quartz");
    ammo.item.as_mut().unwrap().pixels[0] = [1, 2, 3, 255];
    ammo.script = "say 插入符文".into();
    let mut bow = Entry::new(Kind::Item, "远程示例", "gallery:weapons/ranged");
    let config = bow.item.as_mut().unwrap();
    config.category = Some(ItemType::Ranged);
    config.stack = 1;
    config.display_name = Some("&6水晶".into());
    config.ranged_ammo = Some("gallery:quartz".into());
    config.ranged_charge = Some(12);
    config.ranged_damage = Some(8.);
    bow.script = "message @s \"已发射\"".into();
    let mut melee = Entry::new(Kind::Item, "近战示例", "");
    let config = melee.item.as_mut().unwrap();
    config.category = Some(ItemType::Melee);
    config.stack = 1;
    config.melee_damage = Some(5.);
    config.melee_cooldown = Some(10);
    let mut food = Entry::new(Kind::Item, "食物示例", "");
    let config = food.item.as_mut().unwrap();
    config.category = Some(ItemType::Consumable);
    config.stack = 16;
    config.consume_damage = Some(2.);
    let [ammo_id, bow_id, melee_id, food_id] = [ammo.id, bow.id, melee.id, food.id];
    document.meta.entries.extend([ammo, bow, melee, food]);
    store.save(&mut document, &Cover::Keep)?;
    let world = store.world(meta.id);
    let data = world.join("datapacks/voxel_atlas/data/voxel_atlas");
    let functions = data.join("functions/items");
    let function = |id, name| fs::read_to_string(functions.join(format!("{id}/{name}.mcfunction")));
    assert!(
        fs::read_to_string(functions.join("give/gallery/weapons/ranged.mcfunction"))?
            .contains(&format!("items/{bow_id}/give"))
    );
    assert!(function(bow_id, "give")?.contains("VAItemId:\"gallery:weapons/ranged\""));
    assert!(function(bow_id, "fire")?.contains(&format!(
        "clear @s minecraft:paper{{VAItem:\"{}\"}} 1",
        ammo_id.simple()
    )));
    assert!(function(bow_id, "charge")?.contains("va_item_time 12"));
    assert!(function(bow_id, "ray")?.contains("damage @s 8 minecraft:player_attack"));
    assert!(function(melee_id, "give")?.contains("generic.attack_speed"));
    assert!(function(food_id, "use")?.contains("damage @s 2 minecraft:generic"));
    assert!(
        fs::read_to_string(data.join(format!("advancements/items/{food_id}/use.json")))?
            .contains("minecraft:consume_item")
    );
    assert!(fs::read_to_string(functions.join("sneak.mcfunction"))?
        .contains(&format!("items/{ammo_id}/script")));
    assert!(
        fs::read_to_string(data.join(format!("functions/scripts/{bow_id}/main.mcfunction")))?
            .contains("tellraw @s")
    );

    let resources = fs::File::open(world.join("resources.zip"))?;
    let mut resources = ZipArchive::new(resources)?;
    let mut pixels = Vec::new();
    resources
        .by_name(&format!(
            "assets/voxel_atlas/textures/item/items/{}.png",
            ammo_id.simple()
        ))?
        .read_to_end(&mut pixels)?;
    assert_eq!(
        image::load_from_memory(&pixels)?
            .into_rgba8()
            .get_pixel(0, 0)
            .0,
        [1, 2, 3, 255]
    );
    assert!(resources
        .by_name("assets/minecraft/models/item/carrot_on_a_stick.json")
        .is_ok());
    drop(resources);

    let zip = directory.path().join("items.zip");
    store.export(&document.meta, &zip)?;
    let imported = store.import(&zip)?;
    assert_eq!(
        imported
            .entry(bow_id)
            .unwrap()
            .item
            .as_ref()
            .unwrap()
            .ranged_charge,
        Some(12)
    );
    assert!(store.world(imported.id).join("resources.zip").is_file());

    document.meta.entries.clear();
    store.save(&mut document, &Cover::Keep)?;
    assert!(!functions
        .join("give/gallery/weapons/ranged.mcfunction")
        .exists());
    let mut resources = ZipArchive::new(fs::File::open(world.join("resources.zip"))?)?;
    assert!(resources
        .by_name("assets/minecraft/models/item/carrot_on_a_stick.json")
        .is_err());
    Ok(())
}

#[test]
fn placed_block_rules_survive_reload_and_generate_native_commands() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Placed block properties".into(),
            ..Details::default()
        },
        &Cover::Keep,
    )?;
    let mut document = store.open(meta.clone())?;
    let position = [1, -58, 1];
    let state = "minecraft:oak_log[axis=x]";
    let id = Uuid::new_v4();
    assert!(document.world.set(position, state));
    document.meta.placed_blocks.push(PlacedBlock {
        id,
        position,
        state: state.into(),
        rules: PlacedBlockRules {
            hardness: Some(3.),
            gravity: Some(true),
            diggable: Some(true),
            mining_items: "minecraft:iron_axe，minecraft:diamond_axe".into(),
            redstone: Some(Face::East),
        },
    });
    store.save(&mut document, &Cover::Keep)?;
    let functions = store
        .world(meta.id)
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions/placed_blocks");
    let source = functions.join(id.to_string());
    let install = fs::read_to_string(source.join("install.mcfunction"))?;
    assert!(install.contains("block_state:{Name:\"minecraft:oak_log\",Properties:{axis:\"x\"}}"));
    assert!(install.contains("summon minecraft:interaction"));
    let attack = fs::read_to_string(source.join("attack.mcfunction"))?;
    assert!(attack.contains("SelectedItem:{id:\"minecraft:iron_axe\"}"));
    assert!(attack.contains("SelectedItem:{id:\"minecraft:diamond_axe\"}"));
    assert!(attack.contains("va_block_hits matches 3.."));
    assert!(fs::read_to_string(source.join("fall.mcfunction"))?
        .contains("summon minecraft:falling_block"));
    assert!(fs::read_to_string(source.join("tick.mcfunction"))?
        .contains("positioned ~1 ~0 ~0 if loaded"));
    assert!(
        fs::read_to_string(source.join("power.mcfunction"))?.contains("minecraft:redstone_block")
    );

    let mut reopened = store.open(
        store
            .list()?
            .into_iter()
            .find(|entry| entry.id == meta.id)
            .unwrap(),
    )?;
    assert_eq!(reopened.world.block(position), state);
    assert_eq!(
        reopened.meta.placed_blocks[0].rules,
        document.meta.placed_blocks[0].rules
    );
    assert!(reopened.world.set(position, minecraft::AIR));
    store.save(&mut reopened, &Cover::Keep)?;
    assert!(reopened.meta.placed_blocks.is_empty());
    assert!(!source.join("attack.mcfunction").exists());
    Ok(())
}

#[test]
fn decorations_roundtrip_with_native_map_data() -> Result<()> {
    use fastnbt::Value;
    use flate2::read::GzDecoder;

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Gallery".into(),
            ..Details::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta.clone())?;
    assert!(doc.world.set([0, -60, 0], "minecraft:oak_sign"));
    for x in 1..=4 {
        assert!(doc.world.set([x, -60, -1], "minecraft:stone"));
    }
    let sign = Uuid::new_v4();
    let frame = Uuid::new_v4();
    let painting = Uuid::new_v4();
    let art = Uuid::new_v4();
    let image = directory.path().join("art.png");
    image::RgbaImage::from_pixel(32, 16, image::Rgba([255, 0, 0, 255])).save(&image)?;
    let colors = voxel_atlas::project::load_map_art(&image)?;
    assert_eq!(colors[0], 0);
    assert_eq!(
        voxel_atlas::project::map_art_rgb(colors[64 * 128 + 64]),
        [255, 0, 0, 255]
    );

    doc.meta.decorations = vec![
        Decoration {
            id: sign,
            position: [0, -60, 0],
            face: None,
            content: DecorationContent::Sign {
                block: "minecraft:oak_sign".into(),
                lines: [
                    Some("&a欢迎 \"访客\"".into()),
                    None,
                    None,
                    Some(String::new()),
                ],
            },
        },
        Decoration {
            id: frame,
            position: [1, -60, 0],
            face: Some(Face::South),
            content: DecorationContent::ItemFrame {
                item: "minecraft:diamond".into(),
                invisible: true,
                allow_take: true,
            },
        },
        Decoration {
            id: painting,
            position: [2, -60, 0],
            face: Some(Face::South),
            content: DecorationContent::Painting {
                variant: "kebab".into(),
            },
        },
        Decoration {
            id: art,
            position: [4, -60, 0],
            face: Some(Face::South),
            content: DecorationContent::MapArt { colors },
        },
    ];
    let world = store.world(meta.id);
    fs::create_dir_all(world.join("data"))?;
    fs::write(world.join("data/map_12.dat"), b"existing map")?;
    store.save(&mut doc, &Cover::Keep)?;
    store.save(&mut doc, &Cover::Keep)?;
    assert_eq!(fs::read(world.join("data/map_12.dat"))?, b"existing map");
    assert!(!world.join("data/map_14.dat").exists());
    let read_nbt = |name: &str| -> Result<HashMap<String, Value>> {
        Ok(fastnbt::from_reader(GzDecoder::new(fs::File::open(
            world.join("data").join(name),
        )?))?)
    };
    let map = read_nbt("map_13.dat")?;
    let Value::Compound(data) = &map["data"] else {
        panic!("map data missing")
    };
    assert_eq!(data["locked"], Value::Byte(1));
    let Value::ByteArray(pixels) = &data["colors"] else {
        panic!("map pixels missing")
    };
    assert_eq!(pixels.len(), 128 * 128);
    let counts = read_nbt("idcounts.dat")?;
    let Value::Compound(data) = &counts["data"] else {
        panic!("map counter missing")
    };
    assert_eq!(data["map"], Value::Int(13));
    let functions = world.join("datapacks/voxel_atlas/data/voxel_atlas/functions/decorations");
    let apply = |id| fs::read_to_string(functions.join(format!("{id}/apply.mcfunction")));
    let sign_function = apply(sign)?;
    assert!(sign_function.contains("Text1:") && sign_function.contains("Text4:"));
    assert!(!sign_function.contains("Text2:"));
    let frame_function = apply(frame)?;
    assert!(
        frame_function.contains("Facing:3b,Invisible:1b,Fixed:0b,Item:{id:\"minecraft:diamond\"")
    );
    assert!(apply(painting)?.contains("facing:0b,variant:\"minecraft:kebab\""));
    assert!(
        apply(art)?.contains("Fixed:1b,Item:{id:\"minecraft:filled_map\",Count:1b,tag:{map:13}")
    );
    let tick = fs::read_to_string(functions.join("tick.mcfunction"))?;
    assert!(tick.contains("#voxel_atlas:painting_air"));
    assert!(tick.contains("unless entity @e[type=minecraft:painting"));
    let wide = Decoration {
        id: Uuid::nil(),
        position: [2, 3, 4],
        face: Some(Face::North),
        content: DecorationContent::Painting {
            variant: "skeleton".into(),
        },
    };
    let cells: Vec<_> = wide.painting_cells([4, 3]).collect();
    assert_eq!(cells.len(), 12);
    assert_eq!(cells[0], ([3, 2, 4], [3, 2, 5]));
    assert_eq!(cells[11], ([0, 4, 4], [0, 4, 5]));
    assert!(tick.contains(&format!(
        "unless data storage voxel_atlas:decorations d_{}{{revision:",
        frame.simple()
    )));

    let archive = directory.path().join("gallery.zip");
    store.export(&doc.meta, &archive)?;
    let imported = store.import(&archive)?;
    assert_eq!(imported.decorations.len(), 4);
    assert!(store.world(imported.id).join("data/map_13.dat").is_file());
    Ok(())
}

#[test]
fn saving_flat_edits_preserves_displayed_chunks() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Flat preview".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let near = [2, -50, 2];
    let in_preview = [80, -40, 0];
    let far = [360, -20, -390];
    let block = "minecraft:stone";
    for position in [near, in_preview, far] {
        assert!(doc.world.set(position, block));
    }
    store.save(&mut doc, &Cover::Keep)?;
    assert!(doc.world.edits.is_empty());
    assert_eq!(doc.world.block(near), block);
    assert_eq!(doc.world.block(in_preview), block);
    assert!(doc.world.height[1] >= in_preview[1]);
    doc.world.load_area(far[0], far[2])?;
    assert_eq!(doc.world.block(far), block);
    assert!(doc.world.set(far, minecraft::AIR));
    store.save(&mut doc, &Cover::Keep)?;
    assert_eq!(doc.world.block(far), minecraft::AIR);
    doc.world.load_area(0, 0)?;
    assert_eq!(doc.world.block(near), block);
    assert_eq!(doc.world.block(in_preview), block);
    Ok(())
}

#[test]
fn humanoid_resource_pack_upgrades_legacy_skin_layout() -> Result<()> {
    use std::io::Write;
    use voxel_atlas::project::{preset_skin, CreatureKind};

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Skin upgrade".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let mut npc = Entry::new(Kind::Creature, "Steve", "minecraft:armor_stand");
    npc.creature.kind = CreatureKind::Humanoid;
    npc.creature.skin.pixels = preset_skin("steve").unwrap();
    npc.creature.spawn = Some([0, -60, 0]);
    let id = npc.id;
    doc.meta.entries.push(npc);
    store.save(&mut doc, &Cover::Keep)?;
    let path = store.world(doc.meta.id).join("resources.zip");
    let mut legacy = zip::ZipWriter::new(fs::File::create(&path)?);
    let options = zip::write::SimpleFileOptions::default();
    legacy.start_file("assets/voxel_atlas/atlas_generated.json", options)?;
    legacy.write_all(b"{}")?;
    let previous = format!("assets/voxel_atlas/textures/skins/{id}.png");
    legacy.start_file(&previous, options)?;
    drop(legacy.finish()?);

    assert!(store.open(doc.meta.clone())?.dirty);
    store.export(&doc.meta, &directory.path().join("world.zip"))?;
    assert!(!store.open(doc.meta.clone())?.dirty);
    let mut resources = ZipArchive::new(fs::File::open(&path)?)?;
    assert!(resources.by_name(&previous).is_err());
    let model: serde_json::Value = serde_json::from_reader(
        resources.by_name(&format!("assets/voxel_atlas/models/skins/{id}.json"))?,
    )?;
    let texture = model["textures"]["skin"].as_str().unwrap();
    let (namespace, sprite) = texture.split_once(':').unwrap();
    assert!(sprite.starts_with("item/"));
    let mut png = Vec::new();
    resources
        .by_name(&format!("assets/{namespace}/textures/{sprite}.png"))?
        .read_to_end(&mut png)?;
    assert_eq!(
        image::load_from_memory(&png)?.to_rgba8().dimensions(),
        (64, 64)
    );
    Ok(())
}

#[test]
fn creates_places_saves_and_reopens_1194_world() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let map = store.create(
        Details {
            name: "&aSpring Heights".into(),
            description: "A small test world".into(),
            author: "Atlas".into(),
        },
        &Cover::Keep,
    )?;
    let mut document = store.open(map.clone())?;
    let position: Pos = [3, -60, -2];
    ensure!(document.world.set(position, "minecraft:oak_planks"));
    let stairs: Pos = [4, -60, -2];
    let stair_state =
        "minecraft:oak_stairs[facing=east,half=top,shape=outer_left,waterlogged=false]";
    ensure!(document.world.set(stairs, stair_state));
    store.save(&mut document, &Cover::Keep)?;
    let level = minecraft::read_level(&store.world(map.id))?;
    ensure!(
        minecraft::level_name(&level)? == "§aSpring Heights",
        "name {:?}, keys {:?}",
        minecraft::level_name(&level)?,
        level.keys().collect::<Vec<_>>()
    );
    let reopened = store.open(map.clone())?;
    ensure!(reopened.world.block(position) == "minecraft:oak_planks");
    ensure!(
        reopened.world.block(stairs) == stair_state,
        "stairs state was not preserved: {}",
        reopened.world.block(stairs)
    );
    ensure!(reopened.world.block([3, -64, -2]) == "minecraft:bedrock");
    Ok(())
}

#[test]
fn exported_world_roundtrips_as_a_safe_importable_zip() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let map = store.create(
        Details {
            name: "&6Cedar &aGrove".into(),
            description: "Description for the exported map".into(),
            author: "Voxel Atlas".into(),
        },
        &Cover::Keep,
    )?;
    let archive = directory.path().join("world.zip");
    store.export(&map, &archive)?;
    let imported = store.import(&archive)?;
    ensure!(imported.id != map.id);
    ensure!(
        imported.details.name == map.details.name,
        "imported {:?}, original {:?}",
        imported.details.name,
        map.details.name
    );
    let world = store.world(imported.id);
    let mut document = store.open(imported)?;
    let position: Pos = [1, -60, 1];
    ensure!(document.world.set(position, "minecraft:stone"));
    store.save(&mut document, &Cover::Keep)?;
    let listed = store.list()?;
    let reopened = store.open(listed.into_iter().find(|meta| meta.id != map.id).unwrap())?;
    ensure!(reopened.world.block(position) == "minecraft:stone");
    ensure!(world.join("datapacks/voxel_atlas/pack.mcmeta").is_file());
    Ok(())
}

#[test]
fn missing_level_dat_returns_a_clear_error() {
    let directory = tempfile::tempdir().unwrap();
    assert!(minecraft::read_level(directory.path()).is_err());
}

#[test]
fn project_entries_generate_datapack_resourcepack_and_animation_files() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let map = store.create(
        Details {
            name: "Authoring".into(),
            ..Details::default()
        },
        &Cover::Keep,
    )?;
    let mut document = store.open(map.clone())?;
    let mut block = Entry::new(Kind::Block, "绘制方块", "minecraft:stone");
    let block_id = block.id;
    block.block.texture_enabled = true;
    block.block.pixels = vec![[180, 90, 40, 255]; 256];
    block.script = "message @s \"block clicked\"".into();
    let mut mob = Entry::new(Kind::Creature, "测试猪", "minecraft:pig");
    mob.creature.health = 35.;
    mob.script = "say mob spawned".into();
    let mut animation = Entry::new(Kind::Animation, "出现动画", "");
    let animation_id = animation.id;
    animation.animation.actors.push(mob.id);
    animation.animation.duration = 20;
    animation
        .animation
        .keyframes
        .push(voxel_atlas::project::Keyframe {
            actor: Some(mob.id),
            tick: 0,
            sound: "minecraft:block.note_block.harp".into(),
            command: "message @s \"frame\"".into(),
            ..Default::default()
        });
    animation
        .animation
        .keyframes
        .push(voxel_atlas::project::Keyframe {
            actor: Some(mob.id),
            tick: 10,
            position: [10.0, 0.0, 0.0],
            rotation: [90.0, 0.0],
            ..Default::default()
        });
    let binding = BlockBinding {
        id: Uuid::new_v4(),
        position: [0, -60, 0],
        block: "minecraft:grass_block".into(),
        preset: Some(block.id),
        script: "message @s \"clicked\"".into(),
        events: Vec::new(),
    };
    document.meta.entries.extend([block, mob, animation]);
    document.meta.bindings.push(binding);
    document.dirty = true;
    store.save(&mut document, &Cover::Keep)?;
    let world = store.world(map.id);
    assert!(world
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions/tick.mcfunction")
        .is_file());
    assert!(world
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions/animations/tick.mcfunction")
        .is_file());
    let animation_root = world.join(format!(
        "datapacks/voxel_atlas/data/voxel_atlas/functions/animations/{animation_id}"
    ));
    let frame = fs::read_to_string(animation_root.join("frames/5.mcfunction"))?;
    assert!(frame.contains("tp @e[tag=va_track_"));
    assert!(frame.contains("~5.00000 ~0.00000 ~0.00000"));
    let first = fs::read_to_string(animation_root.join("frames/0.mcfunction"))?;
    assert!(first.contains("playsound minecraft:block.note_block.harp"));
    assert!(!frame.contains("message @s \"frame\""));
    assert!(!first.contains("message @s \"frame\""));
    assert!(!animation_root.join("code/0.mcfunction").exists());
    let generated_object = fs::read_to_string(world.join(format!(
        "datapacks/voxel_atlas/data/voxel_atlas/functions/objects/{block_id}.mcfunction"
    )))?;
    assert!(generated_object.contains("item_display:\"fixed\""));
    let archive = fs::File::open(world.join("resources.zip"))?;
    let mut archive = ZipArchive::new(archive)?;
    assert!(archive
        .by_name("assets/voxel_atlas/atlas_generated.json")
        .is_ok());
    assert!(archive
        .file_names()
        .any(|name| name.starts_with("assets/voxel_atlas/textures/block/")));
    Ok(())
}

#[test]
fn route_motion_and_typed_cues_compile_without_camera_or_command_actions() -> Result<()> {
    use voxel_atlas::project::{
        AnimationConfig, AnimationCue, AnimationMotion, AnimationOperation, AnimationRoute,
        AnimationSubject, AnimationTimeline, AnimationTrack, SoundSource,
    };

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Route runtime".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let track = AnimationTrack::new(
        "移动方块",
        AnimationSubject::Block("minecraft:stone".into()),
        None,
    );
    let track_id = track.id;
    let route = AnimationRoute {
        points: vec![[0., 0., 0.], [4., 0., 0.]],
        smooth: false,
        ..Default::default()
    };
    let motion = AnimationMotion {
        track: track_id,
        route: route.id,
        start: 0,
        duration: 20,
        orient: true,
        ..Default::default()
    };
    let mut animation = Entry::new(Kind::Animation, "路线演示", "");
    let animation_id = animation.id;
    animation.animation = AnimationConfig {
        duration: 20,
        timeline: Some(AnimationTimeline {
            tracks: vec![track],
            routes: vec![route],
            motions: vec![motion],
            cues: vec![
                AnimationCue {
                    tick: 5,
                    target: Some(track_id),
                    action: AnimationOperation::Sound {
                        sound: "minecraft:block.note_block.harp".into(),
                        source: SoundSource::Master,
                        volume: 1.,
                        pitch: 1.,
                    },
                    ..Default::default()
                },
                AnimationCue {
                    tick: 10,
                    target: Some(track_id),
                    action: AnimationOperation::Visible { visible: false },
                    ..Default::default()
                },
                AnimationCue {
                    tick: 15,
                    target: None,
                    action: AnimationOperation::Broadcast {
                        channel: "intro".into(),
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    doc.meta.entries.push(animation);
    store.save(&mut doc, &Cover::Keep)?;
    let functions = store
        .world(doc.meta.id)
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions");
    let root = functions.join(format!("animations/{animation_id}"));
    let frame5 = fs::read_to_string(root.join("frames/5.mcfunction"))?;
    assert!(frame5.contains("playsound minecraft:block.note_block.harp master"));
    assert!(frame5.contains("tp @e[tag=va_track_") && frame5.contains("-90.0000"));
    let frame10 = fs::read_to_string(root.join("frames/10.mcfunction"))?;
    assert!(frame10.contains("view_range:0.0f"));
    assert!(frame10.contains("~2.00000 ~0.00000 ~0.00000 -90.0000"));
    let frame15 = fs::read_to_string(root.join("frames/15.mcfunction"))?;
    assert!(frame15.contains("function voxel_atlas:logic/broadcast/"));
    assert!(!frame15.contains("command"));
    for control in ["pause", "resume", "stop", "release"] {
        assert!(root.join(format!("{control}.mcfunction")).is_file());
    }
    let tick = fs::read_to_string(root.join("tick.mcfunction"))?;
    assert!(!tick.contains("spectate") && !tick.contains("gamemode"));
    let start = fs::read_to_string(root.join("start.mcfunction"))?;
    let end = fs::read_to_string(root.join("end.mcfunction"))?;
    assert!(start.contains("forceload add"));
    assert!(end.contains("forceload remove"));
    assert!(end.contains("data.va_owner.item") || end.contains("scoreboard players set"));
    let world_functions = fs::read_to_string(functions.join("tick.mcfunction"))?;
    assert!(!world_functions.contains("animations/camera"));
    let load = fs::read_to_string(functions.join("load.mcfunction"))?;
    assert!(load.contains("function voxel_atlas:animations/stop_all"));
    let stop_all = fs::read_to_string(functions.join("animations/stop_all.mcfunction"))?;
    assert!(stop_all.contains(&format!("animations/{animation_id}/stop")));
    Ok(())
}

#[test]
fn legacy_animation_is_backed_up_before_text_commands_are_removed() -> Result<()> {
    use voxel_atlas::project::{
        AnimationConfig, AnimationSubject, AnimationTimeline, AnimationTrack, Keyframe,
    };

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Legacy migration".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let track = AnimationTrack::new(
        "Walker",
        AnimationSubject::Block("minecraft:stone".into()),
        None,
    );
    let track_id = track.id;
    let mut animation = Entry::new(Kind::Animation, "Legacy", "");
    animation.animation = AnimationConfig {
        timeline: Some(AnimationTimeline {
            tracks: vec![track],
            ..Default::default()
        }),
        keyframes: vec![Keyframe {
            actor: Some(track_id),
            tick: 3,
            ..Default::default()
        }],
        ..Default::default()
    };
    let animation_id = animation.id;
    doc.meta.entries.push(animation);
    store.save(&mut doc, &Cover::Keep)?;

    let project_dir = store.world(doc.meta.id).parent().unwrap().to_path_buf();
    let project_file = project_dir.join("project.json");
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&project_file)?)?;
    let entry = raw["entries"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == animation_id.to_string())
        .unwrap();
    entry["animation"]["keyframes"][0]["command"] = "say cannot run".into();
    entry["animation"]["keyframes"][0]["sound"] = "minecraft:block.note_block.harp".into();
    fs::write(&project_file, serde_json::to_vec_pretty(&raw)?)?;

    let listed = store
        .list()?
        .into_iter()
        .find(|meta| meta.id == doc.meta.id)
        .unwrap();
    let mut migrated = store.open(listed)?;
    assert!(migrated.dirty);
    let backup = fs::read_to_string(project_dir.join("project.json.before-animation-v2.bak"))?;
    assert!(backup.contains("say cannot run"));
    let config = &migrated.meta.entry(animation_id).unwrap().animation;
    assert!(config.keyframes[0].command.is_empty());
    assert!(config.keyframes[0].sound.is_empty());
    let timeline = config.timeline.as_ref().unwrap();
    assert_eq!(timeline.cues.len(), 1);
    assert!(matches!(
        timeline.cues[0].action,
        voxel_atlas::project::AnimationOperation::Sound { .. }
    ));
    store.save(&mut migrated, &Cover::Keep)?;
    let saved = fs::read_to_string(&project_file)?;
    assert!(!saved.contains("say cannot run"));
    assert!(!saved.contains("\"command\":\"say cannot run\""));
    Ok(())
}

#[test]
fn scene_actor_library_expands_one_asset_into_independent_performers() -> Result<()> {
    use voxel_atlas::project::{
        preset_skin, AnimationConfig, AnimationSubject, AnimationTimeline, AnimationTrack,
        CreatureKind, SceneActor,
    };

    let directory = tempfile::tempdir()?;
    let store = Store::new(directory.path().join("projects"))?;
    let meta = store.create(
        Details {
            name: "Scene actors".into(),
            ..Default::default()
        },
        &Cover::Keep,
    )?;
    let mut doc = store.open(meta)?;
    let mut pig = Entry::new(Kind::Creature, "Pig", "minecraft:pig");
    pig.creature.kind = CreatureKind::Animal;
    pig.creature.model = "minecraft:pig".into();
    pig.creature
        .parts
        .push(voxel_atlas::project::ModelPart::default());
    let pig_id = pig.id;
    let mut humanoid = Entry::new(Kind::Creature, "Hero", "minecraft:armor_stand");
    humanoid.creature.kind = CreatureKind::Humanoid;
    humanoid.creature.skin.pixels = preset_skin("steve").unwrap();
    let humanoid_id = humanoid.id;
    let assets = vec![pig, humanoid.clone()];

    let mut scene = Entry::new(Kind::Animation, "Stage play", "");
    scene.animation = AnimationConfig {
        duration: 20,
        timeline: Some(AnimationTimeline::default()),
        ..Default::default()
    };
    let mut first = AnimationTrack::new("Left pig", AnimationSubject::Project(pig_id), None);
    first.offset = [-4., 0., 0.];
    first.scene = Some(SceneActor {
        initial_visible: false,
        base_yaw: 30.,
        ..Default::default()
    });
    let first_id = scene.animation.add_scene_actor(first, &assets);
    let mut second = AnimationTrack::new("Right pig", AnimationSubject::Project(pig_id), None);
    second.offset = [4., 0., 0.];
    let second_id = scene.animation.add_scene_actor(second, &assets);
    let copy_id = scene.animation.duplicate_actor(second_id).unwrap();
    let hero = AnimationTrack::new("Hero", AnimationSubject::Project(humanoid_id), None);
    let hero_id = scene.animation.add_scene_actor(hero, &assets);
    assert_eq!(scene.animation.actor_roots().len(), 4);
    assert_ne!(first_id, second_id);
    assert_ne!(copy_id, second_id);
    let hero_children = scene.animation.actor_descendants(hero_id);
    assert_eq!(hero_children.len(), 7);
    scene.animation.validate_timeline()?;
    scene.animation.validate_stage()?;
    let scene_id = scene.id;
    doc.meta
        .entries
        .extend([assets[0].clone(), humanoid, scene]);
    store.save(&mut doc, &Cover::Keep)?;

    let functions = store
        .world(doc.meta.id)
        .join("datapacks/voxel_atlas/data/voxel_atlas/functions/animations");
    let start = fs::read_to_string(functions.join(format!("{scene_id}/start.mcfunction")))?;
    for actor in [first_id, second_id, copy_id, hero_id] {
        assert!(
            start.contains(&format!(
                "va_track_{}_{}",
                scene_id.simple(),
                actor.simple()
            )),
            "missing actor root {actor}"
        );
    }
    assert!(start.contains("va_track_") && start.contains("_part"));
    assert!(start.contains("forceload add"));
    let end = fs::read_to_string(functions.join(format!("{scene_id}/end.mcfunction")))?;
    assert!(end.contains("forceload remove"));
    assert!(start.contains("Invisible:1b"));
    assert!(start.contains("view_range:0.0f"));
    let first_tag = format!("va_track_{}_{}_part", scene_id.simple(), first_id.simple());
    let second_tag = format!("va_track_{}_{}_part", scene_id.simple(), second_id.simple());
    assert!(start.contains(&first_tag) && start.contains(&second_tag));
    let reloaded = store.open(
        store
            .list()?
            .into_iter()
            .find(|m| m.id == doc.meta.id)
            .unwrap(),
    )?;
    let saved = &reloaded.meta.entry(scene_id).unwrap().animation;
    assert_eq!(saved.scene_version, 3);
    assert_eq!(saved.actor_roots().len(), 4);
    assert!(
        !saved
            .timeline
            .as_ref()
            .unwrap()
            .tracks
            .iter()
            .find(|track| track.id == first_id)
            .unwrap()
            .scene
            .as_ref()
            .unwrap()
            .initial_visible
    );
    Ok(())
}
