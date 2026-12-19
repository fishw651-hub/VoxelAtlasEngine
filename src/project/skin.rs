//! 玩家皮肤：读取、Steve / Alex 预设与 1.19.4 体素模型生成。
//!
//! 皮肤固定为 64 × 64 像素。生成的人形模型以 1/16 方块为单位，
//! 脚底位于 y = 0，头顶位于 y = 32，正好两个方块高。

use super::HumanoidPart;
use anyhow::{bail, ensure, Result};
use glam::Vec3;
use image::{Rgba, RgbaImage};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
};

pub const PIXELS: usize = 64 * 64;
pub const SIZE: u32 = 64;

/// 读取 PNG 皮肤。64 × 32 的旧格式会按最近邻放大到 64 × 64。
pub fn pixels_from_png(bytes: &[u8]) -> Result<Vec<[u8; 4]>> {
    let image = image::load_from_memory(bytes)?.to_rgba8();
    if image.width() != SIZE || image.height() != SIZE {
        let image = if image.width() == 64 && image.height() == 32 {
            let mut canvas = RgbaImage::from_pixel(SIZE, SIZE, Rgba([0, 0, 0, 0]));
            image::imageops::overlay(&mut canvas, &image, 0, 16);
            canvas
        } else {
            image::imageops::resize(&image, SIZE, SIZE, image::imageops::FilterType::Nearest)
        };
        return Ok(image.pixels().map(|pixel| pixel.0).collect());
    }
    Ok(image.pixels().map(|pixel| pixel.0).collect())
}

pub fn png(pixels: &[[u8; 4]]) -> Result<Vec<u8>> {
    ensure!(pixels.len() == PIXELS, "皮肤必须是 64 × 64 像素");
    let bytes = pixels.iter().flatten().copied().collect();
    let image = RgbaImage::from_raw(SIZE, SIZE, bytes).expect("尺寸已验证");
    let mut output = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut output, image::ImageFormat::Png)?;
    Ok(output.into_inner())
}

