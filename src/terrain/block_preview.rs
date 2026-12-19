use super::{
    append_animal_model, humanoid_mesh, Atlas, EntityAtlas, SkinAtlas, SpecialQuad, Vertex, FACES,
};
use crate::minecraft;
use crate::project::{
    AnimationConfig, AnimationSampler, AnimationSubject, CreatureKind, Entry, Kind, SkinConfig,
};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect};
use glam::{IVec3, Vec2, Vec3};
use image::RgbaImage;
use std::{fs::File, io::Read, sync::Arc};

const FACE_UV: [[f32; 2]; 4] = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];

#[derive(Clone, Copy, PartialEq)]
pub struct BlockPreviewCamera {
    pub yaw: f32,
    pub pitch: f32,
}

impl Default for BlockPreviewCamera {
    fn default() -> Self {
        Self {
            yaw: 0.64,
            pitch: 0.45,
        }
    }
}

impl Atlas {
    pub fn block_thumbnail(&self, ctx: &egui::Context, block: &str) -> egui::TextureHandle {
        if let Some(texture) = self.thumbnails.read().unwrap().get(block).cloned() {
            return texture;
        }
        let image = self.block_preview(block, None, BlockPreviewCamera::default(), 48);
        let texture = ctx.load_texture("方块缩略图", image, egui::TextureOptions::NEAREST);
        self.thumbnails
            .write()
            .unwrap()
            .insert(block.to_owned(), texture.clone());
        texture
    }

    pub fn block_preview(
        &self,
        block: &str,
        painted: Option<&[[u8; 4]]>,
        camera: BlockPreviewCamera,
        size: usize,
    ) -> ColorImage {
        let painted = painted.filter(|pixels| pixels.len() == 16 * 16);
        let quads = if painted.is_some() {
            // The exported model applies the painted texture to all six faces.
            FACES
                .iter()
                .map(|&(_, corners, shade)| SpecialQuad {
                    corners,
                    shade,
                    tile: 0,
                    uvs: FACE_UV,
                    cull: None,
                })
                .collect()
        } else {
            self.preview_quads(block)
        };
        let sample = |uv: Vec2| {
            if let Some(pixels) = painted {
                let [x, y] = uv.to_array().map(|value| (value * 16.) as usize);
                pixels[y.min(15) * 16 + x.min(15)]
            } else {
                let x = (uv.x * self.pixels.width() as f32) as u32;
                let y = (uv.y * self.pixels.height() as f32) as u32;
                self.pixels
                    .get_pixel(
                        x.min(self.pixels.width() - 1),
                        y.min(self.pixels.height() - 1),
                    )
                    .0
            }
        };
        render(&quads, camera, size, sample)
    }

    pub fn frame_thumbnail(&self, ctx: &egui::Context) -> egui::TextureHandle {
        const KEY: &str = "minecraft:item_frame";
        if let Some(texture) = self.thumbnails.read().unwrap().get(KEY).cloned() {
            return texture;
        }
        let slot = self.textures.get("item_frame").copied();
        let quads: Vec<_> = FACES
            .iter()
            .enumerate()
            .map(|(face, &(_, corners, shade))| {
                let tile = if face >= 4 {
                    slot.unwrap_or_else(|| self.tile("minecraft:oak_planks", face))
                } else {
                    self.tile("minecraft:oak_planks", face)
                };
                SpecialQuad {
                    corners: corners.map(|[x, y, z]| [x, y, z * 0.08]),
                    shade,
                    tile,
                    cull: None,
                    uvs: FACE_UV.map(|uv| Atlas::uv(tile, uv)),
                }
            })
            .collect();
        let image = render(&quads, BlockPreviewCamera::default(), 48, |uv| {
            sample_image(&self.pixels, uv)
        });
        let texture = ctx.load_texture("展示框缩略图", image, egui::TextureOptions::NEAREST);
        self.thumbnails
            .write()
            .unwrap()
            .insert(KEY.to_owned(), texture.clone());
        texture
    }

