use crate::minecraft::{is_air, vanilla_block, Pos, World, MIN_Y};
use crate::project::{CreatureKind, Entry, Kind};
use anyhow::{ensure, Context, Result};
use bytemuck::{Pod, Zeroable};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use egui_wgpu::{wgpu, CallbackResources, ScreenDescriptor};
use glam::{IVec3, Mat4, Vec3};
use image::{imageops, Rgba, RgbaImage};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use uuid::Uuid;
use wgpu::util::DeviceExt;
use zip::ZipArchive;

mod block_model;
mod block_names;
mod block_preview;
pub(crate) mod client;
mod scene_actor;
mod sign_model;
pub use block_names::cache_official_names;
pub use block_preview::{animation_preview, skin_preview, BlockPreviewCamera};
pub(crate) use block_preview::{
    animation_preview_with_pick, animation_stage_ground, animation_stage_project,
};
pub(crate) use scene_actor::{stage_actor_meshes, StageActorMeshes};

const TILE: u32 = 16;
const COLS: u32 = 64;
const ROWS: u32 = 32;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

/// 本地应用缓存（`VOXEL_ATLAS_CACHE` 可覆盖）。
pub fn cache_dir() -> Option<PathBuf> {
    if let Some(path) = env::var_os("VOXEL_ATLAS_CACHE") {
        return Some(PathBuf::from(path));
    }
    if let Some(path) = env::var_os("APPDATA") {
        return Some(PathBuf::from(path).join("Voxel Atlas"));
    }
    if let Some(path) = env::var_os("XDG_CACHE_HOME") {
        return Some(PathBuf::from(path).join("voxel-atlas"));
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache").join("voxel-atlas"))
}

/// 所有会去找 1.19.4 客户端 JAR 的路径，按优先级排列。
pub fn client_jar_candidates() -> Vec<PathBuf> {
    let suffix = "versions/1.19.4/1.19.4.jar";
    let mut candidates = client::installed_client_paths();
    if let Some(dir) = cache_dir() {
        candidates.push(dir.join("1.19.4.jar"));
        let previous_client = dir.join("minecraft").join(suffix);
        if !candidates.contains(&previous_client) {
            candidates.push(previous_client);
        }
    }
    if let Ok(root) = client::game_root() {
        candidates.push(client::client_path(&root));
    }
    candidates
}

pub fn client_jar_available() -> bool {
    client_jar_candidates().iter().any(|path| path.is_file())
}

pub fn download_client_jar() -> Option<PathBuf> {
    client::prepare_client(&|_| {}).ok()
}

/// 同名资源由自定义材质覆盖，资源包里缺少的文件沿用原版。
struct MaterialArchives {
    archives: Vec<ZipArchive<File>>,
    entries: BTreeMap<String, usize>,
}

impl MaterialArchives {
    fn open(client: Option<&Path>, custom: Option<&Path>) -> Result<Self> {
        let mut materials = Self {
            archives: Vec::new(),
            entries: BTreeMap::new(),
        };
        for (path, is_client) in client.into_iter().map(|path| (path, true)).chain(
            custom
                .filter(|path| Some(*path) != client)
                .map(|path| (path, false)),
        ) {
            let mut archive = ZipArchive::new(
                File::open(path).with_context(|| format!("无法读取材质文件 {}", path.display()))?,
            )
            .with_context(|| format!("无法打开材质压缩包 {}", path.display()))?;
            if is_client || archive.index_for_name("version.json").is_some() {
                let version: Value = serde_json::from_reader(
                    archive
                        .by_name("version.json")
                        .context("客户端缺少版本信息")?,
                )?;
                ensure!(
                    version["id"] == "1.19.4",
                    "客户端材质需要 Minecraft Java 1.19.4"
                );
            }
            let names = archive
                .file_names()
                .filter(|name| {
                    let Some(asset) = name.strip_prefix("assets/minecraft/") else {
                        return false;
                    };
                    (["textures/block/", "textures/entity/", "textures/painting/"]
                        .iter()
                        .any(|prefix| asset.starts_with(prefix))
                        && asset.ends_with(".png"))
                        || (["blockstates/", "models/block/"]
                            .iter()
                            .any(|prefix| asset.starts_with(prefix))
                            && asset.ends_with(".json"))
                        || asset == "lang/zh_cn.json"
                })
                .collect::<Vec<_>>();
            ensure!(
                !names.is_empty(),
                "压缩包里没有可加载的 assets/minecraft 材质"
            );
            for name in names {
                materials
                    .entries
                    .insert(name.to_owned(), materials.archives.len());
            }
            materials.archives.push(archive);
        }
        Ok(materials)
    }

    fn file(&mut self, name: &str) -> Result<Option<zip::read::ZipFile<'_, File>>> {
        self.entries
            .get(name)
            .map(|&index| self.archives[index].by_name(name).map_err(Into::into))
            .transpose()
    }
}

pub const BLOCKS: [(&str, &str); 16] = [
    ("grass_block", "草方块"),
    ("dirt", "泥土"),
    ("stone", "石头"),
    ("cobblestone", "圆石"),
    ("oak_planks", "橡木木板"),
    ("oak_log", "橡木原木"),
    ("sand", "沙子"),
    ("glass", "玻璃"),
    ("bricks", "红砖"),
    ("stone_bricks", "石砖"),
    ("white_wool", "白色羊毛"),
    ("red_wool", "红色羊毛"),
    ("yellow_concrete", "黄色混凝土"),
    ("cyan_concrete", "青色混凝土"),
    ("obsidian", "黑曜石"),
    ("bedrock", "基岩"),
];

pub struct Atlas {
    pub pixels: RgbaImage,
    textures: HashMap<String, u32>,
    models: HashMap<String, Value>,
    blockstates: HashMap<String, Value>,
    pub blocks: HashSet<String>,
    block_names: HashMap<String, String>,
    block_properties: HashMap<String, HashMap<String, Vec<String>>>,
    icons: RwLock<HashMap<String, Rect>>,
    thumbnails: RwLock<HashMap<String, egui::TextureHandle>>,
    paintings: HashMap<String, RgbaImage>,
    animation_items: RwLock<HashMap<String, Option<Arc<RgbaImage>>>>,
    pub source: Option<PathBuf>,
}

/// 原版实体贴图：从 1.19.4 客户端 JAR 读出每种生物的一张 PNG，拼成一张贴图集。
/// 非立方体方块模型的一个面：贴图格、四个角点（0..1 方块内坐标）、UV、亮度。
pub struct SpecialQuad {
    pub tile: u32,
    pub corners: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
    pub shade: f32,
    cull: Option<usize>,
}

fn split_state(block: &str) -> (&str, Vec<(&str, &str)>) {
    let mut parts = block.splitn(2, '[');
    let name = parts.next().unwrap_or(block);
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let rest = parts.next().unwrap_or("").trim_end_matches(']');
    let props = rest
        .split(',')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.split_once('='))
        .collect();
    (name, props)
}

/// 原版实体贴图：从 1.19.4 客户端 JAR 读出每种生物的一张 PNG，拼成一张贴图集。
/// 抽屉卡片、操作栏预览和视口里的动物生物都用它显示真实材质。
pub struct EntityAtlas {
    pixels: RgbaImage,
    /// 生物 key → （贴图集里的 UV，原图尺寸）。
    tiles: HashMap<String, (Rect, [u32; 2])>,
    thumbnails: RwLock<HashMap<String, egui::TextureHandle>>,
}

const ENTITY_COLS: u32 = 8;

/// 生物模型 id → 客户端 JAR 里 `textures/entity/` 下的贴图候选路径。
const MOB_TEXTURES: &[(&str, &[&str])] = &[
    ("pig", &["pig/pig.png"]),
    ("cow", &["cow/cow.png"]),
    ("sheep", &["sheep/sheep.png"]),
    ("chicken", &["chicken.png", "chicken/chicken.png"]),
    (
        "villager",
        &["villager/type/plains.png", "villager/villager.png"],
    ),
    ("zombie", &["zombie/zombie.png"]),
    ("skeleton", &["skeleton/skeleton.png"]),
    ("spider", &["spider/spider.png"]),
    ("creeper", &["creeper/creeper.png"]),
    ("enderman", &["enderman/enderman.png"]),
    ("wolf", &["wolf/wolf.png"]),
    ("cat", &["cat/black.png", "cat/red.png"]),
    (
        "horse",
        &["horse/horse_brown.png", "horse/horse_darkbrown.png"],
    ),
    ("rabbit", &["rabbit/brown.png", "rabbit/white.png"]),
    ("fox", &["fox/fox.png"]),
    ("goat", &["goat/goat.png"]),
    ("panda", &["panda/panda.png"]),
    (
        "polar_bear",
        &["bear/polarbear.png", "polar_bear/polar_bear.png"],
    ),
    ("dolphin", &["dolphin.png"]),
    ("squid", &["squid/squid.png"]),
    ("bat", &["bat.png"]),
    ("bee", &["bee/bee.png", "bee/bee_nectar.png"]),
    ("iron_golem", &["iron_golem/iron_golem.png"]),
    ("snow_golem", &["snow_golem.png"]),
];

impl EntityAtlas {
    pub fn empty() -> Self {
        Self {
            pixels: RgbaImage::new(1, 1),
            tiles: HashMap::new(),
            thumbnails: RwLock::new(HashMap::new()),
        }
    }

    pub fn discover() -> Self {
        for path in Self::candidates() {
            if path.is_file() {
                if let Ok(atlas) = Self::from_jar(&path) {
                    return atlas;
                }
            }
        }
        Self::empty()
    }

    fn candidates() -> Vec<PathBuf> {
        client_jar_candidates()
    }

    pub fn from_jar(path: &Path) -> Result<Self> {
        let mut materials = MaterialArchives::open(None, Some(path))?;
        let atlas = Self::from_materials(&mut materials)?;
        ensure!(!atlas.tiles.is_empty(), "客户端 JAR 里没有实体贴图");
        Ok(atlas)
    }