/// 从客户端 JAR 里取原版默认皮肤。
pub fn from_jar<R: Read + Seek>(jar: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<[u8; 4]>> {
    let candidates: Vec<&[&str]> = vec![
        &[
            "assets/minecraft/textures/entity/steve.png",
            "assets/minecraft/textures/entity/player/wide/steve.png",
            "assets/minecraft/textures/entity/player/steve.png",
        ],
        &[
            "assets/minecraft/textures/entity/alex.png",
            "assets/minecraft/textures/entity/player/slim/alex.png",
            "assets/minecraft/textures/entity/player/alex.png",
        ],
    ];
    let list: &[&str] = match name {
        "steve" => candidates[0],
        "alex" => candidates[1],
        _ => return None,
    };
    for candidate in list {
        let Ok(mut file) = jar.by_name(candidate) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        if let Ok(pixels) = pixels_from_png(&bytes) {
            return Some(pixels);
        }
    }
    None
}

pub fn from_path(path: &Path, name: &str) -> Option<Vec<[u8; 4]>> {
    let mut jar = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    from_jar(&mut jar, name)
}

pub fn preset_slim(name: &str) -> bool {
    name.eq_ignore_ascii_case("alex")
}

/// Steve / Alex 预设皮肤。缺少客户端 JAR 时按原版配色绘制。
pub fn preset_skin(name: &str) -> Option<Vec<[u8; 4]>> {
    let name = name.to_ascii_lowercase();
    if name != "steve" && name != "alex" {
        return None;
    }
    Some(paint(&name))
}

struct Palette {
    skin: [u8; 4],
    hair: [u8; 4],
    eye: [u8; 4],
    iris: [u8; 4],
    mouth: [u8; 4],
    shirt: [u8; 4],
    sleeve: [u8; 4],
    pants: [u8; 4],
    shoe: [u8; 4],
}

fn paint(name: &str) -> Vec<[u8; 4]> {
    let palette = if name == "alex" {
        Palette {
            skin: [246, 197, 156, 255],
            hair: [196, 118, 48, 255],
            eye: [250, 250, 250, 255],
            iris: [96, 168, 92, 255],
            mouth: [166, 108, 78, 255],
            shirt: [88, 158, 82, 255],
            sleeve: [70, 132, 66, 255],
            pants: [112, 82, 52, 255],
            shoe: [70, 60, 52, 255],
        }
    } else {
        Palette {
            skin: [198, 146, 112, 255],
            hair: [54, 40, 30, 255],
            eye: [250, 250, 250, 255],
            iris: [86, 102, 176, 255],
            mouth: [140, 92, 66, 255],
            shirt: [0, 152, 152, 255],
            sleeve: [0, 122, 122, 255],
            pants: [62, 62, 172, 255],
            shoe: [58, 58, 58, 255],
        }
    };
    let mut image = RgbaImage::from_pixel(SIZE, SIZE, Rgba([0, 0, 0, 0]));
    let mut fill = |x: u32, y: u32, w: u32, h: u32, color: [u8; 4]| {
        for py in y..y + h {
            for px in x..x + w {
                image.put_pixel(px, py, Rgba(color));
            }
        }
    };
    // 头部：先铺肤色，再在头顶、后脑和两侧上层覆盖头发。
    let skin = palette.skin;
    fill(0, 0, 32, 16, skin);
    fill(8, 0, 8, 8, palette.hair);
    fill(24, 8, 8, 8, palette.hair);
    fill(0, 8, 8, 5, palette.hair);
    fill(16, 8, 8, 5, palette.hair);
    fill(8, 8, 8, 2, palette.hair);
    // 脸部：眼睛与嘴。
    fill(9, 12, 2, 2, palette.eye);
    fill(13, 12, 2, 2, palette.eye);
    fill(10, 13, 1, 1, palette.iris);
    fill(14, 13, 1, 1, palette.iris);
    fill(10, 15, 4, 1, palette.mouth);
    // 身体。
    fill(16, 16, 24, 16, palette.shirt);
    fill(20, 31, 8, 1, palette.pants);
    // 手臂：袖子到底部留出手。
    fill(40, 16, 16, 16, palette.sleeve);
    for strip in [[40, 20, 4], [44, 20, 4], [48, 20, 4], [52, 20, 4]] {
        fill(strip[0], 29, strip[2] as u32, 3, skin);
    }
    fill(32, 48, 16, 16, palette.sleeve);
    for strip in [[32, 52, 4], [36, 52, 4], [40, 52, 4], [44, 52, 4]] {
        fill(strip[0], 61, strip[2] as u32, 3, skin);
    }
    // 腿：裤子加鞋子。
    fill(0, 16, 16, 16, palette.pants);
    fill(16, 48, 16, 16, palette.pants);
    for strip in [[0, 20, 4], [4, 20, 4], [8, 20, 4], [12, 20, 4]] {
        fill(strip[0], 30, strip[2] as u32, 2, palette.shoe);
    }
    for strip in [[16, 52, 4], [20, 52, 4], [24, 52, 4], [28, 52, 4]] {
        fill(strip[0], 62, strip[2] as u32, 2, palette.shoe);
    }
    image.pixels().map(|pixel| pixel.0).collect()
}

/// 一个盒子的六面 UV，按 1.19.4 皮肤展开布局给出。
#[derive(Clone, Copy)]
pub(crate) struct Uv {
    pub(crate) right: [f32; 4],
    pub(crate) front: [f32; 4],
    pub(crate) left: [f32; 4],
    pub(crate) back: [f32; 4],
    pub(crate) top: [f32; 4],
    pub(crate) bottom: [f32; 4],
}

/// 按 (u0, v0) 起点和盒子尺寸推算出六面 UV。
fn strip(u0: f32, v0: f32, width: f32, height: f32, depth: f32) -> Uv {
    Uv {
        right: [u0, v0, u0 + depth, v0 + height],
        front: [u0 + depth, v0, u0 + depth + width, v0 + height],
        left: [u0 + depth + width, v0, u0 + 2. * depth + width, v0 + height],
        back: [
            u0 + 2. * depth + width,
            v0,
            u0 + 2. * depth + 2. * width,
            v0 + height,
        ],
        top: [u0 + depth, v0 - depth, u0 + depth + width, v0],
        bottom: [u0 + depth + width, v0 - depth, u0 + 2. * depth + width, v0],
    }
}

pub(crate) struct Cube {
    pub(crate) from: [f32; 3],
    pub(crate) to: [f32; 3],
    pub(crate) uv: Uv,
    pub(crate) top_face: bool,
}

fn cube(from: [f32; 3], to: [f32; 3], uv: Uv) -> Cube {
    Cube {
        from,
        to,
        uv,
        top_face: true,
    }
}

pub(crate) fn elements(slim: bool) -> Vec<Cube> {
    let mut list = vec![
        // 头部。
        cube([-4., 24., -4.], [4., 32., 4.], strip(0., 8., 8., 8., 8.)),
        // 身体。
        cube([-4., 12., -2.], [4., 24., 2.], strip(16., 20., 8., 12., 4.)),
        // 右腿、左腿。
        cube([-4., 0., -2.], [0., 12., 2.], strip(0., 20., 4., 12., 4.)),
        cube([0., 0., -2.], [4., 12., 2.], strip(16., 52., 4., 12., 4.)),
    ];
    if slim {
        list.push(cube(
            [-7., 12., -2.],
            [-4., 24., 2.],
            strip(40., 20., 3., 12., 4.),
        ));
        list.push(cube(
            [4., 12., -2.],
            [7., 24., 2.],
            strip(32., 52., 3., 12., 4.),
        ));
    } else {
        list.push(cube(
            [-8., 12., -2.],
            [-4., 24., 2.],
            strip(40., 20., 4., 12., 4.),
        ));
        list.push(cube(
            [4., 12., -2.],
            [8., 24., 2.],
            strip(32., 52., 4., 12., 4.),
        ));
    }
    // 帽子 / 外层的头部覆盖层，只画四个侧面，避免与头部的顶面共面闪烁。
    let mut hat = cube(
        [-4.5, 23.5, -4.5],
        [4.5, 32., 4.5],
        strip(32., 8., 8., 8., 8.),
    );
    hat.top_face = false;
    list.push(hat);
    list
}

pub(crate) fn part_elements(slim: bool, part: HumanoidPart) -> impl Iterator<Item = Cube> {
    let pivot = part.pivot();
    elements(slim)
        .into_iter()
        .enumerate()
        .filter_map(move |(index, mut cube)| {
            let owner = [
                HumanoidPart::Head,
                HumanoidPart::Body,
                HumanoidPart::RightLeg,
                HumanoidPart::LeftLeg,
                HumanoidPart::RightArm,
                HumanoidPart::LeftArm,
                HumanoidPart::Head,
            ][index];
            if owner != part {
                return None;
            }
            cube.from = (Vec3::from_array(cube.from) - pivot).to_array();
            cube.to = (Vec3::from_array(cube.to) - pivot).to_array();
            Some(cube)
        })
}

/// 生成 1.19.4 方块模型，`texture` 是皮肤贴图的资源位置。
pub fn model(pixels: &[[u8; 4]], slim: bool, texture: &str) -> Result<Value> {
    ensure!(pixels.len() == PIXELS, "皮肤必须是 64 × 64 像素");
    ensure!(
        crate::project::valid_identifier(texture),
        "皮肤贴图 ID 无效：{texture}"
    );
    Ok(item_model(elements(slim), texture))
}

pub(super) fn part_model(slim: bool, texture: &str, part: HumanoidPart) -> Value {
    item_model(part_elements(slim, part), texture)
}

fn item_model(cubes: impl IntoIterator<Item = Cube>, texture: &str) -> Value {
    // Java item models address each atlas sprite in a 16 × 16 UV space.
    let face =
        |uv: [f32; 4]| json!({"uv": uv.map(|pixel| pixel * 16. / SIZE as f32), "texture": "#skin"});
    let center = |[x, y, z]: [f32; 3]| [x + 8., y, z + 8.];
    let mut elements = Vec::new();
    for cube in cubes {
        let mut faces = serde_json::Map::new();
        faces.insert("north".into(), face(cube.uv.front));
        faces.insert("east".into(), face(cube.uv.left));
        faces.insert("south".into(), face(cube.uv.back));
        faces.insert("west".into(), face(cube.uv.right));
        faces.insert("down".into(), face(cube.uv.bottom));
        if cube.top_face {
            faces.insert("up".into(), face(cube.uv.top));
        }
        elements.push(json!({"from": center(cube.from), "to": center(cube.to), "faces": faces}));
    }
    json!({
        "parent": "minecraft:block/block",
        "textures": {"skin": texture, "particle": "#skin"},
        // ItemRenderer subtracts half a block on every axis after applying the fixed transform.
        "display": {"fixed": {"translation": [0, 8, 0], "scale": [1, 1, 1]}},
        "elements": elements,
    })
}

pub fn validate_pixels(pixels: &[[u8; 4]]) -> Result<()> {
    if pixels.len() != PIXELS {
        bail!("皮肤必须是 64 × 64 像素");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_full_size_64_pixel_skins() {
        for name in ["steve", "alex"] {
            let pixels = preset_skin(name).unwrap();
            assert_eq!(pixels.len(), PIXELS);
            assert_eq!(pixels[20 * 64 + 20][3], 255, "身体区域必须不透明");
            assert_eq!(pixels[63 * 64 + 63], [0, 0, 0, 0], "皮肤外区域保持透明");
        }
    }

    #[test]
    fn item_model_anchors_the_skin_and_normalizes_pixel_coordinates() {
        let pixels = preset_skin("steve").unwrap();
        let model = model(&pixels, false, "voxel_atlas:item/skins/test").unwrap();
        assert_eq!(model["display"]["fixed"]["scale"], json!([1, 1, 1]));
        assert_eq!(model["display"]["fixed"]["translation"], json!([0, 8, 0]));
        let elements = model["elements"].as_array().unwrap();
        assert_eq!(elements.len(), 7);
        assert_eq!(elements[0]["from"], json!([4., 24., 4.]));
        assert_eq!(elements[0]["faces"]["north"]["uv"], json!([2., 2., 4., 4.]));
        assert_eq!(
            elements[3]["faces"]["north"]["uv"],
            json!([5., 13., 6., 16.])
        );
        for element in elements {
            for (index, key) in ["from", "to"].into_iter().enumerate() {
                for value in element[key].as_array().unwrap() {
                    let value = value.as_f64().unwrap();
                    assert!((-16.0..=32.0).contains(&value), "{key} {index} 越界");
                }
            }
            let faces = element["faces"].as_object().unwrap();
            assert!(faces.contains_key("north"));
            for face in faces.values() {
                for value in face["uv"].as_array().unwrap() {
                    let value = value.as_f64().unwrap();
                    assert!((0.0..=16.0).contains(&value), "UV 超出原版纹理坐标范围");
                }
            }
        }
    }

    #[test]
    fn png_round_trip_keeps_pixels() {
        let pixels = preset_skin("alex").unwrap();
        let bytes = png(&pixels).unwrap();
        assert_eq!(pixels_from_png(&bytes).unwrap(), pixels);
    }
}