    fn preview_quads(&self, block: &str) -> Vec<SpecialQuad> {
        if minecraft::is_air(block) {
            return Vec::new();
        }
        let grass = minecraft::block_name(block) == "minecraft:grass_block"
            && !block.contains("snowy=true");
        if !grass {
            if let Some(mut quads) = self.special_quads(block) {
                // Doors occupy two world cells. The preview fits the whole model.
                if minecraft::block_name(block).ends_with("_door") {
                    let (other, offset) = if block.contains("half=upper") {
                        (block.replace("half=upper", "half=lower"), -1.)
                    } else {
                        let state = if block.contains("half=lower") {
                            block.to_owned()
                        } else {
                            minecraft::default_block_state(block)
                        };
                        (state.replace("half=lower", "half=upper"), 1.)
                    };
                    if let Some(other) = self.special_quads(&other) {
                        quads.extend(other.into_iter().map(|mut quad| {
                            for corner in &mut quad.corners {
                                corner[1] += offset;
                            }
                            quad
                        }));
                    }
                }
                return quads;
            }
        }
        FACES
            .iter()
            .enumerate()
            .map(|(face, &(_, corners, shade))| {
                let tile = self.tile(block, face);
                SpecialQuad {
                    corners,
                    shade,
                    tile,
                    uvs: FACE_UV.map(|uv| Atlas::uv(tile, uv)),
                    cull: None,
                }
            })
            .collect()
    }
}

impl EntityAtlas {
    pub fn model_thumbnail(&self, ctx: &egui::Context, model: &str) -> Option<egui::TextureHandle> {
        if let Some(texture) = self.thumbnails.read().unwrap().get(model).cloned() {
            return Some(texture);
        }
        let material = self.tile(model).zip(self.size(model));
        let (tile, size) =
            material.unwrap_or((Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)), [64, 64]));
        let mut vertices = Vec::new();
        append_animal_model(&mut vertices, model, Vec3::ZERO, tile, size);
        if vertices.is_empty() {
            return None;
        }
        let image = entity_preview(&vertices, |uv| {
            if material.is_some() {
                sample_image(&self.pixels, uv)
            } else {
                [156, 161, 174, 255]
            }
        });
        let texture = ctx.load_texture("生物缩略图", image, egui::TextureOptions::NEAREST);
        self.thumbnails
            .write()
            .unwrap()
            .insert(model.to_owned(), texture.clone());
        Some(texture)
    }
}

pub fn skin_preview(pixels: &[[u8; 4]], slim: bool) -> Option<ColorImage> {
    let mut entry = Entry::new(Kind::Creature, "", "minecraft:armor_stand");
    entry.creature.kind = CreatureKind::Humanoid;
    entry.creature.spawn = Some([0; 3]);
    entry.creature.skin = SkinConfig {
        pixels: pixels.to_vec(),
        slim,
        ..Default::default()
    };
    let skins = SkinAtlas::from_entries(std::slice::from_ref(&entry));
    let vertices = humanoid_mesh(&[entry], &skins, IVec3::ZERO, None);
    (!vertices.is_empty()).then(|| entity_preview(&vertices, |uv| sample_image(&skins.pixels, uv)))
}

fn entity_preview(vertices: &[Vertex], sample: impl Fn(Vec2) -> [u8; 4]) -> ColorImage {
    render(
        &vertex_quads(vertices),
        BlockPreviewCamera {
            yaw: 2.60,
            pitch: 0.28,
        },
        64,
        sample,
    )
}

fn vertex_quads(vertices: &[Vertex]) -> Vec<SpecialQuad> {
    vertices
        .chunks_exact(6)
        .map(|vertices| {
            let corners = [0, 1, 2, 5].map(|index| vertices[index]);
            SpecialQuad {
                tile: 0,
                corners: corners.map(|vertex| vertex.position),
                uvs: corners.map(|vertex| vertex.uv),
                shade: vertices[0].shade,
                cull: None,
            }
        })
        .collect()
}

pub fn animation_preview(
    atlas: &Atlas,
    entities: &EntityAtlas,
    entries: &[Entry],
    config: &AnimationConfig,
    tick: u32,
) -> ColorImage {
    animation_preview_with_pick(atlas, entities, entries, config, tick, None).0
}

