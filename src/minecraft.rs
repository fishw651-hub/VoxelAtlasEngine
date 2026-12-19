use crate::project::valid_identifier;
use anyhow::{bail, ensure, Context, Result};
use fastnbt::{LongArray, Value};
use flate2::{
    read::{GzDecoder, ZlibDecoder},
    write::{GzEncoder, ZlibEncoder},
    Compression,
};
use serde_json::{json, Value as Json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const VERSION: &str = "1.19.4";
pub const DATA_VERSION: i32 = 3337;
pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const AIR: &str = "minecraft:air";
pub(crate) const FLAT_PREVIEW_RADIUS: i32 = 128;
pub type Pos = [i32; 3];

#[derive(serde::Deserialize)]
pub struct VanillaBlock {
    pub id: String,
    pub name: String,
    pub hardness: f32,
    pub diggable: bool,
    #[serde(default)]
    pub transparent: bool,
    #[serde(default)]
    pub state: BTreeMap<String, String>,
}

pub fn vanilla_blocks() -> &'static BTreeMap<String, VanillaBlock> {
    static BLOCKS: std::sync::OnceLock<BTreeMap<String, VanillaBlock>> = std::sync::OnceLock::new();
    BLOCKS.get_or_init(|| {
        let blocks: Vec<VanillaBlock> =
            serde_json::from_str(include_str!("../assets/vanilla_blocks_1.19.4.json"))
                .expect("bundled 1.19.4 block registry");
        blocks
            .into_iter()
            .map(|block| (block.id.clone(), block))
            .collect()
    })
}

pub fn vanilla_block_ids() -> &'static std::collections::HashSet<&'static str> {
    static IDS: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        include_str!("../assets/vanilla_block_ids_1.19.4.txt")
            .lines()
            .collect()
    })
}

pub fn vanilla_block(id: &str) -> Option<&'static VanillaBlock> {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    if experimental_block(id) || !vanilla_block_ids().contains(id) {
        return None;
    }
    vanilla_blocks().get(id)
}

pub fn default_block_state(spec: &str) -> String {
    let name = block_name(spec);
    let resource = name.strip_prefix("minecraft:").unwrap_or(name);
    let Some(block) = vanilla_block(resource) else {
        return spec.to_owned();
    };
    if block.state.is_empty() {
        return format!("minecraft:{resource}");
    }
    let properties = block
        .state
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("minecraft:{resource}[{properties}]")
}

pub fn experimental_block(id: &str) -> bool {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    id.starts_with("cherry_")
        || id.contains("_cherry_")
        || id.starts_with("bamboo_") && !matches!(id, "bamboo_sapling" | "bamboo")
        || id == "bamboo_block"
        || id == "stripped_bamboo_block"
        || id.contains("torchflower")
        || matches!(
            id,
            "decorated_pot"
                | "pink_petals"
                | "suspicious_sand"
                | "chiseled_bookshelf"
                | "piglin_head"
                | "piglin_wall_head"
        )
}
type Nbt = HashMap<String, Value>;
type ChunkPos = (i32, i32);
type Edits = Vec<(Pos, String)>;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("文件缺少父目录")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("写入 {}", path.display()))?;
    Ok(())
}

fn from_json(value: Json) -> Value {
    match value {
        Json::Bool(value) => Value::Byte(i8::from(value)),
        Json::Number(value) => Value::Int(value.as_i64().unwrap_or_default() as i32),
        Json::String(value) => Value::String(value),
        Json::Array(values) => Value::List(values.into_iter().map(from_json).collect()),
        Json::Object(values) => Value::Compound(
            values
                .into_iter()
                .map(|(key, val)| (key, from_json(val)))
                .collect(),
        ),
        Json::Null => unreachable!("null is not an NBT tag"),
    }
}

