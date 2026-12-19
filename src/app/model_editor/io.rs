use super::*;
use crate::model::FACE_NAMES;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};

pub(super) struct ImportReport {
    path: std::path::PathBuf,
    pub(super) model: ModelConfig,
    warnings: Vec<String>,
    unsupported: Vec<String>,
}

pub(super) fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = stem.trim().trim_matches('.');
    if stem.is_empty() {
        "model".into()
    } else {
        stem.to_owned()
    }
}

fn png_bytes(model: &ModelConfig) -> Result<Vec<u8>, String> {
    if !model.valid_texture() {
        return Err("贴图像素数据无效".into());
    }
    let pixels: Vec<u8> = model.texture.iter().flatten().copied().collect();
    let image = image::RgbaImage::from_raw(model.texture_width, model.texture_height, pixels)
        .ok_or_else(|| "贴图尺寸无效".to_owned())?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(cursor.into_inner())
}

pub(super) fn export_bbmodel(entry: &project::Entry) -> Result<Vec<u8>, String> {
    validate_model(&entry.model, profile_for_kind(entry.kind))
        .into_iter()
        .find(|issue| issue.severity == Severity::Error)
        .map(|issue| Err(format!("模型还不能导出：{}", issue.message)))
        .unwrap_or(Ok(()))?;
    let texture = png_bytes(&entry.model)?;
    let texture_id = Uuid::new_v4().to_string();
    let mut elements = Vec::new();
    for node in &entry.model.nodes {
        let Some(cube) = node.kind.cube() else {
            continue;
        };
        let mut faces = serde_json::Map::new();
        for (index, name) in FACE_NAMES.iter().enumerate() {
            let uv = &cube.uv_faces[index];
            let [u, v, width, height] = uv.rect;
            faces.insert(
                (*name).into(),
                json!({
                    "uv": [u, v, u + width, v + height],
                    "texture": 0,
                    "tint": -1,
                    "cullface": null,
                    "rotation": uv.rotation,
                }),
            );
        }
        elements.push(json!({
            "name": node.name,
            "from": cube.from,
            "to": cube.to,
            "autouv": 0,
            "color": 0,
            "origin": cube.origin,
            "rotation": cube.rotation,
            "faces": faces,
            "uuid": node.id.to_string(),
            "visibility": node.visible,
            "locked": node.locked,
            "export": node.export,
        }));
    }
    fn outliner(model: &ModelConfig, parent: Option<Uuid>) -> Vec<Value> {
        let mut result = Vec::new();
        for node in model.children(parent) {
            if node.kind.cube().is_some() {
                result.push(Value::String(node.id.to_string()));
            } else if let Some(group) = node.kind.group() {
                result.push(json!({
                    "name": node.name,
                    "origin": group.origin,
                    "rotation": group.rotation,
                    "color": 0,
                    "uuid": node.id.to_string(),
                    "visibility": node.visible,
                    "locked": node.locked,
                    "export": node.export,
                    "mirror_uv": false,
                    "children": outliner(model, Some(node.id)),
                }));
            }
        }
        result
    }
    let document = json!({
        "meta": {"format_version": "5.0", "model_format": "free", "box_uv": false},
        "name": entry.name,
        "model_identifier": "voxel_atlas_model",
        "visible_box": [1, 1, 1],
        "resolution": {"width": entry.model.texture_width, "height": entry.model.texture_height},
        "elements": elements,
        "outliner": outliner(&entry.model, None),
        "textures": [{
            "path": "texture.png",
            "name": "texture.png",
            "folder": "",
            "namespace": "",
            "uuid": texture_id,
            "particle": false,
            "visible": true,
            "internal": true,
            "saved": true,
            "source": format!("data:image/png;base64,{}", BASE64.encode(&texture)),
            "width": entry.model.texture_width,
            "height": entry.model.texture_height,
            "uv_width": entry.model.texture_width,
            "uv_height": entry.model.texture_height,
        }],
        "animations": [],
    });
    serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())
}

fn vec3(value: &Value, default: [f32; 3]) -> [f32; 3] {
    value
        .as_array()
        .filter(|items| items.len() == 3)
        .map(|items| {
            [
                items[0].as_f64().unwrap_or(0.0) as f32,
                items[1].as_f64().unwrap_or(0.0) as f32,
                items[2].as_f64().unwrap_or(0.0) as f32,
            ]
        })
        .unwrap_or(default)
}