pub(crate) fn animation_preview_with_pick(
    atlas: &Atlas,
    entities: &EntityAtlas,
    entries: &[Entry],
    config: &AnimationConfig,
    tick: u32,
    pick: Option<[usize; 2]>,
) -> (ColorImage, Option<uuid::Uuid>) {
    let timeline = config.timeline.as_ref().unwrap();
    let sampler = AnimationSampler::new(config).unwrap();
    let mut quads = Vec::new();
    let mut materials = Vec::new();
    let mut owners = Vec::new();
    let skins = SkinAtlas::from_entries(entries);
    let poses = sampler.sample(tick as f32);
    for track in &timeline.tracks {
        if track.model_part.is_some() {
            continue;
        }
        let pose = poses[&track.id];
        let (mut model, image, centered) = match &track.subject {
            AnimationSubject::Camera => continue,
            AnimationSubject::HumanoidRig(_) => continue,
            AnimationSubject::HumanoidPart(id, part) => {
                let Some((entry, tile)) = entries
                    .iter()
                    .find(|entry| entry.id == *id)
                    .zip(skins.tile(*id))
                else {
                    continue;
                };
                let mut vertices = Vec::new();
                for cube in crate::project::skin_part_elements(entry.creature.skin.slim, *part) {
                    super::push_cube(&mut vertices, Vec3::ZERO, tile, [64, 64], &cube);
                }
                (
                    vertex_quads(&vertices),
                    Material::Atlas(&skins.pixels),
                    true,
                )
            }
            AnimationSubject::Block(state) => (
                atlas.preview_quads(state),
                Material::Atlas(&atlas.pixels),
                false,
            ),
            AnimationSubject::Item(item) => (
                item_proxy(),
                atlas
                    .animation_item(item)
                    .map_or(Material::Missing, Material::Item),
                true,
            ),
            AnimationSubject::Project(id) => {
                let Some(entry) = entries.iter().find(|entry| entry.id == *id) else {
                    continue;
                };
                match entry.kind {
                    Kind::Block
                        if entry.block.texture_enabled && entry.block.pixels.len() == 256 =>
                    {
                        (cube(false), Material::Painted(&entry.block.pixels), true)
                    }
                    Kind::Block => (
                        atlas.preview_quads(&entry.block_state()),
                        Material::Atlas(&atlas.pixels),
                        false,
                    ),
                    Kind::Item
                        if entry
                            .item
                            .as_ref()
                            .is_some_and(|item| item.vanilla.is_some()) =>
                    {
                        (
                            item_proxy(),
                            entry
                                .item
                                .as_ref()
                                .and_then(|item| item.vanilla.as_ref())
                                .and_then(|item| atlas.animation_item(&item.base))
                                .map_or(Material::Missing, Material::Item),
                            true,
                        )
                    }
                    Kind::Item => (
                        item_proxy(),
                        entry
                            .item
                            .as_ref()
                            .filter(|item| item.pixels.len() == 256)
                            .map_or(Material::Missing, |item| Material::Painted(&item.pixels)),
                        true,
                    ),
                    Kind::Creature if entry.creature.kind == CreatureKind::Humanoid => {
                        let mut vertices = Vec::new();
                        if let Some(tile) = skins.tile(entry.id) {
                            for cube in crate::project::skin_elements(entry.creature.skin.slim) {
                                super::push_cube(&mut vertices, Vec3::ZERO, tile, [64, 64], &cube);
                            }
                        }
                        (
                            vertex_quads(&vertices),
                            Material::Atlas(&skins.pixels),
                            true,
                        )
                    }
                    Kind::Creature => {
                        let name = if entry.creature.model.is_empty() {
                            &entry.identifier
                        } else {
                            &entry.creature.model
                        };
                        let mut vertices = Vec::new();
                        if let (Some(tile), Some(size)) = (entities.tile(name), entities.size(name))
                        {
                            append_animal_model(&mut vertices, name, Vec3::ZERO, tile, size);
                        }
                        (
                            vertex_quads(&vertices),
                            Material::Atlas(&entities.pixels),
                            true,
                        )
                    }
                    _ => continue,
                }
            }
        };
        let texture = materials.len() as u32;
        materials.push(image);
        owners.push(track.id);
        let actor_scale = config
            .actor_root(track.id)
            .and_then(|root| {
                config
                    .timeline
                    .as_ref()?
                    .tracks
                    .iter()
                    .find(|t| t.id == root)
            })
            .and_then(|root| root.scene.as_ref())
            .map_or(1., |scene| scene.scale);
        for quad in &mut model {
            quad.tile = texture;
            quad.corners = quad.corners.map(|point| {
                let mut point = Vec3::from_array(point);
                if !centered {
                    point -= Vec3::new(0.5, 0., 0.5);
                }
                (pose.rotation * (point * actor_scale) + pose.position).to_array()
            });
        }
        quads.extend(model);
    }
    let sample = |tile: u32, uv| materials[tile as usize].sample(uv);
    let mut pick = pick.map(|pixel| (pixel, None));
    // Keep the framing fixed while an object moves between keyframes. Routes
    // are included so a walk can never leave the framing box.
    let (radius, center, eye, right, up) = animation_stage_projection(config);
    let mut image = render_faces_with_pick(
        &quads,
        256,
        |point| {
            let point = point - center;
            let scale = 110. / radius;
            Some(Vec3::new(
                128. + point.dot(right) * scale,
                128. - point.dot(up) * scale,
                point.dot(eye),
            ))
        },
        sample,
        pick.as_mut(),
    );
    // A neutral grid and border make the finite stage inspectable even when no
    // actor or route occupies its edge. Editor-only: nothing here is generated
    // as blocks in the Minecraft world.
    let stage = config.stage;
    let spacing = if stage.width.max(stage.depth) > 48. {
        4.
    } else {
        1.
    };
    let mut floor_line = |a: Vec3, b: Vec3, color: [u8; 4]| {
        if let (Some(a), Some(b)) = (
            animation_project(center, eye, right, up, radius, a),
            animation_project(center, eye, right, up, radius, b),
        ) {
            draw_preview_line(&mut image, a, b, color);
        }
    };
    let half_x = stage.half_x();
    let half_z = stage.half_z();
    let steps_x = (stage.width / spacing).ceil().max(1.) as i32;
    let steps_z = (stage.depth / spacing).ceil().max(1.) as i32;
    for index in 0..=steps_x {
        let x = -half_x + index as f32 * spacing;
        floor_line(
            Vec3::new(x, 0., -half_z),
            Vec3::new(x, 0., half_z),
            [36, 51, 61, 255],
        );
    }
    for index in 0..=steps_z {
        let z = -half_z + index as f32 * spacing;
        floor_line(
            Vec3::new(-half_x, 0., z),
            Vec3::new(half_x, 0., z),
            [36, 51, 61, 255],
        );
    }
    for (a, b) in [
        ([-half_x, 0., -half_z], [half_x, 0., -half_z]),
        ([half_x, 0., -half_z], [half_x, 0., half_z]),
        ([half_x, 0., half_z], [-half_x, 0., half_z]),
        ([-half_x, 0., half_z], [-half_x, 0., -half_z]),
    ] {
        floor_line(
            Vec3::from_array(a),
            Vec3::from_array(b),
            [92, 150, 166, 255],
        );
    }
    // Draw the authored routes over the rendered actors so the selected path
    // is visible even when nothing moves at the current tick.
    for route in &timeline.routes {
        let curve = crate::project::RouteCurve::new(route);
        let points = curve.preview_points(64);
        for pair in points.windows(2) {
            let Some(a) = animation_project(center, eye, right, up, radius, pair[0]) else {
                continue;
            };
            let Some(b) = animation_project(center, eye, right, up, radius, pair[1]) else {
                continue;
            };
            draw_preview_line(&mut image, a, b, [54, 214, 238, 255]);
        }
        if let Some(point) = route.points.first() {
            if let Some(pixel) =
                animation_project(center, eye, right, up, radius, Vec3::from_array(*point))
            {
                draw_preview_dot(&mut image, pixel, [255, 193, 92, 255]);
            }
        }
    }
    (
        image,
        pick.and_then(|(_, tile)| tile.map(|tile| owners[tile as usize])),
    )
}

