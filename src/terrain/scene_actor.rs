use super::{
    append_animated_animal_model, push_cube, Atlas, EntityAtlas, SkinAtlas, Vertex, FACES,
};
use crate::model::{ModelEvaluator, ModelProfile, NodePose, PoseMap};
use crate::project::{
    skin_part_elements, AnimationOperation, AnimationPose, AnimationSampler, AnimationSubject,
    AnimationTimeline, CreatureKind, Entry, HumanoidPart, Kind,
};
use eframe::egui::Rect;
use glam::{IVec3, Quat, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

pub(crate) struct StageActorMeshes {
    pub atlas: Vec<Vertex>,
    pub animal: Vec<Vertex>,
    pub human: Vec<Vertex>,
    pub bounds: HashMap<Uuid, ([f32; 3], [f32; 3])>,
}

fn visible_at(
    timeline: &AnimationTimeline,
    root: &crate::project::AnimationTrack,
    tick: u32,
) -> bool {
    let mut visible = root
        .scene
        .as_ref()
        .is_none_or(|scene| scene.initial_visible);
    let members: Vec<Uuid> = timeline
        .tracks
        .iter()
        .filter(|track| {
            let mut current = Some(track.id);
            let mut guard = 0;
            while let Some(id) = current {
                if id == root.id {
                    return true;
                }
                guard += 1;
                if guard > timeline.tracks.len() {
                    return false;
                }
                current = timeline
                    .tracks
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.parent);
            }
            false
        })
        .map(|track| track.id)
        .collect();
    let mut cues: Vec<_> = timeline
        .cues
        .iter()
        .filter(|cue| {
            cue.tick <= tick && cue.target.is_some_and(|target| members.contains(&target))
        })
        .collect();
    cues.sort_by_key(|cue| cue.tick);
    for cue in cues {
        if let AnimationOperation::Visible { visible: value } = cue.action {
            visible = value;
        }
    }
    visible
}

fn rotate_and_scale(vertices: &mut [Vertex], pivot: Vec3, rotation: Quat, root: Vec3, scale: f32) {
    for vertex in vertices {
        let point = Vec3::from_array(vertex.position);
        let rotated = pivot + rotation * (point - pivot);
        vertex.position = (root + (rotated - root) * scale).to_array();
    }
}

fn record_bounds(out: &mut StageActorMeshes, id: Uuid, starts: (usize, usize, usize)) {
    let starts = [starts.0, starts.1, starts.2];
    let buffers = [&out.atlas, &out.animal, &out.human];
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for (index, buffer) in buffers.iter().enumerate() {
        for vertex in &buffer[starts[index]..] {
            let point = Vec3::from_array(vertex.position);
            min = min.min(point);
            max = max.max(point);
            any = true;
        }
    }
    if any && min.is_finite() && max.is_finite() {
        out.bounds.insert(id, (min.to_array(), max.to_array()));
    }
}

fn tile_uv(tile: Rect, texture: [u32; 2], uv: [f32; 2]) -> [f32; 2] {
    [
        tile.min.x + tile.width() * (uv[0] / texture[0].max(1) as f32),
        tile.min.y + tile.height() * (uv[1] / texture[1].max(1) as f32),
    ]
}