fn parse_bbmodel(bytes: &[u8], path: &std::path::Path) -> Result<ImportReport, String> {
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("Blockbench 文件超过 64 MiB".into());
    }
    let document: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("不是有效 JSON：{error}"))?;
    let width = document["resolution"]["width"]
        .as_u64()
        .unwrap_or(16)
        .clamp(1, 2048) as u32;
    let height = document["resolution"]["height"]
        .as_u64()
        .unwrap_or(16)
        .clamp(1, 2048) as u32;
    let mut model = ModelConfig {
        enabled: true,
        texture: vec![[0, 0, 0, 0]; (width * height) as usize],
        texture_width: width,
        texture_height: height,
        nodes: Vec::new(),
        legacy_import: None,
    };
    let mut unsupported = Vec::new();
    let mut warnings = Vec::new();
    let textures = document["textures"].as_array().cloned().unwrap_or_default();
    if textures.len() > 1 {
        unsupported.push(format!(
            "只保留第一张贴图；另外 {} 张贴图不会导入。",
            textures.len() - 1
        ));
    }
    if let Some(texture) = textures.first() {
        if let Some(source) = texture["source"].as_str() {
            if let Some((_, encoded)) = source.split_once(',') {
                let png = BASE64
                    .decode(encoded)
                    .map_err(|_| "Blockbench 贴图编码无效".to_owned())?;
                let image = image::load_from_memory(&png)
                    .map_err(|error| format!("无法读取 Blockbench 贴图：{error}"))?;
                let image = image.to_rgba8();
                if image.width() <= 2048 && image.height() <= 2048 {
                    model.texture_width = image.width();
                    model.texture_height = image.height();
                    model.texture = image.pixels().map(|pixel| pixel.0).collect();
                } else {
                    warnings.push("贴图超过 2048 像素，已保留空白图集。".into());
                }
            }
        } else {
            warnings.push("贴图没有内嵌像素数据，已保留空白图集。".into());
        }
    }
    let source_elements = document["elements"].as_array().cloned().unwrap_or_default();
    let mut element_by_id = HashMap::new();
    let mut cube_count = 0usize;
    for source in &source_elements {
        if source["type"].as_str().is_some_and(|kind| kind != "cube")
            || source.get("vertices").is_some()
        {
            unsupported.push(format!(
                "“{}”不是立方体，没有导入。",
                source["name"].as_str().unwrap_or("未命名")
            ));
            continue;
        }
        let Some(from) = source["from"].as_array() else {
            warnings.push("一个元素缺少 from，已跳过。".into());
            continue;
        };
        let Some(to) = source["to"].as_array() else {
            warnings.push("一个元素缺少 to，已跳过。".into());
            continue;
        };
        if cube_count >= MAX_MODEL_CUBES {
            unsupported.push(format!("超过 {MAX_MODEL_CUBES} 个立方体的部分没有导入。"));
            break;
        }
        let id = Uuid::parse_str(source["uuid"].as_str().unwrap_or_default())
            .unwrap_or_else(|_| Uuid::new_v4());
        let mut faces = std::array::from_fn(|_| crate::model::FaceUv {
            rect: [
                0.0,
                0.0,
                model.texture_width as f32,
                model.texture_height as f32,
            ],
            rotation: 0,
        });
        for (index, name) in FACE_NAMES.iter().enumerate() {
            if let Some(values) = source["faces"][name]["uv"].as_array() {
                if values.len() == 4 {
                    let u = values[0].as_f64().unwrap_or(0.0) as f32;
                    let v = values[1].as_f64().unwrap_or(0.0) as f32;
                    let u2 = values[2].as_f64().unwrap_or(u as f64 + 1.0) as f32;
                    let v2 = values[3].as_f64().unwrap_or(v as f64 + 1.0) as f32;
                    faces[index] = crate::model::FaceUv {
                        rect: [u, v, (u2 - u).abs().max(0.0001), (v2 - v).abs().max(0.0001)],
                        rotation: source["faces"][name]["rotation"].as_u64().unwrap_or(0) as u16,
                    };
                    if source["faces"][name]["uv"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|n| n.as_i64().is_some_and(|x| x < 0)))
                    {
                        warnings.push("发现负数 UV，已原样保留，请检查是否在贴图内。".into());
                    }
                }
            }
            if source["faces"][name]["mirror"].as_bool().unwrap_or(false) {
                unsupported.push(format!(
                    "“{}”的镜像 UV 没有导入。",
                    source["name"].as_str().unwrap_or("未命名")
                ));
            }
        }
        let rotation = vec3(&source["rotation"], [0.0; 3]);
        if rotation.iter().filter(|v| v.abs() > 0.001).count() > 1 {
            warnings.push(format!(
                "“{}”有自由多轴旋转，已原样保留但静态导出前需要处理。",
                source["name"].as_str().unwrap_or("未命名")
            ));
        }
        element_by_id.insert(
            id,
            ModelNode {
                id,
                name: source["name"].as_str().unwrap_or("Cube").to_owned(),
                parent: None,
                visible: source["visibility"].as_bool().unwrap_or(true),
                locked: source["locked"].as_bool().unwrap_or(false),
                export: source["export"].as_bool().unwrap_or(true),
                kind: NodeKind::Cube(CubeNode {
                    from: vec3(&source["from"], [0.0, 0.0, 0.0]),
                    to: vec3(&source["to"], [0.0, 0.0, 0.0]),
                    origin: vec3(&source["origin"], [0.0, 0.0, 0.0]),
                    rotation,
                    uv_faces: faces,
                }),
            },
        );
        cube_count += 1;
    }
    let mut seen_groups = HashSet::new();
    fn walk(
        nodes: &Value,
        parent: Option<Uuid>,
        model: &mut ModelConfig,
        elements: &HashMap<Uuid, ModelNode>,
        used: &mut HashSet<Uuid>,
        groups: &mut HashSet<Uuid>,
    ) {
        let Some(items) = nodes.as_array() else {
            return;
        };
        for item in items {
            if let Some(reference) = item.as_str() {
                if let Ok(id) = Uuid::parse_str(reference) {
                    if let Some(mut cube) = elements.get(&id).cloned() {
                        if used.insert(id) {
                            cube.parent = parent;
                            model.nodes.push(cube);
                        }
                    }
                }
            } else if let Ok(id) = Uuid::parse_str(item["uuid"].as_str().unwrap_or_default()) {
                if !groups.insert(id) || model.nodes.iter().any(|node| node.id == id) {
                    continue;
                }
                if let Some(group) = model.nodes.iter_mut().find(|node| node.id == id) {
                    group.parent = parent;
                } else {
                    let mut group =
                        ModelNode::group(item["name"].as_str().unwrap_or("组").to_owned(), parent);
                    group.id = id;
                    group.visible = item["visibility"].as_bool().unwrap_or(true);
                    group.locked = item["locked"].as_bool().unwrap_or(false);
                    group.export = item["export"].as_bool().unwrap_or(true);
                    if let Some(data) = group.kind.group_mut() {
                        data.origin = vec3(&item["origin"], [0.0; 3]);
                        data.rotation = vec3(&item["rotation"], [0.0; 3]);
                    }
                    model.nodes.push(group);
                }
                walk(&item["children"], Some(id), model, elements, used, groups);
            }
        }
    }
    walk(
        &document["outliner"],
        None,
        &mut model,
        &element_by_id,
        &mut Default::default(),
        &mut seen_groups,
    );
    // Cubes that were not referenced by the outliner are still recoverable as
    // roots, rather than silently disappearing.
    for (id, cube) in &element_by_id {
        if !model.nodes.iter().any(|node| node.id == *id) {
            let mut cube = cube.clone();
            cube.parent = None;
            model.nodes.push(cube);
        }
    }
    if document["animations"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        unsupported.push("动画没有导入到内部模型；现有动作预设不会被替换。".into());
    }
    if let Some(format) = document["meta"]["model_format"].as_str() {
        if format != "free" && !format.contains("java") {
            warnings.push(format!(
                "来源格式“{format}”可能包含内部编辑器不表示的规则。"
            ));
        }
    }
    if model.nodes.is_empty() {
        return Err("文件中没有可用的立方体或组".into());
    }
    Ok(ImportReport {
        path: path.to_path_buf(),
        model,
        warnings,
        unsupported,
    })
}

