use anyhow::{ensure, Context, Result};
use fastnbt::{ByteArray, Value};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use image::{imageops::FilterType, ImageReader};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    path::Path,
};
use uuid::Uuid;

use crate::minecraft::{atomic_write, Pos, DATA_VERSION};

pub const SIZE: usize = 128;
const INDEX: &str = "voxel_atlas_map_art.json";
const COUNTS: &str = "idcounts.dat";
type Nbt = HashMap<String, Value>;

const BASE_COLORS: [u32; 62] = [
    0x000000, 0x7fb238, 0xf7e9a3, 0xc7c7c7, 0xff0000, 0xa0a0ff, 0xa7a7a7, 0x007c00, 0xffffff,
    0xa4a8b8, 0x976d4d, 0x707070, 0x4040ff, 0x8f7748, 0xfffcf5, 0xd87f33, 0xb24cd8, 0x6699d8,
    0xe5e533, 0x7fcc19, 0xf27fa5, 0x4c4c4c, 0x999999, 0x4c7f99, 0x7f3fb2, 0x334cb2, 0x664c33,
    0x667f33, 0x993333, 0x191919, 0xfaee4d, 0x5cdbd5, 0x4a80ff, 0x00d93a, 0x815631, 0x700200,
    0xd1b1a1, 0x9f5224, 0x95576c, 0x706c8a, 0xba8524, 0x677535, 0xa04d4e, 0x392923, 0x876b62,
    0x575c5c, 0x7a4958, 0x4c3e5c, 0x4c3223, 0x4c522a, 0x8e3c2e, 0x251610, 0xbd3031, 0x943f61,
    0x5c191d, 0x167e86, 0x3a8e8c, 0x562c3e, 0x14b485, 0x646464, 0xd8af93, 0x7fa796,
];

pub fn rgb(index: u8) -> [u8; 4] {
    let base = usize::from(index / 4);
    if base == 0 || base >= BASE_COLORS.len() {
        return [0; 4];
    }
    let shade = [180, 220, 255, 135][usize::from(index % 4)];
    let color = BASE_COLORS[base];
    let channel = |shift: u32| (((color >> shift) & 255) * shade / 255) as u8;
    [channel(16), channel(8), channel(0), 255]
}

pub fn load(path: &Path) -> Result<Vec<u8>> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let image = reader
        .decode()?
        .resize(SIZE as u32, SIZE as u32, FilterType::Lanczos3)
        .to_rgba8();
    let left = (SIZE - image.width() as usize) / 2;
    let top = (SIZE - image.height() as usize) / 2;
    let palette: Vec<_> = (4..(BASE_COLORS.len() * 4) as u8)
        .map(|index| (index, rgb(index)))
        .collect();
    let mut colors = vec![0; SIZE * SIZE];
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] < 128 {
            continue;
        }
        let &(index, _) = palette
            .iter()
            .min_by_key(|(_, color)| {
                (0..3)
                    .map(|channel| {
                        let delta = i32::from(pixel[channel]) - i32::from(color[channel]);
                        delta * delta
                    })
                    .sum::<i32>()
            })
            .unwrap();
        colors[(top + y as usize) * SIZE + left + x as usize] = index;
    }
    Ok(colors)
}

#[derive(Default)]
pub(super) struct MapFiles {
    index: BTreeMap<Uuid, i32>,
    counts: Nbt,
    highest: i32,
    maps: BTreeMap<i32, Nbt>,
}

impl MapFiles {
    pub fn read(path: &Path) -> Result<Self> {
        let index: BTreeMap<Uuid, i32> = match fs::read(path.join(INDEX)) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("地图画索引无效")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error.into()),
        };
        let mut seen = HashSet::new();
        ensure!(
            index.values().all(|id| *id >= 0 && seen.insert(*id)),
            "地图画 ID 无效或重复"
        );
        let counts: Nbt = match File::open(path.join(COUNTS)) {
            Ok(file) => {
                fastnbt::from_reader(GzDecoder::new(file)).context("无法读取地图 ID 计数器")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(error) => return Err(error.into()),
        };
        let mut highest = match counts.get("data") {
            Some(Value::Compound(data)) => match data.get("map") {
                Some(Value::Int(id)) => *id,
                _ => -1,
            },
            _ => -1,
        };
        for id in index.values() {
            highest = highest.max(*id);
        }
        if path.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                if let Some(id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix("map_"))
                    .and_then(|name| name.strip_suffix(".dat"))
                    .and_then(|id| id.parse::<i32>().ok())
                {
                    highest = highest.max(id);
                }
            }
        }
        Ok(Self {
            index,
            counts,
            highest,
            maps: BTreeMap::new(),
        })
    }

    pub fn add(&mut self, key: Uuid, position: Pos, colors: &[u8]) -> Result<i32> {
        ensure!(
            colors.len() == SIZE * SIZE
                && colors
                    .iter()
                    .all(|&color| usize::from(color / 4) < BASE_COLORS.len()),
            "地图画像素数据无效"
        );
        let id = if let Some(id) = self.index.get(&key) {
            *id
        } else {
            self.highest = self
                .highest
                .checked_add(1)
                .context("世界的地图 ID 已用完")?;
            self.index.insert(key, self.highest);
            self.highest
        };
        let data = HashMap::from([
            (
                "dimension".into(),
                Value::String("minecraft:overworld".into()),
            ),
            ("xCenter".into(), Value::Int(position[0])),
            ("zCenter".into(), Value::Int(position[2])),
            ("scale".into(), Value::Byte(0)),
            ("trackingPosition".into(), Value::Byte(0)),
            ("unlimitedTracking".into(), Value::Byte(0)),
            ("locked".into(), Value::Byte(1)),
            (
                "colors".into(),
                Value::ByteArray(ByteArray::new(
                    colors.iter().map(|&color| color as i8).collect(),
                )),
            ),
        ]);
        self.maps.insert(
            id,
            HashMap::from([
                ("DataVersion".into(), Value::Int(DATA_VERSION)),
                ("data".into(), Value::Compound(data)),
            ]),
        );
        Ok(id)
    }

    pub fn write(mut self, path: &Path) -> Result<()> {
        if self.maps.is_empty() {
            return Ok(());
        }
        let data = self
            .counts
            .entry("data".into())
            .or_insert_with(|| Value::Compound(Nbt::new()));
        let Value::Compound(data) = data else {
            anyhow::bail!("世界的地图 ID 计数器无效");
        };
        data.insert("map".into(), Value::Int(self.highest));
        self.counts
            .insert("DataVersion".into(), Value::Int(DATA_VERSION));
        atomic_write(&path.join(COUNTS), &gzip(&self.counts)?)?;
        atomic_write(&path.join(INDEX), &serde_json::to_vec(&self.index)?)?;
        for (id, data) in self.maps {
            atomic_write(&path.join(format!("map_{id}.dat")), &gzip(&data)?)?;
        }
        Ok(())
    }
}

fn gzip(data: &Nbt) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    fastnbt::to_writer(&mut encoder, data)?;
    Ok(encoder.finish()?)
}