#[allow(clippy::too_many_arguments)]
fn append_custom_model(
    vertices: &mut Vec<Vertex>,
    base: Vec3,
    model: &crate::model::ModelConfig,
    tile: Rect,
    texture: [u32; 2],
    timeline: &AnimationTimeline,
    sampler: &AnimationSampler,
    tick: u32,
) {
    let mut poses = PoseMap::new();
    for track in &timeline.tracks {
        let Some(node) = track.model_part else {
            continue;
        };
        let Some(pose) = sampler.local(track.id, tick as f32) else {
            continue;
        };
        let (x, y, z) = pose.rotation.to_euler(glam::EulerRot::XYZ);
        poses.insert(
            node,
            NodePose {
                rotation: [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                position: (pose.position * 16.).to_array(),
            },
        );
    }
    let profile = if model.nodes.iter().any(|node| node.kind.is_group()) {
        ModelProfile::Rigged
    } else {
        ModelProfile::Static
    };
    let evaluator = ModelEvaluator::new(model, profile, &poses);
    let scene = evaluator.scene();
    for cube in scene.cubes {
        if !cube.visible || !cube.export {
            continue;
        }
        for face in &cube.faces {
            let shade = if face.normal.y > 0.5 {
                1.0
            } else if face.normal.y < -0.5 {
                0.55
            } else if face.normal.z.abs() > 0.5 {
                0.8
            } else {
                0.72
            };
            for index in [0, 1, 2, 0, 2, 3] {
                let corner = face.corners[index];
                let local = Vec3::new(corner.x / 16. - 0.5, corner.y / 16., corner.z / 16. - 0.5);
                vertices.push(Vertex {
                    position: (base + local).to_array(),
                    uv: tile_uv(tile, texture, [face.uv[index].x, face.uv[index].y]),
                    shade,
                });
            }
        }
    }
}

fn append_textured_cube(vertices: &mut Vec<Vertex>, base: Vec3, tile: Rect, texture: [u32; 2]) {
    let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
    for &(_, corners, shade) in FACES.iter() {
        for index in [0, 1, 2, 0, 2, 3] {
            let corner = Vec3::from_array(corners[index]);
            let point = Vec3::new(corner.x - 0.5, corner.y, corner.z - 0.5);
            vertices.push(Vertex {
                position: (base + point).to_array(),
                uv: tile_uv(
                    tile,
                    texture,
                    [
                        uv[index][0] * texture[0] as f32,
                        uv[index][1] * texture[1] as f32,
                    ],
                ),
                shade,
            });
        }
    }
}

fn append_item_sprite(vertices: &mut Vec<Vertex>, base: Vec3, tile: Rect, texture: [u32; 2]) {
    for (z, flip) in [(-0.025_f32, false), (0.025_f32, true)] {
        let corners = [(-0.5, 0.0), (0.5, 0.0), (0.5, 1.0), (-0.5, 1.0)];
        let uvs = if flip {
            [[1., 1.], [0., 1.], [0., 0.], [1., 0.]]
        } else {
            [[0., 1.], [1., 1.], [1., 0.], [0., 0.]]
        };
        for index in [0, 1, 2, 0, 2, 3] {
            vertices.push(Vertex {
                position: (base + Vec3::new(corners[index].0, corners[index].1, z)).to_array(),
                uv: tile_uv(
                    tile,
                    texture,
                    [
                        uvs[index][0] * texture[0] as f32,
                        uvs[index][1] * texture[1] as f32,
                    ],
                ),
                shade: if flip { 0.8 } else { 0.95 },
            });
        }
    }
}

/// Build full actor models for the current tick using the exact same baked
/// animation sampler that drives in-game playback. Geometry is in preview
/// world-space relative to `origin`.
pub(crate) fn stage_actor_meshes(
    entries: &[Entry],
    timeline: &AnimationTimeline,
    poses: &HashMap<Uuid, AnimationPose>,
    sampler: &AnimationSampler,
    tick: u32,
    anchor: [f64; 3],
    origin: IVec3,
    skins: &SkinAtlas,
    entities: &EntityAtlas,
    atlas: &Atlas,
) -> StageActorMeshes {
    let mut out = StageActorMeshes {
        atlas: Vec::new(),
        animal: Vec::new(),
        human: Vec::new(),
        bounds: HashMap::new(),
    };
    let anchor = Vec3::new(
        (anchor[0] - origin.x as f64) as f32,
        (anchor[1] - origin.y as f64) as f32,
        (anchor[2] - origin.z as f64) as f32,
    );
    for root in timeline.tracks.iter().filter(|track| {
        track.parent.is_none()
            && !matches!(
                track.subject,
                AnimationSubject::HumanoidPart(..) | AnimationSubject::Camera
            )
    }) {
        let starts = (out.atlas.len(), out.animal.len(), out.human.len());
        if !visible_at(timeline, root, tick) {
            continue;
        }
        let Some(entry_id) = root.subject.entry_id() else {
            continue;
        };
        let Some(entry) = entries.iter().find(|entry| entry.id == entry_id) else {
            continue;
        };
        let Some(root_pose) = poses.get(&root.id) else {
            continue;
        };
        let base = anchor + root_pose.position;
        let scale = root.scene.as_ref().map_or(1., |scene| scene.scale);
        if entry.model.enabled {
            if let Some((tile, texture)) = skins.model_tile(entry.id) {
                let start = out.human.len();
                append_custom_model(
                    &mut out.human,
                    base,
                    &entry.model,
                    tile,
                    texture,
                    timeline,
                    sampler,
                    tick,
                );
                rotate_and_scale(
                    &mut out.human[start..],
                    base,
                    root_pose.rotation,
                    base,
                    scale,
                );
                record_bounds(&mut out, root.id, starts);
                continue;
            }
        }
        if entry.kind == Kind::Block && entry.block.texture_enabled {
            if let Some((tile, texture)) = skins.block_tile(entry.id) {
                let start = out.human.len();
                append_textured_cube(&mut out.human, base, tile, texture);
                rotate_and_scale(
                    &mut out.human[start..],
                    base,
                    root_pose.rotation,
                    base,
                    scale,
                );
                record_bounds(&mut out, root.id, starts);
                continue;
            }
        }
        if entry.kind == Kind::Item && !entry.model.enabled {
            if let Some((tile, texture)) = skins.item_tile(entry.id) {
                let start = out.human.len();
                append_item_sprite(&mut out.human, base, tile, texture);
                rotate_and_scale(
                    &mut out.human[start..],
                    base,
                    root_pose.rotation,
                    base,
                    scale,
                );
                record_bounds(&mut out, root.id, starts);
                continue;
            }
        }
        if entry.kind == Kind::Creature {
            if entry.creature.kind == CreatureKind::Humanoid {
                let Some(tile) = skins.tile(entry.id) else {
                    record_bounds(&mut out, root.id, starts);
                    continue;
                };
                let Some(texture) = skins.size(entry.id) else {
                    record_bounds(&mut out, root.id, starts);
                    continue;
                };
                for part in HumanoidPart::ALL {
                    let joint = timeline.tracks.iter().find(|track| {
                        matches!(
                            track.subject,
                            AnimationSubject::HumanoidPart(id, p) if id == entry.id && p == part
                        )
                    });
                    let pose = joint
                        .and_then(|track| poses.get(&track.id))
                        .cloned()
                        .unwrap_or_else(|| {
                            let pivot = part.pivot();
                            let body = HumanoidPart::Body.pivot();
                            let mut fallback = root_pose.clone();
                            fallback.position += (pivot - body) / 16.;
                            fallback
                        });
                    let part_base = anchor + pose.position;
                    let start = out.human.len();
                    for cube in skin_part_elements(entry.creature.skin.slim, part) {
                        push_cube(&mut out.human, part_base, tile, texture, &cube);
                    }
                    rotate_and_scale(
                        &mut out.human[start..],
                        part_base,
                        pose.rotation,
                        base,
                        scale,
                    );
                }
                record_bounds(&mut out, root.id, starts);
                continue;
            }
            if !entry.creature.kind.eq(&CreatureKind::Animal) {
                record_bounds(&mut out, root.id, starts);
                continue;
            }
            let start = out.animal.len();
            if let (Some(tile), Some(size)) = (
                entities.tile(&entry.creature.model),
                entities.size(&entry.creature.model),
            ) {
                let speed = if tick > 0 {
                    sampler
                        .sample(tick.saturating_sub(1) as f32)
                        .get(&root.id)
                        .map_or(0., |previous| {
                            (root_pose.position - previous.position).truncate().length()
                        })
                } else {
                    0.
                };
                append_animated_animal_model(
                    &mut out.animal,
                    &entry.creature.model,
                    base,
                    tile,
                    size,
                    tick as f32,
                    speed,
                );
            }
            rotate_and_scale(
                &mut out.animal[start..],
                base,
                root_pose.rotation,
                base,
                scale,
            );
            record_bounds(&mut out, root.id, starts);
            continue;
        }
        if entry.kind == Kind::Block {
            let start = out.atlas.len();
            let block = entry.identifier.as_str();
            if let Some(quads) = atlas.special_quads(block) {
                for quad in quads {
                    for index in [0, 1, 2, 0, 2, 3] {
                        let corner = Vec3::from_array(quad.corners[index]);
                        let local = Vec3::new(corner.x - 0.5, corner.y, corner.z - 0.5);
                        out.atlas.push(Vertex {
                            position: (base + local).to_array(),
                            uv: quad.uvs[index],
                            shade: quad.shade,
                        });
                    }
                }
            } else {
                let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
                for (face, &(_, corners, shade)) in FACES.iter().enumerate() {
                    let tile = atlas.tile(block, face);
                    for index in [0, 1, 2, 0, 2, 3] {
                        let corner = Vec3::from_array(corners[index]);
                        let local = Vec3::new(corner.x - 0.5, corner.y, corner.z - 0.5);
                        out.atlas.push(Vertex {
                            position: (base + local).to_array(),
                            uv: Atlas::uv(tile, uv[index]),
                            shade,
                        });
                    }
                }
            }
            rotate_and_scale(
                &mut out.atlas[start..],
                base,
                root_pose.rotation,
                base,
                scale,
            );
        }
        record_bounds(&mut out, root.id, starts);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{preset_skin, AnimationConfig, AnimationCue, Details, SceneActor};
    use crate::terrain::Atlas;
    use std::collections::{HashMap, HashSet};
    use std::sync::RwLock;

    fn empty_atlas() -> Atlas {
        Atlas {
            pixels: super::super::RgbaImage::new(1, 1),
            textures: HashMap::new(),
            models: HashMap::new(),
            blockstates: HashMap::new(),
            blocks: HashSet::new(),
            block_names: HashMap::new(),
            block_properties: HashMap::new(),
            icons: RwLock::new(HashMap::new()),
            thumbnails: RwLock::new(HashMap::new()),
            paintings: HashMap::new(),
            animation_items: RwLock::new(HashMap::new()),
            source: None,
        }
    }

    #[test]
    fn humanoid_actor_uses_skin_geometry_and_follows_root_and_visibility() {
        let mut entry = Entry::new(Kind::Creature, "Hero", "minecraft:armor_stand");
        entry.creature.kind = CreatureKind::Humanoid;
        entry.creature.skin.pixels = preset_skin("steve").unwrap();
        let entries = vec![entry];
        let mut animation = AnimationConfig::default();
        let mut track = crate::project::AnimationTrack::new(
            "Hero",
            AnimationSubject::Project(entries[0].id),
            None,
        );
        track.scene = Some(SceneActor::default());
        let root = animation.add_scene_actor(track, &entries);
        let timeline = animation.timeline.as_ref().unwrap();
        let sampler = crate::project::AnimationSampler::new(&animation).unwrap();
        let poses = sampler.sample(0.);
        let skins = SkinAtlas::from_entries(&entries);
        let entities = EntityAtlas::empty();
        let atlas = empty_atlas();
        let meshes = stage_actor_meshes(
            &entries,
            timeline,
            &poses,
            &sampler,
            0,
            [0.; 3],
            IVec3::ZERO,
            &skins,
            &entities,
            &atlas,
        );
        assert!(
            !meshes.human.is_empty(),
            "humanoid should have full skin geometry"
        );
        assert!(meshes
            .human
            .iter()
            .all(|vertex| vertex.position[1].is_finite()));
        let centroid_x = |vertices: &[Vertex]| {
            vertices
                .iter()
                .map(|vertex| vertex.position[0])
                .sum::<f32>()
                / vertices.len() as f32
        };
        let before = centroid_x(&meshes.human);
        animation.timeline.as_mut().unwrap().tracks[0].offset = [2., 0., 0.];
        let sampler = crate::project::AnimationSampler::new(&animation).unwrap();
        let poses = sampler.sample(0.);
        let moved = stage_actor_meshes(
            &entries,
            animation.timeline.as_ref().unwrap(),
            &poses,
            &sampler,
            0,
            [0.; 3],
            IVec3::ZERO,
            &skins,
            &entities,
            &atlas,
        );
        assert!((centroid_x(&moved.human) - before - 2.).abs() < 0.001);
        animation
            .timeline
            .as_mut()
            .unwrap()
            .cues
            .push(AnimationCue {
                tick: 1,
                target: Some(root),
                action: AnimationOperation::Visible { visible: false },
                ..Default::default()
            });
        let sampler = crate::project::AnimationSampler::new(&animation).unwrap();
        let poses = sampler.sample(1.);
        let hidden = stage_actor_meshes(
            &entries,
            animation.timeline.as_ref().unwrap(),
            &poses,
            &sampler,
            1,
            [0.; 3],
            IVec3::ZERO,
            &skins,
            &entities,
            &atlas,
        );
        assert!(
            hidden.human.is_empty(),
            "hidden cue should hide the whole actor"
        );
    }

    #[test]
    fn custom_model_and_item_actor_generate_textured_mesh_and_bounds() {
        let mut creature = Entry::new(Kind::Creature, "Custom", "minecraft:pig");
        creature.creature.kind = CreatureKind::Animal;
        creature.model.enabled = true;
        creature.model.texture_width = 16;
        creature.model.texture_height = 16;
        creature.model.texture = vec![[200, 100, 50, 255]; 16 * 16];
        creature.model.nodes = vec![crate::model::ModelNode::default()];

        let mut item = Entry::new(Kind::Item, "Painted", "minecraft:paper");
        item.item.as_mut().unwrap().pixels = vec![[20, 180, 220, 255]; 256];
        let entries = vec![creature, item];
        let skins = SkinAtlas::from_entries(&entries);
        assert!(skins.model_tile(entries[0].id).is_some());
        assert!(skins.item_tile(entries[1].id).is_some());
        let atlas = empty_atlas();
        let entities = EntityAtlas::empty();
        for entry in &entries {
            let mut animation = AnimationConfig::default();
            let mut track = crate::project::AnimationTrack::new(
                &entry.name,
                AnimationSubject::Project(entry.id),
                None,
            );
            track.scene = Some(SceneActor::default());
            animation.add_scene_actor(track, &entries);
            let sampler = AnimationSampler::new(&animation).unwrap();
            let poses = sampler.sample(0.);
            let meshes = stage_actor_meshes(
                &entries,
                animation.timeline.as_ref().unwrap(),
                &poses,
                &sampler,
                0,
                [0.; 3],
                IVec3::ZERO,
                &skins,
                &entities,
                &atlas,
            );
            assert!(!meshes.human.is_empty(), "{} should render", entry.name);
            assert_eq!(meshes.bounds.len(), 1);
            assert!(meshes
                .human
                .iter()
                .all(|vertex| vertex.uv.iter().all(|value| *value >= 0. && *value <= 1.)));
        }
    }
}