    fn from_materials(materials: &mut MaterialArchives) -> Result<Self> {
        let mut images: Vec<(String, RgbaImage)> = Vec::new();
        for (key, candidates) in MOB_TEXTURES {
            let mut found = None;
            for candidate in *candidates {
                let name = format!("assets/minecraft/textures/entity/{candidate}");
                if let Some(mut file) = materials.file(&name)? {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes)?;
                    if let Ok(image) =
                        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                    {
                        found = Some(image.to_rgba8());
                        break;
                    }
                }
            }
            if found.is_none() {
                found = Self::scan(materials, key)?;
            }
            if let Some(image) = found {
                images.push(((*key).to_owned(), image));
            }
        }
        Ok(if images.is_empty() {
            Self::empty()
        } else {
            Self::pack(images)
        })
    }

    /// 候选路径都缺失时，按目录前缀找一张可用的 PNG。
    fn scan(materials: &mut MaterialArchives, key: &str) -> Result<Option<RgbaImage>> {
        let prefix = format!("assets/minecraft/textures/entity/{key}/");
        let names: Vec<String> = materials
            .entries
            .range(prefix.clone()..)
            .map(|(name, _)| name)
            .take_while(|name| name.starts_with(&prefix))
            .filter(|name| {
                name.ends_with(".png")
                    && ![
                        "overlay",
                        "outer",
                        "saddle",
                        "eyes",
                        "angry",
                        "tame",
                        "collar",
                        "sleep",
                        "nectar",
                        "stinger",
                        "crackiness",
                        "husk",
                        "drowned",
                        "stray",
                        "cave_spider",
                    ]
                    .iter()
                    .any(|skip| name.contains(skip))
            })
            .cloned()
            .collect();
        for name in names {
            if let Some(mut file) = materials.file(&name)? {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                if let Ok(image) =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                {
                    return Ok(Some(image.to_rgba8()));
                }
            }
        }
        Ok(None)
    }

    fn pack(images: Vec<(String, RgbaImage)>) -> Self {
        let rows = (images.len() as u32).div_ceil(ENTITY_COLS).max(1);
        let tile_width = images
            .iter()
            .map(|(_, image)| image.width())
            .max()
            .unwrap_or(1);
        let tile_height = images
            .iter()
            .map(|(_, image)| image.height())
            .max()
            .unwrap_or(1);
        let width = ENTITY_COLS * tile_width;
        let height = rows * tile_height;
        let mut pixels = RgbaImage::new(width, height);
        let mut tiles = HashMap::new();
        for (index, (key, image)) in images.into_iter().enumerate() {
            let index = index as u32;
            let x = (index % ENTITY_COLS) * tile_width;
            let y = (index / ENTITY_COLS) * tile_height;
            let size = [image.width(), image.height()];
            imageops::replace(&mut pixels, &image, i64::from(x), i64::from(y));
            let uv = Rect::from_min_max(
                Pos2::new(x as f32 / width as f32, y as f32 / height as f32),
                Pos2::new(
                    (x + size[0]) as f32 / width as f32,
                    (y + size[1]) as f32 / height as f32,
                ),
            );
            tiles.insert(key, (uv, size));
        }
        Self {
            pixels,
            tiles,
            thumbnails: RwLock::new(HashMap::new()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    fn key(model: &str) -> &str {
        model.rsplit(':').next().unwrap_or(model)
    }

    /// 整张贴图的 UV（含原图尺寸，用来算宽高比）。
    pub fn tile(&self, model: &str) -> Option<Rect> {
        self.tiles.get(Self::key(model)).map(|(uv, _)| *uv)
    }

    pub fn size(&self, model: &str) -> Option<[u32; 2]> {
        self.tiles.get(Self::key(model)).map(|(_, size)| *size)
    }

    /// 头部正面（贴图里 8,8 到 16,16）。
    #[allow(dead_code)]
    pub fn head(&self, model: &str) -> Option<Rect> {
        let (uv, size) = self.tiles.get(Self::key(model))?;
        let (width, height) = (size[0] as f32, size[1] as f32);
        if width < 16.0 || height < 16.0 {
            return None;
        }
        Some(Rect::from_min_max(
            Pos2::new(
                uv.min.x + uv.width() * (8.0 / width),
                uv.min.y + uv.height() * (8.0 / height),
            ),
            Pos2::new(
                uv.min.x + uv.width() * (16.0 / width),
                uv.min.y + uv.height() * (16.0 / height),
            ),
        ))
    }

    pub fn ui_image(&self, ctx: &egui::Context) -> egui::TextureHandle {
        ctx.load_texture(
            "Minecraft entity textures",
            egui::ColorImage::from_rgba_unmultiplied(
                [self.pixels.width() as usize, self.pixels.height() as usize],
                self.pixels.as_raw(),
            ),
            egui::TextureOptions::NEAREST,
        )
    }
}

#[cfg(test)]
mod entity_tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn synthetic_jar(dir: &Path) -> PathBuf {
        let jar = dir.join("1.19.4.jar");
        let mut zip = zip::ZipWriter::new(File::create(&jar).expect("创建 JAR"));
        let options = SimpleFileOptions::default();
        zip.start_file("assets/minecraft/textures/entity/pig/pig.png", options)
            .expect("写入条目");
        let image = RgbaImage::from_pixel(64, 32, Rgba([200, 120, 100, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("编码 PNG");
        zip.write_all(&png).expect("写入 PNG");
        zip.finish().expect("完成 JAR");
        jar
    }

    #[test]
    fn resource_zip_overrides_only_matching_client_assets() {
        fn write_asset(zip: &mut zip::ZipWriter<File>, path: &str, bytes: &[u8]) {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }

        fn png(color: [u8; 4]) -> Vec<u8> {
            let mut bytes = Vec::new();
            RgbaImage::from_pixel(16, 16, Rgba(color))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        }

        let dir = tempfile::tempdir().unwrap();
        let client = dir.path().join("client.jar");
        let custom = dir.path().join("custom.zip");
        let mut jar = zip::ZipWriter::new(File::create(&client).unwrap());
        write_asset(&mut jar, "version.json", br#"{"id":"1.19.4"}"#);
        for index in 0..101 {
            write_asset(
                &mut jar,
                &format!("assets/minecraft/models/block/test{index}.json"),
                b"{}",
            );
        }
        let original = [40, 60, 80, 255];
        let replacement = [100, 150, 200, 255];
        for path in ["block/stone.png", "block/dirt.png", "entity/pig/pig.png"] {
            write_asset(
                &mut jar,
                &format!("assets/minecraft/textures/{path}"),
                &png(original),
            );
        }
        jar.finish().unwrap();
        let mut pack = zip::ZipWriter::new(File::create(&custom).unwrap());
        write_asset(
            &mut pack,
            "assets/minecraft/textures/block/stone.png",
            &png(replacement),
        );
        pack.finish().unwrap();

        let (atlas, entities) = Atlas::load_materials(Some(&client), Some(&custom)).unwrap();
        let color = |name: &str| {
            let slot = atlas.textures[name];
            atlas
                .pixels
                .get_pixel(slot % COLS * TILE, slot / COLS * TILE)
                .0
        };
        assert_eq!(atlas.source.as_deref(), Some(custom.as_path()));
        assert_eq!(color("stone"), replacement);
        assert_eq!(color("dirt"), original);
        assert_eq!(atlas.models.len(), 101);
        assert!(entities.tile("minecraft:pig").is_some());
    }

    #[test]
    fn entity_atlas_reads_mob_textures_and_head_uv() {
        let dir = tempfile::tempdir().expect("临时目录");
        let jar = synthetic_jar(dir.path());
        let atlas = EntityAtlas::from_jar(&jar).expect("读取实体贴图");
        assert!(!atlas.is_empty());
        let tile = atlas.tile("minecraft:pig").expect("猪的贴图");
        let expected_width = 64.0 / atlas.pixels.width() as f32;
        assert!((tile.width() - expected_width).abs() < 0.001);
        assert_eq!(atlas.size("minecraft:pig"), Some([64, 32]));
        let head = atlas.head("minecraft:pig").expect("头部 UV");
        // 头部占整张贴图的 8/64 宽、8/32 高。
        assert!((head.width() - tile.width() * 8.0 / 64.0).abs() < 0.001);
        assert!((head.height() - tile.height() * 8.0 / 32.0).abs() < 0.001);
        assert!(head.min.x >= tile.min.x && head.max.x <= tile.max.x + 0.001);
        assert!(head.min.y >= tile.min.y && head.max.y <= tile.max.y + 0.001);
    }

    #[test]
    fn entity_atlas_reads_real_1194_jar_when_present() {
        let Some(path) = EntityAtlas::candidates()
            .into_iter()
            .find(|path| path.is_file())
        else {
            return;
        };
        let atlas = EntityAtlas::from_jar(&path).expect("读取 1.19.4 实体贴图");
        for mob in ["pig", "cow", "villager", "zombie", "creeper", "chicken"] {
            assert!(
                atlas.tile(&format!("minecraft:{mob}")).is_some(),
                "{mob} 缺少贴图"
            );
        }
    }

    #[test]
    fn creature_mesh_builds_quadruped_boxes() {
        let image = RgbaImage::from_pixel(64, 32, Rgba([200, 120, 100, 255]));
        let entities = EntityAtlas::pack(vec![("pig".to_owned(), image)]);
        let mut pig = Entry::new(Kind::Creature, "猪", "minecraft:pig");
        pig.creature.kind = CreatureKind::Animal;
        pig.creature.model = "minecraft:pig".into();
        pig.creature.spawn = Some([0, 64, 0]);
        let mesh = animal_mesh(&[pig], &entities, IVec3::new(0, 64, 0), None);
        // 猪的官方模型：头 + 鼻子 + 身体 + 四条腿 = 7 个长方体，每个 6 面 × 6 顶点。
        let cubes = mob_parts("minecraft:pig").expect("猪模型").len();
        assert_eq!(cubes, 7, "官方猪模型应有 7 个方块");
        assert_eq!(mesh.len(), cubes * 6 * 6);
        let tile = entities.tile("minecraft:pig").expect("贴图");
        for vertex in &mesh {
            let [x, y, z] = vertex.position;
            assert!(
                x.abs() <= 1.0 && (0.0..=2.0).contains(&y) && z.abs() <= 1.0,
                "顶点越界：{x} {y} {z}"
            );
            assert!(
                vertex.uv[0] >= tile.min.x - 0.001
                    && vertex.uv[0] <= tile.max.x + 0.001
                    && vertex.uv[1] >= tile.min.y - 0.001
                    && vertex.uv[1] <= tile.max.y + 0.001,
                "UV 超出贴图格：{:?}",
                vertex.uv
            );
        }
    }

    #[test]
    fn all_mobs_have_official_models() {
        let models = mob_models();
        let mut total = 0;
        for mob in [
            "pig",
            "cow",
            "sheep",
            "chicken",
            "villager",
            "zombie",
            "skeleton",
            "spider",
            "creeper",
            "enderman",
            "wolf",
            "cat",
            "horse",
            "rabbit",
            "fox",
            "goat",
            "panda",
            "polar_bear",
            "dolphin",
            "squid",
            "bat",
            "bee",
            "iron_golem",
            "snow_golem",
        ] {
            let parts = models
                .get(mob)
                .unwrap_or_else(|| panic!("缺少 {mob} 的官方模型"));
            assert!(!parts.is_empty(), "{mob} 模型为空");
            for part in parts {
                assert!(
                    part.size[0] >= 0. && part.size[1] >= 0. && part.size[2] >= 0.,
                    "{mob} 方块尺寸非法：{:?}",
                    part.size
                );
            }
            total += parts.len();
        }
        assert!(total > 100, "官方模型方块总数只有 {total}");
    }

    #[test]
    fn door_uses_blockstate_model_elements() {
        let Some(path) = client_jar_candidates()
            .into_iter()
            .find(|path| path.is_file())
        else {
            return;
        };
        let Ok(atlas) = Atlas::from_jar(&path) else {
            return;
        };
        assert_eq!(
            atlas.special_quads("minecraft:oak_planks").unwrap().len(),
            6
        );
        let door = "minecraft:oak_door[half=lower,facing=north,hinge=left,open=false]";
        let quads = atlas.special_quads(door).expect("门应该解析成模型面");
        assert!(quads.len() >= 4, "门的模型面数量：{}", quads.len());
        // 门是 3/16 厚的薄板：x/z 中至少一个方向跨度不超过 0.25。
        let span = |axis: usize| {
            let values: Vec<f32> = quads
                .iter()
                .flat_map(|quad| quad.corners.iter().map(|corner| corner[axis]))
                .collect();
            values.iter().fold(f32::MIN, |a, b| a.max(*b))
                - values.iter().fold(f32::MAX, |a, b| a.min(*b))
        };
        assert!(
            span(0) <= 0.25 || span(2) <= 0.25,
            "门应该是薄板：x 跨度 {} z 跨度 {}",
            span(0),
            span(2)
        );
    }

    #[test]
    fn camera_picks_boxes_under_cursor() {
        let camera = Camera::at([0, 64, 0]);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 360.));
        // 相机看向世界 (0, 64, 0)，正前方的生物盒子应该被点中。
        let hit = camera.pick_box(rect, rect.center(), [-0.5, 63.2, -0.5], [0.5, 64.8, 0.5]);
        assert!(hit.is_some(), "正前方的盒子应该命中");
        // 偏离很远的盒子不应该被点中。
        assert!(camera
            .pick_box(rect, rect.center(), [49.5, 63.2, -0.5], [50.5, 64.8, 0.5])
            .is_none());
        // 盒子在相机后面也不命中。
        assert!(camera
            .pick_box(rect, rect.center(), [-0.5, 63.2, 200.], [0.5, 64.8, 201.])
            .is_none());
    }

    #[test]
    fn look_at_player_rotates_mesh_towards_viewer() {
        let image = RgbaImage::from_pixel(64, 32, Rgba([200, 120, 100, 255]));
        let entities = EntityAtlas::pack(vec![("pig".to_owned(), image)]);
        let mut pig = Entry::new(Kind::Creature, "猪", "minecraft:pig");
        pig.creature.kind = CreatureKind::Animal;
        pig.creature.model = "minecraft:pig".into();
        pig.creature.spawn = Some([0, 64, 0]);
        let origin = IVec3::new(0, 64, 0);
        let front = animal_mesh(std::slice::from_ref(&pig), &entities, origin, None);
        pig.creature.look_at_player = true;
        // 观察者在南边（+Z），模型默认朝 -Z，应该转 180° 朝向观察者。
        let turned = animal_mesh(
            std::slice::from_ref(&pig),
            &entities,
            origin,
            Some(Vec3::new(0., 66., 10.)),
        );
        assert_eq!(front.len(), turned.len());
        let max_z = |mesh: &[Vertex]| {
            mesh.iter()
                .map(|vertex| vertex.position[2])
                .fold(f32::MIN, f32::max)
        };
        assert!(
            max_z(&turned) > max_z(&front) + 0.01,
            "面向玩家后模型应该朝 +Z 转"
        );
        let yaw = face_yaw([0, 64, 0], Some(Vec3::new(0., 66., 10.)), true);
        assert!((yaw.abs() - std::f32::consts::PI).abs() < 1e-4, "yaw={yaw}");
        assert_eq!(
            face_yaw([0, 64, 0], Some(Vec3::new(0., 66., 10.)), false),
            0.
        );
    }
}

impl Atlas {
    fn new() -> Self {
        Self {
            pixels: RgbaImage::new(COLS * TILE, ROWS * TILE),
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

    fn insert(&mut self, name: &str, pixels: &RgbaImage) {
        let slot = self.textures.len() as u32;
        if slot >= COLS * ROWS {
            return;
        }
        let slot = *self.textures.entry(name.into()).or_insert(slot);
        imageops::replace(
            &mut self.pixels,
            pixels,
            i64::from((slot % COLS) * TILE),
            i64::from(slot / COLS * TILE),
        );
    }

    pub fn fallback() -> Self {
        let mut atlas = Self::new();
        atlas.block_names = block_names::discover();
        for (name, base) in [
            ("unknown", [140, 125, 151]),
            ("grass_block_top", [100, 164, 65]),
            ("grass_block_side", [111, 81, 52]),
            ("dirt", [127, 91, 60]),
            ("stone", [124, 126, 122]),
            ("cobblestone", [113, 119, 114]),
            ("oak_planks", [164, 132, 79]),
            ("oak_log", [97, 74, 40]),
            ("oak_log_top", [151, 113, 66]),
            ("sand", [219, 209, 157]),
            ("glass", [147, 188, 188]),
            ("bricks", [151, 79, 65]),
            ("stone_bricks", [120, 127, 122]),
            ("white_wool", [225, 224, 215]),
            ("red_wool", [169, 50, 49]),
            ("yellow_concrete", [231, 181, 39]),
            ("cyan_concrete", [38, 120, 128]),
            ("obsidian", [46, 34, 57]),
            ("bedrock", [73, 74, 71]),
            ("water_still", [47, 100, 171]),
            ("lava_still", [225, 111, 21]),
        ] {
            let tile = RgbaImage::from_fn(TILE, TILE, |x, y| {
                let noise = ((x * 177 + y * 317 + x * y * 127) ^ (y * 419)) % 32;
                let color = if name == "grass_block_side" && y < 3 + noise % 3 {
                    [91, 145, 53]
                } else {
                    base
                };
                let delta = if (name == "oak_planks" || name.ends_with("bricks")) && y % 4 == 0 {
                    -25
                } else {
                    noise as i32 - 16
                };
                let alpha = if name == "glass" && x % 15 != 0 && y % 15 != 0 && x != y {
                    0
                } else {
                    255
                };
                Rgba(
                    color
                        .map(|value| (value + delta).clamp(0, 255) as u8)
                        .into_iter()
                        .chain([alpha])
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap(),
                )
            });
            atlas.insert(name, &tile);
        }
        let vanilla_ids: HashSet<_> = include_str!("../assets/vanilla_block_ids_1.19.4.txt")
            .lines()
            .collect();
        atlas.blocks.extend(
            vanilla_ids
                .into_iter()
                .filter(|name| {
                    !matches!(*name, "air" | "cave_air" | "void_air")
                        && vanilla_block(name).is_some()
                })
                .map(str::to_owned),
        );
        atlas
    }

    pub fn discover() -> Self {
        for path in client_jar_candidates() {
            if path.is_file() {
                if let Ok(atlas) = Self::from_jar(&path) {
                    return atlas;
                }
            }
        }
        Self::fallback()
    }

    pub fn from_jar(path: &Path) -> Result<Self> {
        let mut materials = MaterialArchives::open(Some(path), None)?;
        Self::from_materials(&mut materials, Some(path), None)
    }

    pub fn load_materials(
        client: Option<&Path>,
        custom: Option<&Path>,
    ) -> Result<(Self, EntityAtlas)> {
        let mut materials = MaterialArchives::open(client, custom)?;
        Ok((
            Self::from_materials(&mut materials, client, custom)?,
            EntityAtlas::from_materials(&mut materials)?,
        ))
    }

    fn from_materials(
        materials: &mut MaterialArchives,
        client: Option<&Path>,
        custom: Option<&Path>,
    ) -> Result<Self> {
        let mut atlas = Self::fallback();
        if let Some(file) = materials.file("assets/minecraft/lang/zh_cn.json")? {
            if let Ok(names) = serde_json::from_reader(file) {
                atlas
                    .block_names
                    .extend(block_names::only_minecraft_names(names));
            }
        }
        let mut grass_side = None;
        let mut grass_overlay = None;
        let names: Vec<_> = materials.entries.keys().cloned().collect();
        for name in names {
            if name.starts_with("assets/minecraft/textures/entity/")
                && !name.starts_with("assets/minecraft/textures/entity/signs/")
            {
                continue;
            }
            let Some(mut file) = materials.file(&name)? else {
                continue;
            };
            if let Some(name) = name
                .strip_prefix("assets/minecraft/blockstates/")
                .and_then(|name| name.strip_suffix(".json"))
            {
                if vanilla_block(name).is_some() && !matches!(name, "air" | "cave_air" | "void_air")
                {
                    atlas.blocks.insert(name.into());
                }
                if let Ok(state) = serde_json::from_reader::<_, Value>(&mut file) {
                    let mut properties = HashMap::<String, HashSet<String>>::new();
                    if let Some(variants) = state["variants"].as_object() {
                        for variant in variants.keys() {
                            add_variant_properties(variant, &mut properties);
                        }
                    }
                    if let Some(parts) = state["multipart"].as_array() {
                        for part in parts {
                            block_model::collect_conditions(&part["when"], &mut properties);
                        }
                    }
                    if let Some(vanilla) = vanilla_block(name) {
                        for (key, value) in &vanilla.state {
                            properties
                                .entry(key.clone())
                                .or_default()
                                .insert(value.clone());
                        }
                    }
                    atlas.block_properties.insert(
                        name.into(),
                        properties
                            .into_iter()
                            .map(|(name, values)| {
                                let mut values: Vec<_> = values.into_iter().collect();
                                values.sort_unstable();
                                (name, values)
                            })
                            .collect(),
                    );
                    atlas.blockstates.insert(name.into(), state);
                }
            } else if let Some(name) = name
                .strip_prefix("assets/minecraft/models/block/")
                .and_then(|name| name.strip_suffix(".json"))
            {
                if let Ok(model) = serde_json::from_reader(&mut file) {
                    atlas.models.insert(name.into(), model);
                }
            } else if let Some(painting) = name
                .strip_prefix("assets/minecraft/textures/painting/")
                .and_then(|name| name.strip_suffix(".png"))
            {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                if let Ok(image) =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                {
                    atlas
                        .paintings
                        .insert(painting.to_owned(), image.into_rgba8());
                }
            } else if let Some(sign) = name
                .strip_prefix("assets/minecraft/textures/entity/signs/")
                .and_then(|name| name.strip_suffix(".png"))
            {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                if let Ok(image) =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                {
                    atlas.insert_sign_material(sign, &image.into_rgba8());
                }
            } else if let Some(name) = name
                .strip_prefix("assets/minecraft/textures/block/")
                .and_then(|name| name.strip_suffix(".png"))
            {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                let Ok(image) =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                else {
                    continue;
                };
                let mut image = image.to_rgba8();
                let height = image.height().min(image.width());
                let width = image.width();
                let frame = imageops::crop(&mut image, 0, 0, width, height).to_image();
                let mut tile = imageops::resize(&frame, TILE, TILE, imageops::FilterType::Nearest);
                let tint = match name {
                    "grass_block_top" | "grass_block_side_overlay" | "grass" | "fern" => {
                        Some([145, 189, 89])
                    }
                    "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
                    | "vine" => Some([119, 171, 71]),
                    "birch_leaves" => Some([128, 167, 85]),
                    "spruce_leaves" => Some([97, 153, 97]),
                    "water_still" | "water_flow" => Some([63, 118, 228]),
                    _ => None,
                };
                if let Some(tint) = tint {
                    for pixel in tile.pixels_mut() {
                        for channel in 0..3 {
                            pixel[channel] =
                                (u16::from(pixel[channel]) * tint[channel] / 255) as u8;
                        }
                    }
                }
                if name == "grass_block_side" {
                    grass_side = Some(tile.clone());
                }
                if name == "grass_block_side_overlay" {
                    grass_overlay = Some(tile.clone());
                }
                atlas.insert(name, &tile);
            }
        }
        if let (Some(mut side), Some(overlay)) = (grass_side, grass_overlay) {
            imageops::overlay(&mut side, &overlay, 0, 0);
            atlas.insert("grass_block_side", &side);
        }
        if client.is_some() {
            ensure!(atlas.models.len() > 100, "客户端 JAR 缺少原版方块模型");
        }
        atlas.source = custom.or(client).map(Path::to_path_buf);
        Ok(atlas)
    }

    pub fn block_name(&self, block: &str) -> String {
        let name = crate::minecraft::block_name(block);
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        block_names::translated_name(&self.block_names, name)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("方块（{name}）"))
    }

    pub(crate) fn item_name(&self, id: &str) -> &str {
        self.block_names.get(id).map_or("", String::as_str)
    }

    pub fn has_chinese_names(&self) -> bool {
        !self.block_names.is_empty()
    }

    pub fn reload_chinese_names(&mut self) {
        let names = block_names::discover();
        if !names.is_empty() {
            self.block_names = names;
        }
    }

    pub fn matching_blocks(&self, query: &str) -> Vec<String> {
        let query = query.trim().to_lowercase();
        let query = query.strip_prefix("minecraft:").unwrap_or(&query);
        let mut blocks: Vec<_> = self
            .blocks
            .iter()
            .filter(|block| {
                query.is_empty()
                    || block.contains(query)
                    || block_names::translated_name(&self.block_names, block)
                        .is_some_and(|name| name.to_lowercase().contains(query))
                    || vanilla_block(block)
                        .is_some_and(|data| data.name.to_lowercase().contains(query))
            })
            .cloned()
            .collect();
        blocks.sort_unstable();
        blocks
    }

    pub fn block_properties(&self, id: &str) -> HashMap<String, Vec<String>> {
        let name = id
            .split('[')
            .next()
            .unwrap_or(id)
            .strip_prefix("minecraft:")
            .unwrap_or(id.split('[').next().unwrap_or(id));
        self.block_properties.get(name).cloned().unwrap_or_default()
    }

    pub fn is_transparent(&self, id: &str) -> bool {
        let name = id
            .split('[')
            .next()
            .unwrap_or(id)
            .strip_prefix("minecraft:")
            .unwrap_or(id.split('[').next().unwrap_or(id));
        vanilla_block(name).is_some_and(|block| block.transparent)
    }

    fn model_texture(&self, block: &str, face: usize) -> Option<u32> {
        let mut model = block;
        let mut textures = HashMap::new();
        for _ in 0..8 {
            let Some(data) = self.models.get(model) else {
                break;
            };
            if let Some(values) = data["textures"].as_object() {
                for (key, value) in values {
                    if let Some(value) = value.as_str() {
                        textures.entry(key.as_str()).or_insert(value);
                    }
                }
            }
            let Some(parent) = data["parent"].as_str() else {
                break;
            };
            model = parent
                .strip_prefix("minecraft:")
                .unwrap_or(parent)
                .strip_prefix("block/")
                .unwrap_or(parent);
        }
        let face_key = ["east", "west", "up", "down", "south", "north"][face];
        let keys = match face {
            2 => [face_key, "top", "end", "all", "texture", "side"],
            3 => [face_key, "bottom", "end", "all", "texture", "side"],
            _ => [face_key, "side", "all", "wall", "texture", "particle"],
        };
        for key in keys {
            let Some(mut texture) = textures.get(key).copied() else {
                continue;
            };
            for _ in 0..8 {
                let Some(reference) = texture.strip_prefix('#') else {
                    break;
                };
                let Some(target) = textures.get(reference) else {
                    break;
                };
                texture = target;
            }
            let texture = texture.strip_prefix("minecraft:").unwrap_or(texture);
            if let Some(slot) = texture
                .strip_prefix("block/")
                .and_then(|name| self.textures.get(name))
            {
                return Some(*slot);
            }
        }
        None
    }

    fn tile(&self, block: &str, face: usize) -> u32 {
        let name = block
            .split('[')
            .next()
            .unwrap_or(block)
            .strip_prefix("minecraft:")
            .unwrap_or(block.split('[').next().unwrap_or(block));
        let variant = match name {
            "grass_block" => match face {
                2 => "grass_block_top",
                3 => "dirt",
                _ => "grass_block_side",
            },
            "water" => "water_still",
            "lava" => "lava_still",
            _ => name,
        };
        if variant != name {
            return self.textures.get(variant).copied().unwrap_or(0);
        }
        self.model_texture(name, face)
            .or_else(|| self.textures.get(name).copied())
            .unwrap_or_else(|| {
                if name.ends_with("_log") && (2..=3).contains(&face) {
                    self.textures
                        .get(&format!("{name}_top"))
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                }
            })
    }

    fn uv(slot: u32, [u, v]: [f32; 2]) -> [f32; 2] {
        let margin = 0.01;
        let edge = 1.0 - 2.0 * margin;
        [
            ((slot % COLS) as f32 + margin + u * edge) / COLS as f32,
            ((slot / COLS) as f32 + margin + v * edge) / ROWS as f32,
        ]
    }

    #[allow(dead_code)]
    pub fn icon(&self, block: &str) -> Rect {
        if let Some(icon) = self.icons.read().unwrap().get(block).copied() {
            return icon;
        }
        let slot = if crate::minecraft::block_name(block) == "minecraft:grass_block" {
            self.tile(block, 2)
        } else {
            self.special_quads(block)
                .and_then(|quads| {
                    quads
                        .iter()
                        .filter(|quad| quad.tile != 0)
                        .max_by(|a, b| a.area().total_cmp(&b.area()))
                        .map(|quad| quad.tile)
                })
                .unwrap_or_else(|| self.tile(block, 2))
        };
        let icon = Rect::from_min_max(
            Self::uv(slot, [0., 0.]).into(),
            Self::uv(slot, [1., 1.]).into(),
        );
        self.icons.write().unwrap().insert(block.to_owned(), icon);
        icon
    }

    pub fn item_frame_icon(&self) -> Option<Rect> {
        let slot = *self.textures.get("item_frame")?;
        Some(Rect::from_min_max(
            Self::uv(slot, [0., 0.]).into(),
            Self::uv(slot, [1., 1.]).into(),
        ))
    }

    pub fn painting_image(
        &self,
        ctx: &egui::Context,
        variant: &str,
    ) -> Option<egui::TextureHandle> {
        let key = format!("painting/{variant}");
        if let Some(image) = self.thumbnails.read().unwrap().get(&key).cloned() {
            return Some(image);
        }
        let pixels = self.paintings.get(variant)?;
        let image = ctx.load_texture(
            &key,
            egui::ColorImage::from_rgba_unmultiplied(
                [pixels.width() as usize, pixels.height() as usize],
                pixels.as_raw(),
            ),
            egui::TextureOptions::NEAREST,
        );
        self.thumbnails.write().unwrap().insert(key, image.clone());
        Some(image)
    }

    pub fn ui_image(&self, ctx: &egui::Context) -> egui::TextureHandle {
        ctx.load_texture(
            "Minecraft textures",
            egui::ColorImage::from_rgba_unmultiplied(
                [self.pixels.width() as usize, self.pixels.height() as usize],
                self.pixels.as_raw(),
            ),
            egui::TextureOptions::NEAREST,
        )
    }
}

fn add_variant_properties(key: &str, output: &mut HashMap<String, HashSet<String>>) {
    for item in key.split(',') {
        if let Some((name, value)) = item.split_once('=') {
            output.entry(name.into()).or_default().insert(value.into());
        }
    }
}

#[derive(Clone)]
pub struct Camera {
    pub origin: IVec3,
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Camera {
    pub fn at(pos: Pos) -> Self {
        Self {
            origin: IVec3::from_array(pos),
            target: Vec3::ZERO,
            yaw: 0.68,
            pitch: 0.65,
            distance: 48.0,
        }
    }

    pub fn matrix(&self, size: Vec2) -> Mat4 {
        let dir = Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        );
        let view = Mat4::look_at_rh(self.target + dir * self.distance, self.target, Vec3::Y);
        let aspect = (size.x / size.y.max(1.0)).max(0.05);
        Mat4::perspective_rh(43_f32.to_radians(), aspect, 0.2, 800.0) * view
    }

    /// 摄像机在世界坐标里的位置（用于让“面向玩家”的生物朝向镜头）。
    pub fn eye(&self) -> Vec3 {
        let direction = Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        );
        self.origin.as_vec3() + self.target + direction * self.distance
    }

    pub fn pan(&mut self, delta: Vec2, limit: f32) {
        let scale = self.distance * 0.0019;
        let right = Vec3::new(self.yaw.cos(), 0., -self.yaw.sin());
        let forward = Vec3::new(-self.yaw.sin(), 0., -self.yaw.cos());
        self.target += (-right * delta.x + forward * delta.y) * scale;
        self.target.x = self.target.x.clamp(-limit, limit);
        self.target.z = self.target.z.clamp(-limit, limit);
    }

    pub fn hit(&self, world: &World, rect: Rect, cursor: Pos2) -> Option<(Pos, Pos)> {
        let ndc = (cursor - rect.min) / rect.size() * 2.0 - Vec2::splat(1.0);
        let inv = self.matrix(rect.size()).inverse();
        let start = inv.project_point3(Vec3::new(ndc.x, -ndc.y, 0.));
        let direction = (inv.project_point3(Vec3::new(ndc.x, -ndc.y, 1.)) - start).normalize();
        let mut cell = start.floor().as_ivec3();
        let steps = direction.signum().as_ivec3();
        let increments = direction.abs().recip();
        let mut distances = Vec3::splat(f32::INFINITY);
        for axis in 0..3 {
            if direction[axis].abs() > f32::EPSILON {
                let boundary = cell[axis] as f32 + f32::from(steps[axis] > 0);
                distances[axis] = (boundary - start[axis]) / direction[axis];
            }
        }
        let mut previous = cell;
        for _ in 0..768 {
            let pos = (cell + self.origin).to_array();
            if !is_air(world.block(pos)) {
                return Some((pos, (previous + self.origin).to_array()));
            }
            let axis = if distances.x <= distances.y && distances.x <= distances.z {
                0
            } else if distances.y <= distances.z {
                1
            } else {
                2
            };
            if distances[axis] > 500.0 {
                break;
            }
            previous = cell;
            cell[axis] += steps[axis];
            distances[axis] += increments[axis];
        }
        None
    }

    /// 屏幕坐标射线与轴对齐包围盒求交，返回最近的距离；用于浏览工具点选生物。
    pub fn pick_box(&self, rect: Rect, cursor: Pos2, min: [f32; 3], max: [f32; 3]) -> Option<f32> {
        let min = Vec3::from_array(min) - self.origin.as_vec3();
        let max = Vec3::from_array(max) - self.origin.as_vec3();
        let ndc = (cursor - rect.min) / rect.size() * 2.0 - Vec2::splat(1.0);
        let inv = self.matrix(rect.size()).inverse();
        let start = inv.project_point3(Vec3::new(ndc.x, -ndc.y, 0.));
        let direction = (inv.project_point3(Vec3::new(ndc.x, -ndc.y, 1.)) - start).normalize();
        let mut near = 0.0_f32;
        let mut far = f32::INFINITY;
        for axis in 0..3 {
            let origin = start[axis];
            let delta = direction[axis];
            if delta.abs() < 1e-6 {
                if origin < min[axis] || origin > max[axis] {
                    return None;
                }
                continue;
            }
            let mut first = (min[axis] - origin) / delta;
            let mut last = (max[axis] - origin) / delta;
            if first > last {
                std::mem::swap(&mut first, &mut last);
            }
            near = near.max(first);
            far = far.min(last);
            if near > far {
                return None;
            }
        }
        (far >= 0.0).then_some(near.max(0.0))
    }

    pub fn outline(&self, rect: Rect, pos: Pos, color: Color32, painter: &egui::Painter) {
        let min = pos.map(|value| value as f32);
        self.outline_box(
            rect,
            [min[0] - 0.003, min[1] - 0.003, min[2] - 0.003],
            [min[0] + 1.006, min[1] + 1.006, min[2] + 1.006],
            color,
            painter,
        );
    }

    /// 世界坐标轴对齐包围盒的线框：用于选中生物 / 绑定方块的高亮。
    pub fn outline_box(
        &self,
        rect: Rect,
        min: [f32; 3],
        max: [f32; 3],
        color: Color32,
        painter: &egui::Painter,
    ) {
        let matrix = self.matrix(rect.size());
        let points: [Option<Pos2>; 8] = std::array::from_fn(|i| {
            let corner = Vec3::new(
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            );
            let projected = matrix * (corner - self.origin.as_vec3()).extend(1.);
            if projected.w <= 0.2 {
                return None;
            }
            let scaled = projected.truncate() / projected.w;
            Some(rect.min + Vec2::new(scaled.x + 1., 1. - scaled.y) * rect.size() * 0.5)
        });
        for i in 0..8 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    if let (Some(a), Some(b)) = (points[i], points[i | bit]) {
                        painter.line_segment([a, b], egui::Stroke::new(1.45_f32, color));
                    }
                }
            }
        }
    }

    /// 把世界坐标投影到视口屏幕坐标，用于绘制区域和生物标记。
    pub fn project(&self, rect: Rect, point: [f32; 3]) -> Option<Pos2> {
        let matrix = self.matrix(rect.size());
        let local = Vec3::from_array(point) - self.origin.as_vec3();
        let projected = matrix * local.extend(1.);
        if projected.w <= 0.2 {
            return None;
        }
        let scaled = projected.truncate() / projected.w;
        Some(rect.min + Vec2::new(scaled.x + 1., 1. - scaled.y) * rect.size() * 0.5)
    }

    /// 立方体区域线框。
    pub fn region_outline(
        &self,
        rect: Rect,
        min: Pos,
        max: Pos,
        color: Color32,
        painter: &egui::Painter,
    ) {
        let lo = [min[0] as f32, min[1] as f32, min[2] as f32];
        let hi = [max[0] as f32 + 1., max[1] as f32 + 1., max[2] as f32 + 1.];
        let corners: [[f32; 3]; 8] = std::array::from_fn(|index| {
            [
                if index & 1 == 0 { lo[0] } else { hi[0] },
                if index & 2 == 0 { lo[1] } else { hi[1] },
                if index & 4 == 0 { lo[2] } else { hi[2] },
            ]
        });
        let points: [Option<Pos2>; 8] = corners.map(|corner| self.project(rect, corner));
        for index in 0..8 {
            for bit in [1, 2, 4] {
                if index & bit == 0 {
                    if let (Some(a), Some(b)) = (points[index], points[index | bit]) {
                        painter.line_segment([a, b], egui::Stroke::new(1.6_f32, color));
                    }
                }
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub(crate) position: [f32; 3],
    pub(crate) uv: [f32; 2],
    pub(crate) shade: f32,
}

const FACES: [([i32; 3], [[f32; 3]; 4], f32); 6] = [
    (
        [1, 0, 0],
        [[1., 0., 1.], [1., 0., 0.], [1., 1., 0.], [1., 1., 1.]],
        0.72,
    ),
    (
        [-1, 0, 0],
        [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
        0.72,
    ),
    (
        [0, 1, 0],
        [[0., 1., 1.], [1., 1., 1.], [1., 1., 0.], [0., 1., 0.]],
        1.0,
    ),
    (
        [0, -1, 0],
        [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
        0.52,
    ),
    (
        [0, 0, 1],
        [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
        0.86,
    ),
    (
        [0, 0, -1],
        [[1., 0., 0.], [0., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
        0.86,
    ),
];

fn cutout(block: &str, atlas: &Atlas) -> bool {
    atlas.is_transparent(block)
        || block.contains("glass")
        || block.ends_with("_leaves")
        || block.ends_with(":water")
        || block.ends_with(":grass")
        || block.ends_with(":fern")
}

pub fn mesh(world: &World, origin: IVec3, atlas: &Atlas) -> Arc<Vec<Vertex>> {
    let mut vertices = Vec::new();
    let mut tiles = HashMap::new();
    let mut models = HashMap::new();
    let mut occluders = HashMap::new();
    let [mut left, mut right, mut front, mut back] = world.bounds;
    if world.is_flat() {
        let pad = crate::minecraft::FLAT_PREVIEW_RADIUS;
        left = left.max(origin.x - pad);
        right = right.min(origin.x + pad);
        front = front.max(origin.z - pad);
        back = back.min(origin.z + pad);
    }
    for y in world.height[0]..=world.height[1] {
        for z in front..=back {
            for x in left..=right {
                let block = world.block([x, y, z]);
                if is_air(block) {
                    continue;
                }
                let pos = (IVec3::new(x, y, z) - origin).as_vec3();
                let quads = models.entry(block).or_insert_with(|| {
                    if crate::minecraft::block_name(block) == "minecraft:grass_block"
                        && !block.contains("snowy=true")
                    {
                        // 现有草地图集已把染色的覆盖层合成到侧面。
                        None
                    } else {
                        atlas.special_quads(block)
                    }
                });
                if let Some(quads) = quads {
                    for quad in quads {
                        if let Some(face) = quad.cull {
                            let [dx, dy, dz] = FACES[face].0;
                            if (y == MIN_Y && dy == -1)
                                || face_occluded(
                                    world.block([x + dx, y + dy, z + dz]),
                                    block,
                                    atlas,
                                    &mut occluders,
                                )
                            {
                                continue;
                            }
                        }
                        for index in [0, 1, 2, 0, 2, 3] {
                            vertices.push(Vertex {
                                position: (pos + Vec3::from_array(quad.corners[index])).to_array(),
                                uv: quad.uvs[index],
                                shade: quad.shade,
                            });
                        }
                    }
                    continue;
                }
                let block_tiles = tiles.entry(block).or_insert_with(|| {
                    std::array::from_fn::<_, 6, _>(|face| atlas.tile(block, face))
                });
                for (face, &([dx, dy, dz], corners, shade)) in FACES.iter().enumerate() {
                    if y == MIN_Y && dy == -1 {
                        continue;
                    }
                    let neighbor = world.block([x + dx, y + dy, z + dz]);
                    if face_occluded(neighbor, block, atlas, &mut occluders) {
                        continue;
                    }
                    let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
                    for index in [0, 1, 2, 0, 2, 3] {
                        vertices.push(Vertex {
                            position: (pos + Vec3::from_array(corners[index])).to_array(),
                            uv: Atlas::uv(block_tiles[face], uv[index]),
                            shade,
                        });
                    }
                }
            }
        }
    }
    Arc::new(vertices)
}

impl SpecialQuad {
    fn area(&self) -> f32 {
        let [a, b, _, d] = self.corners.map(Vec3::from_array);
        (b - a).cross(d - a).length()
    }
}

fn face_occluded<'a>(
    neighbor: &'a str,
    block: &str,
    atlas: &Atlas,
    occluders: &mut HashMap<&'a str, bool>,
) -> bool {
    !is_air(neighbor)
        && (*occluders.entry(neighbor).or_insert_with(|| {
            !cutout(neighbor, atlas)
                && atlas
                    .special_quads(neighbor)
                    .is_none_or(|quads| full_cube(&quads))
        }) || (neighbor == block && merges_faces(block)))
}

fn full_cube(quads: &[SpecialQuad]) -> bool {
    let mut sides = 0u8;
    for quad in quads {
        let Some(face) = quad.cull else { return false };
        if quad.corners.iter().any(|corner| {
            !FACES[face].1.iter().any(|unit| {
                Vec3::from_array(*unit).distance_squared(Vec3::from_array(*corner)) < 1e-5
            })
        }) || quad.area() < 0.999
        {
            return false;
        }
        sides |= 1 << face;
    }
    sides == 0b11_1111
}

fn merges_faces(block: &str) -> bool {
    let name = crate::minecraft::block_name(block);
    name.ends_with("glass")
        || name.ends_with("_ice")
        || name == "minecraft:ice"
        || matches!(name, "minecraft:water" | "minecraft:lava")
}

/// 一个长方体六面的 UV 区域（贴图像素），和 Minecraft 模型里 `uv` 的语义一致。
#[derive(Clone, Copy)]
struct FaceUvs {
    right: [f32; 4],
    front: [f32; 4],
    left: [f32; 4],
    back: [f32; 4],
    top: [f32; 4],
    bottom: [f32; 4],
}

impl FaceUvs {
    /// 按 Minecraft 的长方体展开公式，从 (u0, v0) 和宽高深推算出六面 UV。
    fn strip(u0: f32, v0: f32, w: f32, h: f32, d: f32) -> Self {
        Self {
            right: [u0, v0 + d, u0 + d, v0 + d + h],
            front: [u0 + d, v0 + d, u0 + d + w, v0 + d + h],
            left: [u0 + d + w, v0 + d, u0 + 2. * d + w, v0 + d + h],
            back: [u0 + 2. * d + w, v0 + d, u0 + 2. * d + 2. * w, v0 + d + h],
            top: [u0 + d, v0, u0 + d + w, v0 + d],
            bottom: [u0 + d + w, v0, u0 + d + 2. * w, v0 + d],
        }
    }
}

/// 从 Mojang 官方 Bedrock 示例包（bedrock-samples）的实体模型 `geo.json` 里读出的长方体。
#[derive(Clone)]
struct GeoPart {
    bone: String,
    origin: [f32; 3],
    size: [f32; 3],
    uv: [f32; 2],
    rotation: [f32; 3],
    pivot: [f32; 3],
    inflate: f32,
}

fn json_vec3(value: Option<&Value>) -> Option<[f32; 3]> {
    let array = value?.as_array()?;
    Some([
        array.first()?.as_f64()? as f32,
        array.get(1)?.as_f64()? as f32,
        array.get(2)?.as_f64()? as f32,
    ])
}

/// 解析一个 geo.json：兼容旧版 `"geometry.xxx": { bones }` 和新版 `"minecraft:geometry": [{ bones }]`。
fn geo_parts(json: &str) -> Vec<GeoPart> {
    let Ok(root) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let geometry = if let Some(array) = root["minecraft:geometry"].as_array() {
        array.first()
    } else {
        root.as_object().and_then(|map| {
            map.iter()
                .find(|(key, _)| key.starts_with("geometry."))
                .map(|(_, value)| value)
        })
    };
    let Some(bones) = geometry.and_then(|geometry| geometry["bones"].as_array()) else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    for bone in bones {
        let bone_name = bone["name"].as_str().unwrap_or("").to_owned();
        let pivot = json_vec3(bone.get("pivot")).unwrap_or([0.; 3]);
        let rotation = json_vec3(bone.get("rotation"))
            .or_else(|| json_vec3(bone.get("bind_pose_rotation")))
            .unwrap_or([0.; 3]);
        let Some(cubes) = bone["cubes"].as_array() else {
            continue;
        };
        for cube in cubes {
            let Some(origin) = json_vec3(cube.get("origin")) else {
                continue;
            };
            let Some(size) = json_vec3(cube.get("size")) else {
                continue;
            };
            let uv = cube
                .get("uv")
                .and_then(|uv| uv.as_array())
                .map(|array| {
                    [
                        array.first().and_then(Value::as_f64).unwrap_or(0.) as f32,
                        array.get(1).and_then(Value::as_f64).unwrap_or(0.) as f32,
                    ]
                })
                .unwrap_or([0., 0.]);
            let inflate = cube.get("inflate").and_then(Value::as_f64).unwrap_or(0.) as f32;
            parts.push(GeoPart {
                bone: bone_name.clone(),
                origin,
                size,
                uv,
                rotation,
                pivot,
                inflate,
            });
        }
    }
    parts
}

/// 内置的生物模型：直接用官方 geo.json，避免手写部件尺寸/贴图对不上。
fn mob_models() -> &'static HashMap<String, Vec<GeoPart>> {
    static MODELS: std::sync::OnceLock<HashMap<String, Vec<GeoPart>>> = std::sync::OnceLock::new();
    MODELS.get_or_init(|| {
        let sources: [(&str, &str); 24] = [
            ("pig", include_str!("../assets/entity_models/pig.json")),
            ("cow", include_str!("../assets/entity_models/cow.json")),
            ("sheep", include_str!("../assets/entity_models/sheep.json")),
            (
                "chicken",
                include_str!("../assets/entity_models/chicken.json"),
            ),
            (
                "villager",
                include_str!("../assets/entity_models/villager.json"),
            ),
            (
                "zombie",
                include_str!("../assets/entity_models/zombie.json"),
            ),
            (
                "skeleton",
                include_str!("../assets/entity_models/skeleton.json"),
            ),
            (
                "spider",
                include_str!("../assets/entity_models/spider.json"),
            ),
            (
                "creeper",
                include_str!("../assets/entity_models/creeper.json"),
            ),
            (
                "enderman",
                include_str!("../assets/entity_models/enderman.json"),
            ),
            ("wolf", include_str!("../assets/entity_models/wolf.json")),
            ("cat", include_str!("../assets/entity_models/cat.json")),
            ("horse", include_str!("../assets/entity_models/horse.json")),
            (
                "rabbit",
                include_str!("../assets/entity_models/rabbit.json"),
            ),
            ("fox", include_str!("../assets/entity_models/fox.json")),
            ("goat", include_str!("../assets/entity_models/goat.json")),
            ("panda", include_str!("../assets/entity_models/panda.json")),
            (
                "polar_bear",
                include_str!("../assets/entity_models/polar_bear.json"),
            ),
            (
                "dolphin",
                include_str!("../assets/entity_models/dolphin.json"),
            ),
            ("squid", include_str!("../assets/entity_models/squid.json")),
            ("bat", include_str!("../assets/entity_models/bat.json")),
            ("bee", include_str!("../assets/entity_models/bee.json")),
            (
                "iron_golem",
                include_str!("../assets/entity_models/iron_golem.json"),
            ),
            (
                "snow_golem",
                include_str!("../assets/entity_models/snow_golem.json"),
            ),
        ];
        sources
            .into_iter()
            .map(|(key, json)| {
                let mut parts = geo_parts(json);
                adjust_model(key, &mut parts);
                (key.to_owned(), parts)
            })
            .filter(|(_, parts)| !parts.is_empty())
            .collect()
    })
}

/// 个别 Bedrock 模型的绑定姿势和 Java 版不同，这里按 Java 的站姿修正。
fn adjust_model(key: &str, parts: &mut [GeoPart]) {
    match key {
        // 末影人：Bedrock 绑定姿势里头和身体偏低，抬到腿的上方。
        "enderman" => {
            for part in parts.iter_mut() {
                let shift = match part.bone.as_str() {
                    "head" | "hat" => 18.,
                    _ => 4.,
                };
                part.origin[1] += shift;
                part.pivot[1] += shift;
            }
        }
        // 北极熊：Bedrock 绑定姿势是坐着的，把身体转成横放。
        "polar_bear" => {
            for part in parts.iter_mut() {
                if part.bone == "body" {
                    part.rotation = [90., 0., 0.];
                    part.pivot = [-2., 15., 12.];
                }
            }
        }
        _ => {}
    }
}

fn mob_parts(model: &str) -> Option<&'static [GeoPart]> {
    let key = model.rsplit(':').next().unwrap_or(model);
    mob_models().get(key).map(Vec::as_slice)
}

/// 人形生物皮肤图集：把项目里所有人形皮肤拼成一张 64 × 64 网格贴图。
pub struct SkinAtlas {
    pub pixels: RgbaImage,
    tiles: HashMap<Uuid, (Rect, [u32; 2])>,
    assets: HashMap<String, (Rect, [u32; 2])>,
}

impl SkinAtlas {
    pub fn from_entries(entries: &[Entry]) -> Self {
        let mut images: Vec<(Option<Uuid>, Option<String>, RgbaImage)> = Vec::new();
        for entry in entries.iter().filter(|entry| {
            entry.kind == Kind::Creature && entry.creature.kind == CreatureKind::Humanoid
        }) {
            if entry.creature.skin.pixels.len() != 64 * 64 {
                continue;
            }
            let mut flat = Vec::with_capacity(64 * 64 * 4);
            for pixel in &entry.creature.skin.pixels {
                flat.extend_from_slice(pixel);
            }
            let image = RgbaImage::from_raw(64, 64, flat).expect("皮肤像素数量正确");
            images.push((Some(entry.id), None, image));
        }
        for entry in entries {
            let mut push_image = |key: String, width: u32, height: u32, pixels: &[[u8; 4]]| {
                if width == 0
                    || height == 0
                    || width > 2048
                    || height > 2048
                    || pixels.len() != (width * height) as usize
                {
                    return;
                }
                let bytes: Vec<u8> = pixels.iter().flat_map(|pixel| *pixel).collect();
                if let Some(image) = RgbaImage::from_raw(width, height, bytes) {
                    images.push((None, Some(key), image));
                }
            };
            if entry.model.enabled {
                push_image(
                    format!("model:{}", entry.id),
                    entry.model.texture_width,
                    entry.model.texture_height,
                    &entry.model.texture,
                );
            }
            if entry.kind == Kind::Block && entry.block.texture_enabled {
                push_image(format!("block:{}", entry.id), 16, 16, &entry.block.pixels);
            }
            if entry.kind == Kind::Item {
                push_image(
                    format!("item:{}", entry.id),
                    16,
                    16,
                    &entry.item.as_ref().map_or(&[][..], |item| &item.pixels),
                );
            }
        }
        let width = images
            .iter()
            .map(|(_, _, image)| image.width())
            .max()
            .unwrap_or(64)
            .max(64)
            .min(2048);
        let total_height: u32 = images.iter().map(|(_, _, image)| image.height()).sum();
        let height = total_height.max(64);
        let mut pixels = RgbaImage::new(width, height);
        let mut tiles = HashMap::new();
        let mut assets = HashMap::new();
        let mut x = 0;
        let mut y = 0;
        let mut row_height = 0;
        for (id, key, image) in images {
            if x + image.width() > width {
                x = 0;
                y += row_height;
                row_height = 0;
            }
            imageops::replace(&mut pixels, &image, i64::from(x), i64::from(y));
            let uv = Rect::from_min_max(
                Pos2::new(x as f32 / width as f32, y as f32 / height as f32),
                Pos2::new(
                    (x + image.width()) as f32 / width as f32,
                    (y + image.height()) as f32 / height as f32,
                ),
            );
            let size = [image.width(), image.height()];
            if let Some(id) = id {
                tiles.insert(id, (uv, size));
            }
            if let Some(key) = key {
                assets.insert(key, (uv, size));
            }
            x += image.width();
            row_height = row_height.max(image.height());
        }
        Self {
            pixels,
            tiles,
            assets,
        }
    }

    /// 皮肤内容指纹：变化时重建图集。
    pub fn hash(entries: &[Entry]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for entry in entries.iter().filter(|entry| {
            entry.kind == Kind::Creature && entry.creature.kind == CreatureKind::Humanoid
        }) {
            entry.id.hash(&mut hasher);
            entry.creature.skin.pixels.hash(&mut hasher);
        }
        for entry in entries {
            entry.id.hash(&mut hasher);
            entry.model.enabled.hash(&mut hasher);
            entry.model.texture_width.hash(&mut hasher);
            entry.model.texture_height.hash(&mut hasher);
            entry.model.texture.hash(&mut hasher);
            entry.block.texture_enabled.hash(&mut hasher);
            entry.block.pixels.hash(&mut hasher);
            if let Some(item) = &entry.item {
                item.pixels.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn tile(&self, id: Uuid) -> Option<Rect> {
        self.tiles.get(&id).map(|(uv, _)| *uv)
    }

    pub fn size(&self, id: Uuid) -> Option<[u32; 2]> {
        self.tiles.get(&id).map(|(_, size)| *size)
    }

    pub(crate) fn model_tile(&self, id: Uuid) -> Option<(Rect, [u32; 2])> {
        self.assets.get(&format!("model:{id}")).copied()
    }

    pub(crate) fn block_tile(&self, id: Uuid) -> Option<(Rect, [u32; 2])> {
        self.assets.get(&format!("block:{id}")).copied()
    }

    pub(crate) fn item_tile(&self, id: Uuid) -> Option<(Rect, [u32; 2])> {
        self.assets.get(&format!("item:{id}")).copied()
    }
}

/// 人形生物网格（皮肤图集）。
pub fn humanoid_mesh(
    entries: &[Entry],
    skins: &SkinAtlas,
    origin: IVec3,
    viewer: Option<Vec3>,
) -> Vec<Vertex> {
    let mut vertices = Vec::new();
    for entry in entries.iter().filter(|entry| {
        entry.kind == Kind::Creature && entry.creature.kind == CreatureKind::Humanoid
    }) {
        let Some(spawn) = entry.creature.spawn else {
            continue;
        };
        let base = Vec3::new(spawn[0] as f32, spawn[1] as f32, spawn[2] as f32) - origin.as_vec3();
        let Some(tile) = skins.tile(entry.id) else {
            continue;
        };
        let Some(texture) = skins.size(entry.id) else {
            continue;
        };
        let start = vertices.len();
        for cube in crate::project::skin_elements(entry.creature.skin.slim) {
            push_cube(&mut vertices, base, tile, texture, &cube);
        }
        let yaw = face_yaw(spawn, viewer, entry.creature.look_at_player);
        spin_vertices(&mut vertices[start..], base, yaw);
    }
    vertices
}

/// 动物生物网格（实体图集）：每个生物用官方 geo.json 的部件和旋转。
pub fn animal_mesh(
    entries: &[Entry],
    entities: &EntityAtlas,
    origin: IVec3,
    viewer: Option<Vec3>,
) -> Vec<Vertex> {
    let mut vertices = Vec::new();
    for entry in entries
        .iter()
        .filter(|entry| entry.kind == Kind::Creature && entry.creature.kind == CreatureKind::Animal)
    {
        let Some(spawn) = entry.creature.spawn else {
            continue;
        };
        let base = Vec3::new(spawn[0] as f32, spawn[1] as f32, spawn[2] as f32) - origin.as_vec3();
        let start = vertices.len();
        let model = &entry.creature.model;
        if let (Some(tile), Some(size)) = (entities.tile(model), entities.size(model)) {
            append_animal_model(&mut vertices, model, base, tile, size);
        }
        let yaw = face_yaw(spawn, viewer, entry.creature.look_at_player);
        spin_vertices(&mut vertices[start..], base, yaw);
    }
    vertices
}

fn append_animal_model(
    vertices: &mut Vec<Vertex>,
    model: &str,
    base: Vec3,
    tile: Rect,
    texture: [u32; 2],
) {
    append_animal_model_inner(vertices, model, base, tile, texture, None);
}

pub(super) fn append_animated_animal_model(
    vertices: &mut Vec<Vertex>,
    model: &str,
    base: Vec3,
    tile: Rect,
    texture: [u32; 2],
    tick: f32,
    speed: f32,
) {
    append_animal_model_inner(vertices, model, base, tile, texture, Some((tick, speed)));
}

fn append_animal_model_inner(
    vertices: &mut Vec<Vertex>,
    model: &str,
    base: Vec3,
    tile: Rect,
    texture: [u32; 2],
    gait: Option<(f32, f32)>,
) {
    let Some(parts) = mob_parts(model) else {
        return;
    };
    let key = model
        .rsplit(':')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase();
    let move_amount = gait.map_or(0., |(_, speed)| (speed / 0.12).clamp(0., 1.));
    let phase = gait.map_or(0., |(tick, speed)| {
        tick * (0.55 + (speed * 8.).clamp(0., 1.8))
    });
    for part in parts {
        let (w, h, d) = (part.size[0], part.size[1], part.size[2]);
        if w <= 0. || h <= 0. || d <= 0. {
            // 官方模型里有少量零厚度方块（占位/贴片），画不出实体。
            continue;
        }
        let faces = FaceUvs::strip(part.uv[0], part.uv[1], w, h, d);
        let grow = part.inflate;
        let lo = [
            part.origin[0] - grow,
            part.origin[1] - grow,
            part.origin[2] - grow,
        ];
        let hi = [
            part.origin[0] + w + grow,
            part.origin[1] + h + grow,
            part.origin[2] + d + grow,
        ];
        let mut rotation = part.rotation;
        if gait.is_some() {
            let bone = part.bone.to_ascii_lowercase();
            let idle = (phase * 0.23).sin();
            let swing = phase.sin() * move_amount;
            match key.as_str() {
                "spider" if bone.starts_with("leg") => {
                    let index: usize = bone[3..].parse().unwrap_or(0);
                    rotation[0] += (phase
                        + if index % 2 == 0 {
                            0.
                        } else {
                            std::f32::consts::PI
                        })
                    .sin()
                        * 24.
                        * move_amount.max(0.15);
                }
                "chicken" if bone.starts_with("leg") => {
                    rotation[0] += (phase
                        + if bone.ends_with('0') {
                            0.
                        } else {
                            std::f32::consts::PI
                        })
                    .sin()
                        * 28.
                        * move_amount;
                }
                "chicken" if bone.starts_with("wing") => {
                    rotation[2] += (phase * 1.4).sin() * (8. + 26. * move_amount);
                }
                "chicken" | "bat" | "bee" if bone.contains("wing") => {
                    rotation[2] += (phase * 2.2).sin() * (12. + 34. * move_amount);
                }
                "dolphin" | "squid" if bone.contains("tail") || bone.contains("tentacle") => {
                    let offset = bone.bytes().last().unwrap_or(0) as f32;
                    rotation[0] += (phase * 0.8 + offset).sin() * (8. + 22. * move_amount);
                }
                "enderman" | "iron_golem" | "snow_golem"
                    if bone.contains("arm") || bone.contains("leg") =>
                {
                    let phase_offset = if bone.contains("left") || bone.ends_with('1') {
                        std::f32::consts::PI
                    } else {
                        0.
                    };
                    rotation[0] += (phase + phase_offset).sin() * 24. * move_amount;
                }
                _ if bone.starts_with("leg")
                    || bone.contains("frontleg")
                    || bone.contains("backleg")
                    || bone.contains("front_leg")
                    || bone.contains("back_leg") =>
                {
                    let group = if bone.contains("left") {
                        1
                    } else if bone.contains("right") {
                        0
                    } else {
                        bone.bytes()
                            .find(|byte| byte.is_ascii_digit())
                            .map_or(0, |digit| (digit - b'0') % 2)
                    };
                    rotation[0] += (phase + f32::from(group as u8) * std::f32::consts::PI).sin()
                        * 28.
                        * move_amount;
                }
                _ if bone.contains("wing") => {
                    rotation[2] += (phase * 2.2).sin() * (10. + 32. * move_amount);
                }
                _ if bone.contains("tail") => {
                    rotation[2] += (phase * 0.7).sin() * (6. + 8. * move_amount);
                }
                _ if bone.contains("head") || bone.contains("neck") => {
                    rotation[0] += idle * 1.8 + swing * 3.2;
                }
                _ if bone == "body" => {
                    rotation[0] += idle * 0.8;
                }
                _ => {}
            }
        }
        push_box(
            vertices, base, tile, texture, lo, hi, rotation, part.pivot, &faces, false,
        );
    }
}

/// 面向玩家：模型默认朝 -Z，按模型到观察者的方向算绕 Y 的偏航角。
fn face_yaw(spawn: Pos, viewer: Option<Vec3>, enabled: bool) -> f32 {
    if !enabled {
        return 0.0;
    }
    let Some(viewer) = viewer else {
        return 0.0;
    };
    let dx = viewer.x - spawn[0] as f32;
    let dz = viewer.z - spawn[2] as f32;
    (-dx).atan2(-dz)
}

fn spin_vertices(vertices: &mut [Vertex], base: Vec3, yaw: f32) {
    if yaw == 0.0 {
        return;
    }
    let spin = glam::Quat::from_rotation_y(yaw);
    for vertex in vertices {
        let local = Vec3::from_array(vertex.position) - base;
        vertex.position = (base + spin * local).to_array();
    }
}

fn push_cube(
    vertices: &mut Vec<Vertex>,
    base: Vec3,
    tile: Rect,
    texture: [u32; 2],
    cube: &crate::project::SkinCube,
) {
    let faces = FaceUvs {
        right: cube.uv.right,
        front: cube.uv.front,
        left: cube.uv.left,
        back: cube.uv.back,
        top: cube.uv.top,
        bottom: cube.uv.bottom,
    };
    push_box(
        vertices,
        base,
        tile,
        texture,
        cube.from,
        cube.to,
        [0., 0., 0.],
        [0., 0., 0.],
        &faces,
        !cube.top_face,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_box(
    vertices: &mut Vec<Vertex>,
    base: Vec3,
    tile: Rect,
    texture: [u32; 2],
    lo: [f32; 3],
    hi: [f32; 3],
    rotation: [f32; 3],
    pivot: [f32; 3],
    faces: &FaceUvs,
    top_face: bool,
) {
    // 模型单位是 16 = 1 格。
    let scale = 1.0 / 16.0;
    let pivot = Vec3::from_array(pivot) * scale;
    let spin = if rotation == [0., 0., 0.] {
        None
    } else {
        Some(glam::Quat::from_euler(
            glam::EulerRot::XYZ,
            // Bedrock 的旋转角度方向和右手系相反，取负号才能让身体横放、四肢贴合。
            -rotation[0].to_radians(),
            -rotation[1].to_radians(),
            -rotation[2].to_radians(),
        ))
    };
    let place = |corner: [f32; 3]| {
        let local = Vec3::from_array(corner) * scale;
        let rotated = match spin {
            Some(spin) => pivot + spin * (local - pivot),
            None => local,
        };
        (base + rotated).to_array()
    };
    let to_uv = |u: f32, v: f32| {
        let u = u.clamp(0., texture[0] as f32);
        let v = v.clamp(0., texture[1] as f32);
        [
            tile.min.x + tile.width() * (u / texture[0] as f32),
            tile.min.y + tile.height() * (v / texture[1] as f32),
        ]
    };
    let lo = Vec3::from_array(lo);
    let hi = Vec3::from_array(hi);
    // 六面：角点顺序与地形 FACES 一致；UV 区域和贴图朝向按“从外面看”的约定。
    let sides: [([[f32; 3]; 4], [f32; 4], bool, f32); 6] = [
        (
            [[1., 0., 1.], [1., 0., 0.], [1., 1., 0.], [1., 1., 1.]],
            faces.left,
            false,
            0.72,
        ),
        (
            [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
            faces.right,
            false,
            0.72,
        ),
        (
            [[0., 1., 1.], [1., 1., 1.], [1., 1., 0.], [0., 1., 0.]],
            faces.top,
            top_face,
            1.0,
        ),
        (
            [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
            faces.bottom,
            false,
            0.55,
        ),
        (
            [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
            faces.back,
            false,
            0.8,
        ),
        (
            [[1., 0., 0.], [0., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
            faces.front,
            false,
            0.8,
        ),
    ];
    for (corners, uv, skip, shade) in sides {
        if skip {
            continue;
        }
        let uvs = if shade < 0.6 {
            [
                to_uv(uv[2], uv[1]),
                to_uv(uv[0], uv[1]),
                to_uv(uv[0], uv[3]),
                to_uv(uv[2], uv[3]),
            ]
        } else {
            [
                to_uv(uv[0], uv[3]),
                to_uv(uv[2], uv[3]),
                to_uv(uv[2], uv[1]),
                to_uv(uv[0], uv[1]),
            ]
        };
        for index in [0, 1, 2, 0, 2, 3] {
            let corner = Vec3::new(corners[index][0], corners[index][1], corners[index][2]);
            let position = lo + (hi - lo) * corner;
            vertices.push(Vertex {
                position: place(position.to_array()),
                uv: uvs[index],
                shade,
            });
        }
    }
}

pub struct Viewport {
    pub matrix: Mat4,
    pub mesh: Arc<Vec<Vertex>>,
    pub atlas: Arc<Atlas>,
    pub animals: Arc<Vec<Vertex>>,
    pub entities: Arc<EntityAtlas>,
    pub humans: Arc<Vec<Vertex>>,
    pub skins: Arc<SkinAtlas>,
}

pub fn init_gpu(state: &egui_wgpu::RenderState) {
    let device = &state.device;
    let shader = device.create_shader_module(wgpu::include_wgsl!("terrain.wgsl"));
    let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32];
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Voxel Atlas Vulkan terrain"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            }],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: state.target_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Camera projection"),
        size: 64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    state.renderer.write().callback_resources.insert(Gpu {
        pipeline,
        uniform,
        texture: None,
        vertices: None,
        entity_texture: None,
        animal_vertices: None,
        skin_texture: None,
        human_vertices: None,
    });
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    texture: Option<(Arc<Atlas>, wgpu::BindGroup)>,
    vertices: Option<(Arc<Vec<Vertex>>, wgpu::Buffer, u32)>,
    entity_texture: Option<(Arc<EntityAtlas>, wgpu::BindGroup)>,
    animal_vertices: Option<(Arc<Vec<Vertex>>, wgpu::Buffer, u32)>,
    skin_texture: Option<(Arc<SkinAtlas>, wgpu::BindGroup)>,
    human_vertices: Option<(Arc<Vec<Vertex>>, wgpu::Buffer, u32)>,
}

impl egui_wgpu::CallbackTrait for Viewport {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let gpu = resources
            .get_mut::<Gpu>()
            .expect("terrain pipeline initialized");
        if gpu
            .texture
            .as_ref()
            .is_none_or(|(atlas, _)| !Arc::ptr_eq(atlas, &self.atlas))
        {
            let texture = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("Minecraft atlas"),
                    size: wgpu::Extent3d {
                        width: self.atlas.pixels.width(),
                        height: self.atlas.pixels.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                self.atlas.pixels.as_raw(),
            );
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Terrain materials and camera"),
                layout: &gpu.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: gpu.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            gpu.texture = Some((self.atlas.clone(), bind));
        }
        if gpu
            .vertices
            .as_ref()
            .is_none_or(|(mesh, _, _)| !Arc::ptr_eq(mesh, &self.mesh))
        {
            let contents = bytemuck::cast_slice(&self.mesh);
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Visible world faces"),
                contents: if contents.is_empty() {
                    &[0; 24]
                } else {
                    contents
                },
                usage: wgpu::BufferUsages::VERTEX,
            });
            gpu.vertices = Some((self.mesh.clone(), buffer, self.mesh.len() as u32));
        }
        // 生物贴图（实体图集）单独一张纹理。
        if !self.entities.is_empty()
            && gpu
                .entity_texture
                .as_ref()
                .is_none_or(|(atlas, _)| !Arc::ptr_eq(atlas, &self.entities))
        {
            let texture = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("Minecraft entity atlas"),
                    size: wgpu::Extent3d {
                        width: self.entities.pixels.width(),
                        height: self.entities.pixels.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                self.entities.pixels.as_raw(),
            );
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Entity textures and camera"),
                layout: &gpu.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: gpu.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            gpu.entity_texture = Some((self.entities.clone(), bind));
        }
        if !self.animals.is_empty()
            && gpu
                .animal_vertices
                .as_ref()
                .is_none_or(|(mesh, _, _)| !Arc::ptr_eq(mesh, &self.animals))
        {
            let contents = bytemuck::cast_slice(&self.animals);
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Creature boxes"),
                contents,
                usage: wgpu::BufferUsages::VERTEX,
            });
            gpu.animal_vertices = Some((self.animals.clone(), buffer, self.animals.len() as u32));
        }
        // 人形皮肤图集单独一张纹理。
        if !self.skins.is_empty()
            && gpu
                .skin_texture
                .as_ref()
                .is_none_or(|(atlas, _)| !Arc::ptr_eq(atlas, &self.skins))
        {
            let texture = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("Minecraft skin atlas"),
                    size: wgpu::Extent3d {
                        width: self.skins.pixels.width(),
                        height: self.skins.pixels.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                self.skins.pixels.as_raw(),
            );
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Skin textures and camera"),
                layout: &gpu.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: gpu.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            gpu.skin_texture = Some((self.skins.clone(), bind));
        }
        if !self.humans.is_empty()
            && gpu
                .human_vertices
                .as_ref()
                .is_none_or(|(mesh, _, _)| !Arc::ptr_eq(mesh, &self.humans))
        {
            let contents = bytemuck::cast_slice(&self.humans);
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Humanoid boxes"),
                contents,
                usage: wgpu::BufferUsages::VERTEX,
            });
            gpu.human_vertices = Some((self.humans.clone(), buffer, self.humans.len() as u32));
        }
        queue.write_buffer(
            &gpu.uniform,
            0,
            bytemuck::cast_slice(&self.matrix.to_cols_array()),
        );
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let gpu = resources
            .get::<Gpu>()
            .expect("terrain pipeline initialized");
        if let (Some((_, texture)), Some((_, vertices, count))) = (&gpu.texture, &gpu.vertices) {
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, texture, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let (Some((_, texture)), Some((_, vertices, count))) =
            (&gpu.entity_texture, &gpu.animal_vertices)
        {
            pass.set_bind_group(0, texture, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let (Some((_, texture)), Some((_, vertices, count))) =
            (&gpu.skin_texture, &gpu.human_vertices)
        {
            pass.set_bind_group(0, texture, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }
}