fn animation_stage_projection(config: &AnimationConfig) -> (f32, Vec3, Vec3, Vec3, Vec3) {
    let timeline = config.timeline.as_ref().unwrap();
    let radius = config
        .keyframes
        .iter()
        .map(|frame| Vec3::from_array(frame.position).length())
        .chain(timeline.routes.iter().flat_map(|route| {
            route
                .points
                .iter()
                .map(|point| Vec3::from_array(*point).length())
        }))
        .fold(2.5, f32::max)
        + timeline
            .tracks
            .iter()
            .map(|track| Vec3::from_array(track.offset).length())
            .fold(0., f32::max);
    let radius = radius.max(config.stage.width.hypot(config.stage.depth) * 0.5 + 2.);
    let center = Vec3::new(0., 0.5, 0.);
    let eye = Vec3::new(-0.51, 0.42, 0.75).normalize();
    let right = Vec3::Y.cross(eye).normalize();
    let up = eye.cross(right);
    (radius, center, eye, right, up)
}

fn animation_project(
    center: Vec3,
    _eye: Vec3,
    right: Vec3,
    up: Vec3,
    radius: f32,
    point: Vec3,
) -> Option<[i32; 2]> {
    let offset = point - center;
    let scale = 110. / radius;
    let x = 128. + offset.dot(right) * scale;
    let y = 128. - offset.dot(up) * scale;
    (x >= 0. && x < 256. && y >= 0. && y < 256.).then(|| [x as i32, y as i32])
}