fn get_compound(value: Option<&Value>) -> Option<&Nbt> {
    match value? {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

fn get_string(value: Option<&Value>) -> Option<&str> {
    match value? {
        Value::String(value) => Some(value),
        _ => None,
    }
}

fn get_int(value: Option<&Value>) -> Option<i32> {
    match value? {
        Value::Byte(value) => Some(i32::from(*value)),
        Value::Short(value) => Some(i32::from(*value)),
        Value::Int(value) => Some(*value),
        _ => None,
    }
}

fn palette_name(entry: &Nbt) -> Result<String> {
    let name = get_string(entry.get("Name")).context("方块缺少 Name")?;
    let Some(Value::Compound(properties)) = entry.get("Properties") else {
        return Ok(name.to_owned());
    };
    let mut properties = properties
        .iter()
        .map(|(key, value)| {
            Ok(format!(
                "{key}={}",
                get_string(Some(value)).with_context(|| format!("方块属性 {key} 必须为字符串"))?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    properties.sort_unstable();
    Ok(if properties.is_empty() {
        name.to_owned()
    } else {
        format!("{name}[{}]", properties.join(","))
    })
}

pub fn block_name(spec: &str) -> &str {
    spec.split_once('[').map_or(spec, |(name, _)| name)
}

pub(crate) fn palette_tag(spec: &str) -> Result<Value> {
    let Some(open) = spec.find('[') else {
        ensure!(valid_identifier(spec), "方块 ID 无效");
        ensure!(
            vanilla_block(spec).is_some(),
            "仅支持 Minecraft 1.19.4 原版方块"
        );
        return Ok(from_json(json!({"Name": spec})));
    };
    ensure!(spec.ends_with(']'), "方块状态缺少右方括号");
    let name = &spec[..open];
    let resource = name.strip_prefix("minecraft:").unwrap_or(name);
    let block = vanilla_block(resource).context("仅支持 Minecraft 1.19.4 原版方块")?;
    let mut properties: serde_json::Map<String, Json> = block
        .state
        .iter()
        .map(|(key, value)| (key.clone(), json!(value)))
        .collect();
    for item in spec[open + 1..spec.len() - 1].split(',') {
        let Some((key, value)) = item.split_once('=') else {
            bail!("方块属性应为 property=value");
        };
        ensure!(
            !key.is_empty()
                && !value.is_empty()
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
                && value.bytes().all(|byte| byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || b"_.-".contains(&byte)),
            "方块状态属性无效"
        );
        ensure!(block.state.contains_key(key), "方块不支持状态属性 {key}");
        properties.insert(key.into(), json!(value));
    }
    Ok(from_json(json!({"Name": name, "Properties": properties})))
}

pub fn read_level(world: &Path) -> Result<Nbt> {
    let mut bytes = Vec::new();
    GzDecoder::new(File::open(world.join("level.dat")).context("找不到 level.dat")?)
        .read_to_end(&mut bytes)?;
    fastnbt::from_bytes(&bytes).context("无法解析 level.dat")
}

pub fn level_data(level: &Nbt) -> Result<&Nbt> {
    let data = get_compound(level.get("Data")).context("level.dat 缺少 Data 标签")?;
    ensure!(
        get_int(data.get("DataVersion")) == Some(DATA_VERSION),
        "仅支持 Minecraft Java {VERSION}（DataVersion {DATA_VERSION}）"
    );
    Ok(data)
}

pub fn level_name(level: &Nbt) -> Result<&str> {
    Ok(get_string(level_data(level)?.get("LevelName")).unwrap_or("未命名地图"))
}

fn worldgen() -> Value {
    let mut settings = from_json(json!({
        "generate_features": false, "bonus_chest": false,
        "dimensions": {
            "minecraft:overworld": {"type":"minecraft:overworld", "generator":{"type":"minecraft:flat", "settings":{
                "structure_overrides": [], "layers": [
                    {"height":1, "block":"minecraft:bedrock"}, {"height":2, "block":"minecraft:dirt"},
                    {"height":1, "block":"minecraft:grass_block"}
                ], "lakes":false, "features":false, "biome":"minecraft:plains"
            }}},
            "minecraft:the_nether": {"type":"minecraft:the_nether", "generator":{"type":"minecraft:noise",
                "settings":"minecraft:nether", "biome_source":{"type":"minecraft:multi_noise", "preset":"minecraft:nether"}}},
            "minecraft:the_end": {"type":"minecraft:the_end", "generator":{"type":"minecraft:noise",
                "settings":"minecraft:end", "biome_source":{"type":"minecraft:the_end"}}}
        }
    }));
    if let Value::Compound(values) = &mut settings {
        values.insert("seed".into(), Value::Long(0));
    }
    settings
}

pub fn save_level(world: &Path, name: &str) -> Result<()> {
    let mut level = if world.join("level.dat").is_file() {
        let level = read_level(world)?;
        level_data(&level)?;
        level
    } else {
        let Value::Compound(mut data) = from_json(json!({
            "DataVersion": DATA_VERSION,
            "version": 19133, "Version": {"Id": DATA_VERSION, "Name": VERSION, "Series": "main", "Snapshot": false},
            "GameType": 1, "hardcore":false, "allowCommands":true, "initialized":true,
            "SpawnX": 0, "SpawnY": -60, "SpawnZ": 0, "Time": 0, "DayTime": 6000,
            "Difficulty": 2, "difficulty_locked": false
        })) else {
            unreachable!()
        };
        data.extend([
            ("WorldGenSettings".into(), worldgen()),
            ("SpawnAngle".into(), Value::Float(0.0)),
            ("Time".into(), Value::Long(0)),
            ("DayTime".into(), Value::Long(6000)),
        ]);
        HashMap::from([("Data".into(), Value::Compound(data))])
    };
    let Some(Value::Compound(data)) = level.get_mut("Data") else {
        unreachable!()
    };
    data.insert("LevelName".into(), Value::String(name.into()));
    data.insert("LastPlayed".into(), Value::Long(now()));
    let packs = data
        .entry("DataPacks".into())
        .or_insert_with(|| from_json(json!({"Enabled":["vanilla"], "Disabled":[]})));
    if let Value::Compound(packs) = packs {
        const PACK: &str = "file/voxel_atlas";
        if let Some(Value::List(enabled)) = packs.get_mut("Enabled") {
            if !enabled
                .iter()
                .any(|tag| get_string(Some(tag)) == Some(PACK))
            {
                enabled.push(Value::String(PACK.into()));
            }
        }
        if let Some(Value::List(disabled)) = packs.get_mut("Disabled") {
            disabled.retain(|tag| get_string(Some(tag)) != Some(PACK));
        }
    }
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(&fastnbt::to_bytes(&level)?)?;
    atomic_write(&world.join("level.dat"), &gzip.finish()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_registry_covers_1194_blocks_and_filters_120_additions() {
        let palette_count = vanilla_block_ids()
            .iter()
            .copied()
            .filter(|id| {
                !matches!(*id, "air" | "cave_air" | "void_air") && vanilla_block(id).is_some()
            })
            .count();
        assert_eq!(palette_count, 948);
        assert!(
            vanilla_blocks()
                .keys()
                .filter(|id| vanilla_block(id).is_some())
                .count()
                >= 950
        );
        assert!(vanilla_block("minecraft:oak_hanging_sign").is_some());
        assert!(vanilla_block("minecraft:bamboo_sapling").is_some());
        for id in [
            "cherry_planks",
            "bamboo_planks",
            "chiseled_bookshelf",
            "decorated_pot",
            "suspicious_sand",
            "pink_petals",
            "torchflower",
            "piglin_head",
        ] {
            assert!(
                vanilla_block(id).is_none(),
                "{id} should be excluded from 1.19.4"
            );
        }
    }

    #[test]
    fn default_block_state_adds_all_vanilla_properties() {
        assert_eq!(
            default_block_state("minecraft:oak_stairs"),
            "minecraft:oak_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]"
        );
    }
}

#[derive(Clone)]
pub struct Flat {
    layers: Vec<String>,
    biome: String,
}

impl Flat {
    fn from_level(data: &Nbt) -> Option<Self> {
        let settings = get_compound(data.get("WorldGenSettings"))?;
        let dimensions = get_compound(settings.get("dimensions"))?;
        let overworld = get_compound(dimensions.get("minecraft:overworld"))?;
        let generator = get_compound(overworld.get("generator"))?;
        if get_string(generator.get("type"))? != "minecraft:flat" {
            return None;
        }
        let settings = get_compound(generator.get("settings"))?;
        let Value::List(layers) = settings.get("layers")? else {
            return None;
        };
        let mut blocks = Vec::new();
        for layer in layers {
            let layer = get_compound(Some(layer))?;
            let height = get_int(layer.get("height"))?.clamp(0, MAX_Y - MIN_Y + 1);
            let name = get_string(layer.get("block"))?;
            blocks.extend(std::iter::repeat_n(name.to_owned(), height as usize));
            blocks.truncate((MAX_Y - MIN_Y + 1) as usize);
        }
        Some(Self {
            layers: blocks,
            biome: get_string(settings.get("biome"))
                .unwrap_or("minecraft:plains")
                .into(),
        })
    }

    fn block(&self, y: i32) -> &str {
        self.layers
            .get((y - MIN_Y) as usize)
            .map(String::as_str)
            .unwrap_or(AIR)
    }
}

struct Section {
    names: Vec<String>,
    indices: Vec<usize>,
}

fn bits(palette: usize) -> usize {
    ((usize::BITS - palette.saturating_sub(1).leading_zeros()) as usize).max(4)
}

impl Section {
    fn read(data: &Nbt, section_y: i32) -> Result<Self> {
        let Some(states) = get_compound(data.get("block_states")) else {
            return Ok(Self {
                names: vec![AIR.into()],
                indices: vec![0; 4096],
            });
        };
        let Some(Value::List(palette)) = states.get("palette") else {
            bail!("区段 {section_y} 缺少方块调色板");
        };
        ensure!(
            !palette.is_empty() && palette.len() <= 4096,
            "区段 {section_y} 的方块调色板无效"
        );
        let names = palette
            .iter()
            .map(|entry| {
                get_compound(Some(entry))
                    .context("方块调色板项无效")
                    .and_then(palette_name)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut indices = vec![0; 4096];
        if names.len() > 1 {
            let Some(Value::LongArray(packed)) = states.get("data") else {
                bail!("区段 {section_y} 缺少方块数据");
            };
            let bits = bits(names.len());
            let per_long = 64 / bits;
            let mask = (1_u64 << bits) - 1;
            ensure!(
                packed.len() >= 4096_usize.div_ceil(per_long),
                "区段 {section_y} 的方块数据不完整"
            );
            for (i, index) in indices.iter_mut().enumerate() {
                *index =
                    (((packed[i / per_long] as u64) >> ((i % per_long) * bits)) & mask) as usize;
                ensure!(
                    *index < names.len(),
                    "区段 {section_y} 中的方块索引超出调色板"
                );
            }
        }
        Ok(Self { names, indices })
    }

    fn index([x, y, z]: Pos) -> usize {
        (y.rem_euclid(16) * 256 + z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize
    }

    fn update(raw: &mut Nbt, section_y: i32, edits: &[(Pos, String)]) -> Result<()> {
        let mut section = Self::read(raw, section_y)?;
        let key = "block_states".to_owned();
        let original = get_compound(raw.get(&key));
        let mut palette = match original.and_then(|states| states.get("palette")) {
            Some(Value::List(entries)) => entries.clone(),
            _ => vec![from_json(json!({"Name": AIR}))],
        };
        for (pos, block) in edits {
            let entry = palette_tag(block)?;
            let index = palette
                .iter()
                .position(|state| *state == entry)
                .unwrap_or_else(|| {
                    palette.push(entry);
                    palette.len() - 1
                });
            section.indices[Self::index(*pos)] = index;
        }
        let mut remap = vec![usize::MAX; palette.len()];
        let mut compact = Vec::new();
        for index in &mut section.indices {
            if remap[*index] == usize::MAX {
                remap[*index] = compact.len();
                compact.push(palette[*index].clone());
            }
            *index = remap[*index];
        }
        let mut states = HashMap::new();
        if compact.len() > 1 {
            let bits = bits(compact.len());
            let per_long = 64 / bits;
            let mut packed = vec![0_i64; 4096_usize.div_ceil(per_long)];
            for (idx, value) in section.indices.into_iter().enumerate() {
                packed[idx / per_long] |= (value as i64) << ((idx % per_long) * bits);
            }
            states.insert("data".into(), Value::LongArray(LongArray::new(packed)));
        }
        states.insert("palette".into(), Value::List(compact));
        raw.insert(key, Value::Compound(states));
        Ok(())
    }
}

struct Chunk {
    sections: HashMap<i32, Section>,
    block_entities: HashMap<Pos, Nbt>,
}

impl Chunk {
    fn read(raw: &Nbt) -> Result<Self> {
        let mut sections = HashMap::new();
        if let Some(Value::List(list)) = raw.get("sections") {
            for entry in list {
                if let Some(data) = get_compound(Some(entry)) {
                    let y = get_int(data.get("Y")).context("区段缺少 Y 坐标")?;
                    sections.insert(y, Section::read(data, y)?);
                }
            }
        }
        let mut block_entities = HashMap::new();
        if let Some(Value::List(entities)) = raw.get("block_entities") {
            for entity in entities
                .iter()
                .filter_map(|value| get_compound(Some(value)))
            {
                if let Some(position) = tag_position(entity) {
                    block_entities.insert(position, entity.clone());
                }
            }
        }
        Ok(Self {
            sections,
            block_entities,
        })
    }

    fn block(&self, pos: Pos) -> &str {
        let Some(section) = self.sections.get(&pos[1].div_euclid(16)) else {
            return AIR;
        };
        &section.names[section.indices[Section::index(pos)]]
    }
}

fn tag_position(tag: &Nbt) -> Option<Pos> {
    Some([
        get_int(tag.get("x"))?,
        get_int(tag.get("y"))?,
        get_int(tag.get("z"))?,
    ])
}

fn chunk_pos([x, _, z]: Pos) -> ChunkPos {
    (x.div_euclid(16), z.div_euclid(16))
}

fn region_pos((x, z): ChunkPos) -> ChunkPos {
    (x.div_euclid(32), z.div_euclid(32))
}

fn region_index((x, z): ChunkPos) -> usize {
    (z.rem_euclid(32) * 32 + x.rem_euclid(32)) as usize
}

struct Region {
    path: PathBuf,
    bytes: Vec<u8>,
}

impl Region {
    fn open(world: &Path, (x, z): ChunkPos) -> Result<Self> {
        let path = world.join("region").join(format!("r.{x}.{z}.mca"));
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![0; 8192],
            Err(error) => return Err(error.into()),
        };
        ensure!(
            bytes.len() >= 8192,
            "{} 的 Anvil 文件头不完整",
            path.display()
        );
        Ok(Self { path, bytes })
    }

    fn sector(&self, index: usize) -> Result<Option<&[u8]>> {
        let start = index * 4;
        let offset = u32::from_be_bytes([
            0,
            self.bytes[start],
            self.bytes[start + 1],
            self.bytes[start + 2],
        ]) as usize;
        let count = usize::from(self.bytes[start + 3]);
        if offset == 0 && count == 0 {
            return Ok(None);
        }
        ensure!(offset >= 2 && count > 0, "区块的 Anvil 扇区索引无效");
        Ok(Some(
            self.bytes
                .get(offset * 4096..(offset + count) * 4096)
                .context("区块的 Anvil 扇区不完整")?,
        ))
    }

    fn read_chunk(&self, pos: ChunkPos) -> Result<Option<Nbt>> {
        let Some(sector) = self.sector(region_index(pos))? else {
            return Ok(None);
        };
        let length = u32::from_be_bytes(sector[..4].try_into()?) as usize;
        ensure!(
            length > 0 && length <= sector.len() - 4,
            "区块的 Anvil 数据长度无效"
        );
        let compression = sector[4];
        let external;
        let compressed = if compression & 128 != 0 {
            external = fs::read(
                self.path
                    .with_file_name(format!("c.{}.{}.mcc", pos.0, pos.1)),
            )?;
            external.as_slice()
        } else {
            &sector[5..4 + length]
        };
        let mut raw = Vec::new();
        let reader = Cursor::new(compressed);
        match compression & 127 {
            1 => {
                GzDecoder::new(reader).read_to_end(&mut raw)?;
            }
            2 => {
                ZlibDecoder::new(reader).read_to_end(&mut raw)?;
            }
            3 => raw.extend(compressed),
            other => bail!("不支持区块压缩格式 {other}"),
        }
        let chunk: Nbt = fastnbt::from_bytes(&raw).context("无法解析区块 NBT")?;
        Ok(Some(chunk))
    }

    fn write(&self, changes: BTreeMap<usize, Nbt>) -> Result<()> {
        let mut output = vec![0; 8192];
        output[4096..8192].copy_from_slice(&self.bytes[4096..8192]);
        let timestamp = ((now() / 1000) as u32).to_be_bytes();
        for index in 0..1024 {
            let owned;
            let data = if let Some(chunk) = changes.get(&index) {
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(&fastnbt::to_bytes(chunk)?)?;
                let bytes = encoder.finish()?;
                let mut entry = ((bytes.len() + 1) as u32).to_be_bytes().to_vec();
                entry.push(2);
                entry.extend(bytes);
                output[4096 + index * 4..4100 + index * 4].copy_from_slice(&timestamp);
                owned = entry;
                owned.as_slice()
            } else if let Some(data) = self.sector(index)? {
                data
            } else {
                continue;
            };
            let offset = output.len() / 4096;
            let count = data.len().div_ceil(4096);
            ensure!(
                offset < 1 << 24 && count <= 255,
                "区块超过 Anvil 文件大小限制"
            );
            let bytes = (offset as u32).to_be_bytes();
            output[index * 4..index * 4 + 4].copy_from_slice(&[
                bytes[1],
                bytes[2],
                bytes[3],
                count as u8,
            ]);
            output.extend_from_slice(data);
            output.resize((offset + count) * 4096, 0);
        }
        atomic_write(&self.path, &output)
    }
}

fn new_section(y: i32, biome: &str) -> Nbt {
    HashMap::from([
        ("Y".into(), Value::Byte(y as i8)),
        ("biomes".into(), from_json(json!({"palette": [biome]}))),
    ])
}

fn new_chunk((x, z): ChunkPos, flat: &Flat) -> Result<Nbt> {
    let Value::Compound(mut chunk) = from_json(json!({
        "DataVersion": DATA_VERSION, "xPos": x, "yPos": MIN_Y / 16, "zPos": z, "Status": "minecraft:full",
        "block_entities": [], "block_ticks": [], "fluid_ticks": [], "structures": {"starts": {}, "References": {}}
    })) else {
        unreachable!()
    };
    let mut sections = Vec::new();
    for y in MIN_Y.div_euclid(16)..=MAX_Y.div_euclid(16) {
        let mut section = new_section(y, &flat.biome);
        let mut layers = Vec::new();
        for local_y in 0..16 {
            let level = y * 16 + local_y;
            let block = flat.block(level);
            if is_air(block) {
                continue;
            }
            for local_z in 0..16 {
                for local_x in 0..16 {
                    layers.push(([local_x, level, local_z], block.to_owned()));
                }
            }
        }
        if !layers.is_empty() {
            Section::update(&mut section, y, &layers)?;
        }
        sections.push(Value::Compound(section));
    }
    chunk.extend([
        ("sections".into(), Value::List(sections)),
        ("LastUpdate".into(), Value::Long(0)),
        ("InhabitedTime".into(), Value::Long(0)),
    ]);
    Ok(chunk)
}

pub fn is_air(block: &str) -> bool {
    matches!(block, AIR | "minecraft:cave_air" | "minecraft:void_air")
}

pub struct World {
    path: PathBuf,
    loaded: HashMap<ChunkPos, Chunk>,
    loaded_center: ChunkPos,
    flat: Option<Flat>,
    pub focus: Pos,
    pub bounds: [i32; 4],
    pub height: [i32; 2],
    pub edits: HashMap<Pos, String>,
    pub revision: u64,
    edit_history: Option<Vec<(Pos, BlockEditState, BlockEditState)>>,
    entity_edits: HashMap<Pos, Option<Vec<u8>>>,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
pub(crate) struct BlockEditState {
    block: String,
    entity: Option<Vec<u8>>,
}

impl World {
    /// Build an independent world window around a world X/Z column for a
    /// preview. It shares the project's unsaved block edits but never changes
    /// this World's loaded area or camera window.
    pub fn view_at(&self, x: i32, z: i32) -> Result<Self> {
        let mut view = Self::open(&self.path)?;
        view.load_area(x, z)?;
        view.edits = self.edits.clone();
        view.entity_edits = self.entity_edits.clone();
        view.revision = self.revision;
        Ok(view)
    }

    /// Read the highest non-air block of every column in a chunk rectangle
    /// without changing the currently loaded map window. Unsaved edits win.
    pub fn snapshot_top_blocks(&self, min: [i32; 2], max: [i32; 2]) -> Result<Vec<String>> {
        ensure!(min[0] <= max[0] && min[1] <= max[1], "区块范围无效");
        ensure!(
            (max[0] - min[0] + 1) as i64 * (max[1] - min[1] + 1) as i64 <= 4096,
            "一次最多读取 4096 个区块"
        );
        let width = (max[0] - min[0] + 1) as usize * 16;
        let height = (max[1] - min[1] + 1) as usize * 16;
        let mut cells = vec![AIR.to_owned(); width * height];
        let top = if self.flat.is_some() {
            self.height[1]
        } else {
            MAX_Y
        };
        let bottom = if self.flat.is_some() {
            self.height[0]
        } else {
            MIN_Y
        };
        for cx in min[0]..=max[0] {
            for cz in min[1]..=max[1] {
                let disk = if self.flat.is_none() && !self.loaded.contains_key(&(cx, cz)) {
                    let chunk = Region::open(&self.path, region_pos((cx, cz)))?
                        .read_chunk((cx, cz))?
                        .map(|raw| Chunk::read(&raw))
                        .transpose()?;
                    chunk
                } else {
                    None
                };
                let loaded = self.loaded.get(&(cx, cz)).or(disk.as_ref());
                for bx in 0..16 {
                    for bz in 0..16 {
                        let x = cx * 16 + bx;
                        let z = cz * 16 + bz;
                        let mut found = None;
                        for y in (bottom..=top).rev() {
                            let pos = [x, y, z];
                            if let Some(edit) = self.edits.get(&pos) {
                                if !is_air(edit) {
                                    found = Some(edit.clone());
                                    break;
                                }
                                continue;
                            }
                            let block = if let Some(chunk) = loaded {
                                chunk.block(pos)
                            } else if let Some(flat) = &self.flat {
                                flat.block(y)
                            } else {
                                AIR
                            };
                            if !is_air(block) {
                                found = Some(block.to_owned());
                                break;
                            }
                        }
                        if let Some(block) = found {
                            let ix = (x - min[0] * 16) as usize;
                            let iz = (z - min[1] * 16) as usize;
                            cells[iz * width + ix] = block;
                        }
                    }
                }
            }
        }
        Ok(cells)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let level = read_level(path)?;
        let data = level_data(&level)?;
        let focus = [
            get_int(data.get("SpawnX")).unwrap_or(0),
            get_int(data.get("SpawnY"))
                .unwrap_or(64)
                .clamp(MIN_Y, MAX_Y),
            get_int(data.get("SpawnZ")).unwrap_or(0),
        ];
        let mut world = Self {
            path: path.to_path_buf(),
            loaded: HashMap::new(),
            loaded_center: (0, 0),
            flat: Flat::from_level(data),
            focus,
            bounds: [0; 4],
            height: [MIN_Y, MAX_Y],
            edits: HashMap::new(),
            revision: 0,
            edit_history: None,
            entity_edits: HashMap::new(),
        };
        world.load_area(focus[0], focus[2])?;
        Ok(world)
    }

    pub fn load_area(&mut self, x: i32, z: i32) -> Result<()> {
        let (cx, cz) = chunk_pos([x, 0, z]);
        let radius = if self.flat.is_some() {
            FLAT_PREVIEW_RADIUS / 16 + 1
        } else {
            1
        };
        let bounds = [
            (cx - radius) * 16,
            (cx + radius) * 16 + 15,
            (cz - radius) * 16,
            (cz + radius) * 16 + 15,
        ];
        let mut regions = HashMap::new();
        let mut loaded = HashMap::new();
        let mut min_y = MAX_Y;
        let mut max_y = MIN_Y;
        if let Some(flat) = &self.flat {
            min_y = MIN_Y;
            max_y = MIN_Y + (flat.layers.len() as i32).saturating_sub(1);
        }
        for x in cx - radius..=cx + radius {
            for z in cz - radius..=cz + radius {
                let key = region_pos((x, z));
                let region = match regions.entry(key) {
                    std::collections::hash_map::Entry::Occupied(region) => region.into_mut(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(Region::open(&self.path, key)?)
                    }
                };
                if let Some(raw) = region.read_chunk((x, z))? {
                    let chunk = Chunk::read(&raw)?;
                    for (&section_y, section) in &chunk.sections {
                        if section.names.iter().any(|name| !is_air(name)) {
                            min_y = min_y.min(section_y * 16);
                            max_y = max_y.max(section_y * 16 + 15);
                        }
                    }
                    loaded.insert((x, z), chunk);
                }
            }
        }
        for &[x, y, z] in self.edits.keys() {
            if x >= bounds[0] && x <= bounds[1] && z >= bounds[2] && z <= bounds[3] {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
        self.bounds = bounds;
        self.height = [min_y.clamp(MIN_Y, MAX_Y), max_y.clamp(MIN_Y, MAX_Y)];
        self.loaded = loaded;
        self.loaded_center = (cx, cz);
        // 超平坦世界按需生成，但已保存的区块仍要读进来，才能看到之前的修改。
        self.apply_flat_bounds();
        self.revision += 1;
        Ok(())
    }

    /// 超平坦世界可以编辑到世界边界内的任意位置，地形按需生成。
    fn apply_flat_bounds(&mut self) {
        if self.flat.is_none() {
            return;
        }
        const ENDLESS: i32 = 29_999_984;
        self.bounds = [-ENDLESS, ENDLESS, -ENDLESS, ENDLESS];
    }

    pub fn in_area(&self, [x, y, z]: Pos) -> bool {
        (self.bounds[0]..=self.bounds[1]).contains(&x)
            && (self.bounds[2]..=self.bounds[3]).contains(&z)
            && (MIN_Y..=MAX_Y).contains(&y)
    }

    /// 超平坦世界按需生成，可以编辑到世界边界内的任意位置。
    pub fn is_flat(&self) -> bool {
        self.flat.is_some()
    }

    pub fn block(&self, pos: Pos) -> &str {
        if !self.in_area(pos) {
            return AIR;
        }
        if let Some(block) = self.edits.get(&pos) {
            return block;
        }
        if let Some(chunk) = self.loaded.get(&chunk_pos(pos)) {
            return chunk.block(pos);
        }
        self.flat
            .as_ref()
            .map(|flat| flat.block(pos[1]))
            .unwrap_or(AIR)
    }

    pub fn sign_lines(&self, pos: Pos) -> Result<[String; 4]> {
        let mut lines = [const { String::new() }; 4];
        if let Some(entity) = self.entity_edits.get(&pos) {
            if let Some(bytes) = entity {
                let tag: Nbt = fastnbt::from_bytes(bytes)?;
                read_sign_lines(&tag, &mut lines);
            }
            return Ok(lines);
        }
        if self.edits.contains_key(&pos) {
            return Ok(lines);
        }
        let chunk = chunk_pos(pos);
        let Some(raw) = Region::open(&self.path, region_pos(chunk))?.read_chunk(chunk)? else {
            return Ok(lines);
        };
        let Some(Value::List(entities)) = raw.get("block_entities") else {
            return Ok(lines);
        };
        if let Some(sign) = entities
            .iter()
            .filter_map(|tag| get_compound(Some(tag)))
            .find(|tag| tag_position(tag) == Some(pos))
        {
            read_sign_lines(sign, &mut lines);
        }
        Ok(lines)
    }

    pub(crate) fn block_owned(&self, pos: Pos) -> Result<String> {
        if let Some(block) = self.edits.get(&pos) {
            return Ok(block.clone());
        }
        let chunk = chunk_pos(pos);
        if let Some(chunk) = self.loaded.get(&chunk) {
            return Ok(chunk.block(pos).into());
        }
        if let Some(raw) = Region::open(&self.path, region_pos(chunk))?.read_chunk(chunk)? {
            return Ok(Chunk::read(&raw)?.block(pos).into());
        }
        Ok(self
            .flat
            .as_ref()
            .map_or(AIR, |flat| flat.block(pos[1]))
            .into())
    }

    pub fn set(&mut self, pos: Pos, block: &str) -> bool {
        if !self.in_area(pos) || self.block(pos) == block {
            return false;
        }
        if self.flat.is_none() && !self.loaded.contains_key(&chunk_pos(pos)) {
            return false;
        }
        let previous = self.block(pos);
        let replaced = block_name(previous) != block_name(block);
        if self.edit_history.is_some() {
            let entity = self.entity_edits.get(&pos).cloned().unwrap_or_else(|| {
                self.loaded
                    .get(&chunk_pos(pos))
                    .and_then(|chunk| chunk.block_entities.get(&pos))
                    .and_then(|tag| fastnbt::to_bytes(tag).ok())
            });
            let before = BlockEditState {
                block: previous.to_owned(),
                entity: entity.clone(),
            };
            let after = BlockEditState {
                block: block.to_owned(),
                entity: entity.filter(|_| !replaced),
            };
            self.edit_history
                .as_mut()
                .unwrap()
                .push((pos, before, after));
        }
        if replaced
            && (self.entity_edits.contains_key(&pos)
                || self
                    .loaded
                    .get(&chunk_pos(pos))
                    .is_some_and(|chunk| chunk.block_entities.contains_key(&pos)))
        {
            self.entity_edits.insert(pos, None);
        }
        self.set_edit(pos, block);
        true
    }

    pub(crate) fn record_edits(&mut self) {
        self.edit_history = Some(Vec::new());
    }

    pub(crate) fn finish_edits(&mut self) -> Vec<(Pos, BlockEditState, BlockEditState)> {
        self.edit_history.take().unwrap_or_default()
    }

    pub(crate) fn apply_edit(&mut self, pos: Pos, state: &BlockEditState) {
        self.set_edit(pos, &state.block);
        self.entity_edits.insert(pos, state.entity.clone());
    }

    fn set_edit(&mut self, pos: Pos, block: &str) {
        self.edits.insert(pos, block.into());
        self.height[0] = self.height[0].min(pos[1]);
        self.height[1] = self.height[1].max(pos[1]);
        self.revision += 1;
    }

    pub fn save(&mut self) -> Result<()> {
        let mut regions = BTreeMap::<ChunkPos, BTreeMap<ChunkPos, Edits>>::new();
        for (&pos, value) in &self.edits {
            let chunk = chunk_pos(pos);
            regions
                .entry(region_pos(chunk))
                .or_default()
                .entry(chunk)
                .or_default()
                .push((pos, value.clone()));
        }
        for (region_pos, chunks) in regions {
            let region = Region::open(&self.path, region_pos)?;
            let mut updates = BTreeMap::new();
            for (pos, edits) in chunks {
                let mut raw = match region.read_chunk(pos)? {
                    Some(raw) => raw,
                    None => new_chunk(
                        pos,
                        self.flat.as_ref().context("常规世界须在已有区块内编辑")?,
                    )?,
                };
                // A state-only edit (such as a chest's facing) keeps its stored contents.
                let mut replaced = HashSet::new();
                if raw
                    .get("block_entities")
                    .is_some_and(|value| matches!(value, Value::List(values) if !values.is_empty()))
                {
                    let before = Chunk::read(&raw)?;
                    for (position, state) in &edits {
                        if block_name(before.block(*position)) != block_name(state) {
                            replaced.insert(*position);
                        }
                    }
                }
                let sections = raw
                    .entry("sections".into())
                    .or_insert_with(|| Value::List(Vec::new()));
                let Value::List(sections) = sections else {
                    bail!("区块的 sections 标签无效");
                };
                let mut groups = BTreeMap::<i32, Edits>::new();
                for edit in &edits {
                    groups
                        .entry(edit.0[1].div_euclid(16))
                        .or_default()
                        .push(edit.clone());
                }
                for (y, group) in groups {
                    let section_index = sections
                        .iter()
                        .position(|section| {
                            get_compound(Some(section)).and_then(|nbt| get_int(nbt.get("Y")))
                                == Some(y)
                        })
                        .unwrap_or_else(|| {
                            let biome = self
                                .flat
                                .as_ref()
                                .map(|flat| flat.biome.as_str())
                                .unwrap_or("minecraft:plains");
                            sections.push(Value::Compound(new_section(y, biome)));
                            sections.len() - 1
                        });
                    let Value::Compound(section) = &mut sections[section_index] else {
                        unreachable!()
                    };
                    Section::update(section, y, &group)?;
                }
                for key in ["block_entities", "block_ticks", "fluid_ticks"] {
                    if let Some(Value::List(entries)) = raw.get_mut(key) {
                        entries.retain(|entry| {
                            let Some(entry) = get_compound(Some(entry)) else {
                                return true;
                            };
                            !edits.iter().any(|(pos, _)| {
                                if key == "block_entities"
                                    && !replaced.contains(pos)
                                    && !self.entity_edits.contains_key(pos)
                                {
                                    return false;
                                }
                                tag_position(entry) == Some(*pos)
                            })
                        });
                    }
                }
                for (position, _) in &edits {
                    if let Some(Some(bytes)) = self.entity_edits.get(position) {
                        let entry = Value::Compound(fastnbt::from_bytes(bytes)?);
                        let values = raw
                            .entry("block_entities".into())
                            .or_insert_with(|| Value::List(Vec::new()));
                        if let Value::List(entries) = values {
                            entries.push(entry);
                        }
                    }
                }
                raw.remove("Heightmaps");
                raw.remove("isLightOn");
                updates.insert(region_index(pos), raw);
            }
            region.write(updates)?;
        }
        if !self.edits.is_empty() {
            let (cx, cz) = self.loaded_center;
            self.load_area(cx * 16, cz * 16)?;
            self.edits.clear();
            self.entity_edits.clear();
        }
        Ok(())
    }
}

fn read_sign_lines(sign: &Nbt, lines: &mut [String; 4]) {
    for (index, line) in lines.iter_mut().enumerate() {
        if let Some(raw) = get_string(sign.get(&format!("Text{}", index + 1))) {
            match serde_json::from_str::<Json>(raw) {
                Ok(value) => append_sign_text(&value, line),
                Err(_) => line.push_str(raw),
            }
        }
    }
}

fn append_sign_text(value: &Json, output: &mut String) {
    match value {
        Json::String(text) => output.push_str(text),
        Json::Array(parts) => {
            for part in parts {
                append_sign_text(part, output);
            }
        }
        Json::Object(fields) => {
            if let Some(text) = fields.get("text").and_then(Json::as_str) {
                output.push_str(text);
            }
            if let Some(extra) = fields.get("extra") {
                append_sign_text(extra, output);
            }
        }
        _ => {}
    }
}