pub(super) fn read_bbmodel(path: &std::path::Path) -> Result<ImportReport, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    parse_bbmodel(&bytes, path)
}

pub(super) fn import_report_ui(
    ctx: &Context,
    session: &mut Session,
    model: &mut ModelConfig,
) -> bool {
    let Some(report) = &session.export_report else {
        return false;
    };
    let mut confirmed = false;
    let mut cancel = false;
    egui::Window::new("导入 Blockbench 模型")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.label(
                RichText::new(
                    report
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("模型"),
                )
                .size(14.0)
                .strong(),
            );
            ui.label(format!(
                "将保留：{} 个组、{} 个立方体、{} × {} 贴图。",
                report
                    .model
                    .nodes
                    .iter()
                    .filter(|node| node.kind.is_group())
                    .count(),
                report.model.cube_count(),
                report.model.texture_width,
                report.model.texture_height
            ));
            if !report.unsupported.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("不会导入").strong().color(RED));
                for line in &report.unsupported {
                    ui.label(RichText::new(format!("• {line}")).size(11.5).color(MUTED));
                }
            }
            if !report.warnings.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("需要检查")
                        .strong()
                        .color(Color32::from_rgb(232, 188, 114)),
                );
                for line in &report.warnings {
                    ui.label(RichText::new(format!("• {line}")).size(11.5).color(MUTED));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("确认替换当前模型").clicked() {
                    confirmed = true;
                }
                if ui.button("取消").clicked() {
                    cancel = true;
                }
                ui.label(
                    RichText::new("确认后会形成一步撤销。")
                        .size(10.5)
                        .color(MUTED),
                );
            });
        });
    if confirmed {
        let imported = session.export_report.take().unwrap().model;
        immediate_edit(session, model, "导入 .bbmodel", |model| {
            *model = imported;
            true
        });
        session.model_id = None;
        session.select_only(None);
        session.need_frame = true;
    } else if cancel {
        session.export_report = None;
    }
    confirmed
}