/// Map a preview pixel to the stage's ground plane (y = 0). This is the same
/// orthographic projection the animation preview uses, so quick route clicks
/// and rendered waypoints cannot disagree.
pub(crate) fn animation_stage_ground(
    config: &AnimationConfig,
    pixel: [usize; 2],
) -> Option<[f32; 3]> {
    let (radius, center, eye, right, up) = animation_stage_projection(config);
    let scale = 110. / radius;
    let sx = (pixel[0] as f32 + 0.5 - 128.) / scale;
    let sy = (128. - pixel[1] as f32 - 0.5) / scale;
    let plane = center + right * sx + up * sy;
    if plane.y.abs() < 1e-6 && eye.y.abs() < 1e-6 {
        return None;
    }
    let t = -plane.y / eye.y;
    let point = plane + eye * t;
    (point.distance(center) < radius * 2.5).then(|| {
        [
            (point.x * 100.).round() / 100.,
            (point.y * 100.).round() / 100.,
            (point.z * 100.).round() / 100.,
        ]
    })
}

/// Project a stage-space point to the 256 px preview image.
pub(crate) fn animation_stage_project(config: &AnimationConfig, point: Vec3) -> Option<[f32; 2]> {
    let (radius, center, eye, right, up) = animation_stage_projection(config);
    animation_project(center, eye, right, up, radius, point)
        .map(|pixel| [pixel[0] as f32 + 0.5, pixel[1] as f32 + 0.5])
}

fn draw_preview_line(image: &mut ColorImage, a: [i32; 2], b: [i32; 2], color: [u8; 4]) {
    let steps = (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max(1);
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let x = (a[0] as f32 + (b[0] - a[0]) as f32 * t).round() as i32;
        let y = (a[1] as f32 + (b[1] - a[1]) as f32 * t).round() as i32;
        for (dx, dy) in [(0, 0), (1, 0), (0, 1)] {
            let px = x + dx;
            let py = y + dy;
            if (0..256).contains(&px) && (0..256).contains(&py) {
                let index = py as usize * image.size[0] + px as usize;
                let old = image.pixels[index];
                image.pixels[index] = Color32::from_rgba_unmultiplied(
                    old.r().saturating_mul(3).saturating_add(color[0]) / 4,
                    old.g().saturating_mul(3).saturating_add(color[1]) / 4,
                    old.b().saturating_mul(3).saturating_add(color[2]) / 4,
                    255,
                );
            }
        }
    }
}

fn draw_preview_dot(image: &mut ColorImage, center: [i32; 2], color: [u8; 4]) {
    for dy in -3..=3 {
        for dx in -3..=3 {
            if dx * dx + dy * dy > 10 {
                continue;
            }
            let x = center[0] + dx;
            let y = center[1] + dy;
            if (0..256).contains(&x) && (0..256).contains(&y) {
                let index = y as usize * image.size[0] + x as usize;
                image.pixels[index] =
                    Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]);
            }
        }
    }
}

fn item_proxy() -> Vec<SpecialQuad> {
    cube(true)
}

fn cube(flat: bool) -> Vec<SpecialQuad> {
    FACES
        .iter()
        .map(|&(_, corners, shade)| SpecialQuad {
            tile: 0,
            corners: corners.map(|[x, y, z]| {
                if flat {
                    [x * 0.6 - 0.3, y * 0.6 - 0.3, z * 0.06 - 0.03]
                } else {
                    [x - 0.5, y - 0.5, z - 0.5]
                }
            }),
            uvs: FACE_UV,
            shade,
            cull: None,
        })
        .collect()
}

enum Material<'a> {
    Atlas(&'a RgbaImage),
    Item(Arc<RgbaImage>),
    Painted(&'a [[u8; 4]]),
    Missing,
}

impl Material<'_> {
    fn sample(&self, uv: Vec2) -> [u8; 4] {
        match self {
            Self::Atlas(image) => sample_image(image, uv),
            Self::Item(image) => sample_image(image, uv),
            Self::Painted(pixels) => {
                let [x, y] = uv.to_array().map(|value| (value * 16.) as usize);
                pixels[y.min(15) * 16 + x.min(15)]
            }
            Self::Missing => [127, 148, 167, 255],
        }
    }
}

impl Atlas {
    fn animation_item(&self, id: &str) -> Option<Arc<RgbaImage>> {
        let name = id.strip_prefix("minecraft:")?;
        if let Some(image) = self.animation_items.read().unwrap().get(name).cloned() {
            return image;
        }
        let load = || {
            let mut jar = zip::ZipArchive::new(File::open(self.source.as_ref()?).ok()?).ok()?;
            let mut texture = jar
                .by_name(&format!("assets/minecraft/textures/item/{name}.png"))
                .ok()?;
            let mut bytes = Vec::new();
            texture.read_to_end(&mut bytes).ok()?;
            Some(Arc::new(
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                    .ok()?
                    .into_rgba8(),
            ))
        };
        let image = load();
        if self.animation_items.read().unwrap().len() < 512 {
            self.animation_items
                .write()
                .unwrap()
                .insert(name.to_owned(), image.clone());
        }
        image
    }
}

fn sample_image(image: &RgbaImage, uv: Vec2) -> [u8; 4] {
    let x = (uv.x * image.width() as f32) as u32;
    let y = (uv.y * image.height() as f32) as u32;
    image
        .get_pixel(x.min(image.width() - 1), y.min(image.height() - 1))
        .0
}

fn render(
    quads: &[SpecialQuad],
    camera: BlockPreviewCamera,
    size: usize,
    sample: impl Fn(Vec2) -> [u8; 4],
) -> ColorImage {
    render_materials(quads, camera, size, |_, uv| sample(uv))
}

fn render_materials(
    quads: &[SpecialQuad],
    camera: BlockPreviewCamera,
    size: usize,
    sample: impl Fn(u32, Vec2) -> [u8; 4],
) -> ColorImage {
    if quads.is_empty() || size == 0 {
        return ColorImage::new([size, size], Color32::TRANSPARENT);
    }
    let points = || {
        quads
            .iter()
            .flat_map(|quad| quad.corners.map(Vec3::from_array))
    };
    let (min, max) = points().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(min, max), point| (min.min(point), max.max(point)),
    );
    let center = (min + max) * 0.5;
    let radius = points()
        .map(|point| point.distance(center))
        .fold(0.05, f32::max);
    let (yaw_sin, yaw_cos) = camera.yaw.sin_cos();
    let (pitch_sin, pitch_cos) = camera.pitch.sin_cos();
    let eye = Vec3::new(yaw_sin * pitch_cos, pitch_sin, yaw_cos * pitch_cos);
    let right = Vec3::new(yaw_cos, 0., -yaw_sin);
    let up = eye.cross(right);
    let scale = size as f32 * 0.44 / radius;
    render_faces(
        quads,
        size,
        |point| {
            let point = point - center;
            Some(Vec3::new(
                size as f32 * 0.5 + scale * point.dot(right),
                size as f32 * 0.5 - scale * point.dot(up),
                point.dot(eye),
            ))
        },
        sample,
    )
}