pub(super) fn quadruped_model() -> ModelConfig {
    let mut model = ModelConfig::default();
    model.enabled = true;
    model.nodes.clear();
    let mut root = ModelNode::group("身体".into(), None);
    if let Some(group) = root.kind.group_mut() {
        group.origin = [8.0, 9.0, 8.0];
    }
    let root_id = root.id;
    model.nodes.push(root);
    let parts = [
        ("身体", [3.0, 6.0, 2.0], [13.0, 13.0, 14.0], [8.0, 9.0, 8.0]),
        ("头", [4.0, 9.0, -5.0], [12.0, 16.0, 3.0], [8.0, 12.0, 2.0]),
        ("左前腿", [3.0, 0.0, 2.0], [6.0, 7.0, 6.0], [4.5, 6.0, 4.0]),
        (
            "右前腿",
            [10.0, 0.0, 2.0],
            [13.0, 7.0, 6.0],
            [11.5, 6.0, 4.0],
        ),
        (
            "左后腿",
            [3.0, 0.0, 10.0],
            [6.0, 7.0, 14.0],
            [4.5, 6.0, 12.0],
        ),
        (
            "右后腿",
            [10.0, 0.0, 10.0],
            [13.0, 7.0, 14.0],
            [11.5, 6.0, 12.0],
        ),
        (
            "尾巴",
            [7.0, 9.0, 13.0],
            [9.0, 14.0, 18.0],
            [8.0, 9.0, 13.0],
        ),
    ];
    for (name, from, to, origin) in parts {
        let mut cube = CubeNode::default();
        cube.from = from;
        cube.to = to;
        cube.origin = origin;
        cube.uv_faces = std::array::from_fn(|_| crate::model::FaceUv {
            rect: [0.0, 0.0, 16.0, 16.0],
            rotation: 0,
        });
        model
            .nodes
            .push(ModelNode::cube(name.into(), cube, Some(root_id)));
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native_fixture() -> ModelConfig {
        let mut model = ModelConfig::default();
        model.enabled = true;
        model.nodes.clear();
        let mut folder = ModelNode::group("装备".into(), None);
        folder.visible = false;
        let folder_id = folder.id;
        model.nodes.push(folder);
        let mut cube = CubeNode::default();
        cube.uv_faces[0].rect = [1.0, 2.0, 5.0, 6.0];
        cube.uv_faces[0].rotation = 90;
        cube.rotation = [0.0, 22.5, 0.0];
        model
            .nodes
            .push(ModelNode::cube("帽檐".into(), cube, Some(folder_id)));
        model
    }

    #[test]
    fn native_bbmodel_round_trip_keeps_group_visibility_uv_and_rotation() {
        let mut entry =
            project::Entry::new(project::Kind::Block, "往返测试", "voxel_atlas:round_trip");
        entry.model = native_fixture();
        let bytes = export_bbmodel(&entry).unwrap();
        let report = parse_bbmodel(&bytes, std::path::Path::new("round_trip.bbmodel")).unwrap();
        assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);
        let folder = report
            .model
            .nodes
            .iter()
            .find(|node| node.kind.is_group())
            .unwrap();
        assert_eq!(folder.name, "装备");
        assert!(!folder.visible);
        let cube = report
            .model
            .nodes
            .iter()
            .find(|node| node.kind.cube().is_some())
            .unwrap();
        assert_eq!(cube.parent, Some(folder.id));
        let cube = cube.kind.cube().unwrap();
        assert_eq!(cube.uv_faces[0].rect, [1.0, 2.0, 5.0, 6.0]);
        assert_eq!(cube.uv_faces[0].rotation, 90);
        assert_eq!(cube.rotation, [0.0, 22.5, 0.0]);
    }

    #[test]
    fn lossy_import_is_reported_and_requires_an_explicit_confirmation() {
        let document = json!({
            "meta": {"format_version": "5.0", "model_format": "free"},
            "resolution": {"width": 16, "height": 16},
            "textures": [{"name": "blank"}, {"name": "extra"}],
            "elements": [
                {"name": "Cube", "type": "cube", "uuid": "00000000-0000-0000-0000-000000000001", "from": [0,0,0], "to": [1,1,1]},
                {"name": "Mesh", "type": "mesh", "uuid": "00000000-0000-0000-0000-000000000002", "vertices": {}, "faces": {}}
            ],
            "outliner": ["00000000-0000-0000-0000-000000000001"],
            "animations": [{"name": "wave"}]
        });
        let report = parse_bbmodel(
            &document.to_string().into_bytes(),
            std::path::Path::new("lossy.bbmodel"),
        )
        .unwrap();
        assert_eq!(report.model.cube_count(), 1);
        assert!(report.unsupported.iter().any(|line| line.contains("贴图")));
        assert!(report.unsupported.iter().any(|line| line.contains("Mesh")));
        assert!(report.unsupported.iter().any(|line| line.contains("动画")));
    }

    #[test]
    fn real_blockbench_project_imports_without_panicking_and_reports_losses() {
        // A real .bbmodel project from AnimCue's Blockbench examples, kept as
        // a fixture instead of relying only on this app's own exports.
        let bytes = include_bytes!("../../../tests/fixtures/duel_clash.bbmodel");
        let report = parse_bbmodel(
            bytes,
            std::path::Path::new("tests/fixtures/duel_clash.bbmodel"),
        )
        .expect("real Blockbench project should import its supported cuboids");
        assert_eq!(report.model.cube_count(), 10);
        assert!(!report.model.nodes.is_empty());
        let body = report
            .model
            .nodes
            .iter()
            .find(|node| node.name == "body" && node.kind.is_group())
            .expect("body group");
        let head = report
            .model
            .nodes
            .iter()
            .find(|node| node.name == "head" && node.kind.is_group())
            .expect("head group");
        assert_eq!(head.parent, Some(body.id));
        let head_cube = report
            .model
            .nodes
            .iter()
            .find(|node| node.name == "dummy_head")
            .expect("head cube");
        assert_eq!(head_cube.parent, Some(head.id));
        assert!(!report.unsupported.is_empty());
        assert!(report
            .warnings
            .iter()
            .any(|line| line.contains("animcue_scene")));
    }
}