fn render_faces(
    quads: &[SpecialQuad],
    size: usize,
    project: impl Fn(Vec3) -> Option<Vec3>,
    sample: impl Fn(u32, Vec2) -> [u8; 4],
) -> ColorImage {
    render_faces_with_pick(quads, size, project, sample, None)
}

fn render_faces_with_pick(
    quads: &[SpecialQuad],
    size: usize,
    project: impl Fn(Vec3) -> Option<Vec3>,
    sample: impl Fn(u32, Vec2) -> [u8; 4],
    mut pick: Option<&mut ([usize; 2], Option<u32>)>,
) -> ColorImage {
    let mut image = ColorImage::new([size, size], Color32::TRANSPARENT);
    let mut depth = vec![f32::NEG_INFINITY; size * size];
    for quad in quads {
        let [Some(a), Some(b), Some(c), Some(d)] =
            quad.corners.map(|point| project(Vec3::from_array(point)))
        else {
            continue;
        };
        let corners = [a, b, c, d];
        for indices in [[0, 1, 2], [0, 2, 3]] {
            let vertices = indices.map(|index| corners[index]);
            let uv = indices.map(|index| Vec2::from_array(quad.uvs[index]));
            draw_triangle(
                &mut image,
                &mut depth,
                vertices,
                uv,
                quad.shade,
                &|uv| sample(quad.tile, uv),
                pick.as_deref_mut().map(|pick| (pick, quad.tile)),
            );
        }
    }
    image
}

fn draw_triangle(
    image: &mut ColorImage,
    depth: &mut [f32],
    vertices: [Vec3; 3],
    uv: [Vec2; 3],
    shade: f32,
    sample: &impl Fn(Vec2) -> [u8; 4],
    mut pick: Option<(&mut ([usize; 2], Option<u32>), u32)>,
) {
    let [a, b, c] = vertices.map(Vec3::truncate);
    let area = (b - a).perp_dot(c - a);
    if area >= -0.0001 {
        return;
    }
    let min = a.min(b).min(c).floor().max(Vec2::ZERO);
    let max = a.max(b).max(c).ceil();
    let width = image.size[0];
    for y in min.y as usize..(max.y as usize).min(image.size[1]) {
        for x in min.x as usize..(max.x as usize).min(width) {
            let offset = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
            let second = offset.perp_dot(c - a) / area;
            let third = (b - a).perp_dot(offset) / area;
            let first = 1. - second - third;
            if first.min(second).min(third) < -0.00001 {
                continue;
            }
            let z = first * vertices[0].z + second * vertices[1].z + third * vertices[2].z;
            let index = y * width + x;
            if z <= depth[index] {
                continue;
            }
            let [r, g, b, alpha] = sample(first * uv[0] + second * uv[1] + third * uv[2]);
            if alpha < 34 {
                continue;
            }
            let light = |channel| (f32::from(channel) * shade.sqrt()) as u8;
            image.pixels[index] = Color32::from_rgb(light(r), light(g), light(b));
            depth[index] = z;
            if let Some((record, tile)) = &mut pick {
                if record.0 == [x, y] {
                    record.1 = Some(*tile);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_projects_multiple_block_faces() {
        let atlas = Atlas::fallback();
        let image = atlas.block_preview(
            "minecraft:grass_block",
            None,
            BlockPreviewCamera::default(),
            48,
        );
        let painted = image.pixels.iter().filter(|pixel| pixel.a() != 0).count();
        assert!(painted > 800);
        assert!(image.pixels.iter().any(|pixel| pixel.g() > pixel.r()));
        assert!(image.pixels.iter().any(|pixel| pixel.r() > pixel.g()));
    }

    #[test]
    fn creature_previews_render_the_body_and_legs() {
        let mut vertices = Vec::new();
        let tile = Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.));
        append_animal_model(&mut vertices, "minecraft:pig", Vec3::ZERO, tile, [64, 32]);
        let pig = entity_preview(&vertices, |_| [210, 120, 120, 255]);
        let steve = skin_preview(&crate::project::default_skin("steve"), false).unwrap();
        for image in [pig, steve] {
            let lower_body = image
                .pixels
                .iter()
                .skip(42 * 64)
                .filter(|pixel| pixel.a() != 0)
                .count();
            assert!(lower_body > 30);
        }
    }
}
