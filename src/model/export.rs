use super::eval::{euler_quat, FACE_CORNERS};
use super::types::{
    ModelConfig, ModelNode, ModelProfile, CUBE_ANGLES, FACE_NAMES, MAX_MODEL_CUBES,
    MAX_TEXTURE_SIZE,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelIssue {
    pub severity: Severity,
    pub message: String,
    pub node: Option<Uuid>,
    pub field: Option<&'static str>,
}

impl ModelIssue {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
            node: None,
            field: None,
        }
    }

    pub fn at(mut self, node: Uuid, field: &'static str) -> Self {
        self.node = Some(node);
        self.field = Some(field);
        self
    }
}

impl std::fmt::Display for ModelIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub fn profile_for_kind(kind: crate::project::Kind) -> ModelProfile {
    if kind == crate::project::Kind::Creature {
        ModelProfile::Rigged
    } else {
        ModelProfile::Static
    }
}

/// The single source of truth for what can actually be compiled to a Java
/// block/item model. Editors use the same issues to disable and explain fields.
pub fn validate_model(model: &ModelConfig, profile: ModelProfile) -> Vec<ModelIssue> {
    let mut issues = Vec::new();
    if model.cube_count() > MAX_MODEL_CUBES {
        issues.push(ModelIssue::error(format!(
            "模型有 {} 个立方体，最多支持 {MAX_MODEL_CUBES} 个",
            model.cube_count()
        )));
    }
    if !(1..=MAX_TEXTURE_SIZE).contains(&model.texture_width)
        || !(1..=MAX_TEXTURE_SIZE).contains(&model.texture_height)
    {
        issues.push(ModelIssue::error("贴图尺寸需在 1–2048 像素之间"));
    } else if model.texture.len() != (model.texture_width * model.texture_height) as usize {
        issues.push(ModelIssue::error("贴图像素数据与尺寸不一致"));
    }
    let ids: HashSet<_> = model.nodes.iter().map(|node| node.id).collect();
    if ids.len() != model.nodes.len() {
        issues.push(ModelIssue::error("模型节点 ID 重复"));
    }
    for node in &model.nodes {
        let mut parent = node.parent;
        let mut steps = 0;
        while let Some(parent_id) = parent {
            steps += 1;
            if parent_id == node.id || steps > model.nodes.len() {
                issues.push(
                    ModelIssue::error(format!("“{}”的层级出现循环", display_name(node)))
                        .at(node.id, "parent"),
                );
                break;
            }
            let Some(parent_node) = model.node(parent_id) else {
                issues.push(
                    ModelIssue::error(format!("“{}”的父级不存在", display_name(node)))
                        .at(node.id, "parent"),
                );
                break;
            };
            parent = parent_node.parent;
        }
        let fields = match &node.kind {
            super::types::NodeKind::Group(group) => vec![
                ("origin", group.origin.as_slice()),
                ("rotation", group.rotation.as_slice()),
            ],
            super::types::NodeKind::Cube(cube) => vec![
                ("from", cube.from.as_slice()),
                ("to", cube.to.as_slice()),
                ("origin", cube.origin.as_slice()),
                ("rotation", cube.rotation.as_slice()),
            ],
        };
        if fields
            .iter()
            .flat_map(|(_, values)| values.iter())
            .any(|value| !value.is_finite())
        {
            issues.push(
                ModelIssue::error(format!("“{}”含有无效数字", display_name(node)))
                    .at(node.id, "transform"),
            );
        }
        match &node.kind {
            super::types::NodeKind::Group(group) => {
                if !profile.is_rigged() && group.rotation.iter().any(|value| value.abs() > 0.001) {
                    issues.push(
                        ModelIssue::error(format!(
                            "“{}”是静态模型中的组；组不能带有旋转，请改作生物骨骼或还原旋转",
                            display_name(node)
                        ))
                        .at(node.id, "rotation"),
                    );
                }
                if profile.is_rigged() && group.rotation.iter().any(|value| value.abs() > 0.001) {
                    issues.push(
                        ModelIssue::error(format!(
                            "“{}”的骨骼带有静止旋转；预览和动画分部件可求值，但静止生物仍使用根展示模型，导出前请先还原静止旋转",
                            display_name(node)
                        ))
                        .at(node.id, "rotation"),
                    );
                }
            }
            super::types::NodeKind::Cube(cube) => {
                for axis in 0..3 {
                    if !(-16.0..=32.0).contains(&cube.from[axis])
                        || !(-16.0..=32.0).contains(&cube.to[axis])
                    {
                        issues.push(
                            ModelIssue::error(format!(
                                "“{}”超出 Java 方块模型的 −16 至 32 范围",
                                display_name(node)
                            ))
                            .at(node.id, "from"),
                        );
                        break;
                    }
                    if (cube.from[axis] - cube.to[axis]).abs() < 0.001 {
                        issues.push(
                            ModelIssue::error(format!("“{}”的某一维尺寸为零", display_name(node)))
                                .at(node.id, "size"),
                        );
                        break;
                    }
                }
                let active: Vec<_> = cube
                    .rotation
                    .iter()
                    .enumerate()
                    .filter(|(_, value)| value.abs() > 0.001)
                    .collect();
                if active.len() > 1 {
                    issues.push(
                        ModelIssue::error(format!(
                            "“{}”同时绕多个轴旋转，Java 方块模型不支持",
                            display_name(node)
                        ))
                        .at(node.id, "rotation"),
                    );
                }
                for (_, value) in &active {
                    if !CUBE_ANGLES
                        .iter()
                        .any(|allowed| (allowed - **value).abs() < 0.001)
                    {
                        issues.push(
                            ModelIssue::error(format!(
                                "“{}”的旋转 {}° 不是可用档位（±45°、±22.5°、0°）",
                                display_name(node),
                                value
                            ))
                            .at(node.id, "rotation"),
                        );
                    }
                }
                for (face, uv) in cube.uv_faces.iter().enumerate() {
                    let [u, v, width, height] = uv.rect;
                    if !u.is_finite()
                        || !v.is_finite()
                        || !width.is_finite()
                        || !height.is_finite()
                        || width <= 0.0
                        || height <= 0.0
                        || u < 0.0
                        || v < 0.0
                        || u + width > model.texture_width as f32 + 0.001
                        || v + height > model.texture_height as f32 + 0.001
                    {
                        issues.push(
                            ModelIssue::error(format!(
                                "“{}”的{}面 UV 超出贴图范围",
                                display_name(node),
                                super::types::FACE_LABELS[face]
                            ))
                            .at(node.id, "uv"),
                        );
                    }
                    if !matches!(uv.rotation, 0 | 90 | 180 | 270) {
                        issues.push(
                            ModelIssue::error(format!(
                                "“{}”的{}面 UV 旋转只能是 0、90、180 或 270 度",
                                display_name(node),
                                super::types::FACE_LABELS[face]
                            ))
                            .at(node.id, "uv"),
                        );
                    }
                }
            }
        }
    }
    // A selected node's parent chain must lead to a root. This also catches
    // disconnected cycles even if the per-node walk above stopped early.
    for node in &model.nodes {
        let mut current = Some(node.id);
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if !seen.insert(id) {
                issues.push(ModelIssue::error("模型层级存在循环").at(node.id, "parent"));
                break;
            }
            current = model.node(id).and_then(|item| item.parent);
        }
    }
    issues
}

fn display_name(node: &ModelNode) -> &str {
    if node.name.trim().is_empty() {
        "未命名节点"
    } else {
        &node.name
    }
}

/// Java block/item model JSON generated from native cube nodes. Any invalid
/// input must be rejected before calling this function: this function never
/// rounds a rotation or hides a part to make an export succeed.
pub fn java_model_json(
    model: &ModelConfig,
    profile: ModelProfile,
    texture: &str,
) -> Result<Value, String> {
    let issues = validate_model(model, profile);
    if let Some(issue) = issues
        .iter()
        .find(|issue| issue.severity == Severity::Error)
    {
        return Err(issue.message.clone());
    }
    let elements: Vec<Value> = model
        .nodes
        .iter()
        .filter_map(|node| Some((node, node.kind.cube()?)))
        .filter(|(node, _)| node.export)
        .map(|(_, cube)| cube_json(model, cube))
        .collect();
    Ok(json!({
        "parent": "minecraft:block/block",
        "textures": {"model": texture, "particle": "#model"},
        "display": {"fixed": {"translation": [0, 8, 0], "scale": [1, 1, 1]}},
        "elements": elements
    }))
}

/// A Java item model for one cube of a rig. Geometry is moved so the cube's
/// own origin is the display pivot (matching the established skin-part
/// convention): X/Z are recentred into the 0..16 item model box and the fixed
/// display transform lifts Y. Runtime display entities apply translation and
/// rotation from `rig_part_poses`.
pub fn rig_part_model_json(
    model: &ModelConfig,
    cube: &super::types::CubeNode,
    texture: &str,
) -> Value {
    let mut shifted = cube.clone();
    for axis in 0..3 {
        shifted.from[axis] -= cube.origin[axis];
        shifted.to[axis] -= cube.origin[axis];
    }
    shifted.from[0] += 8.0;
    shifted.to[0] += 8.0;
    shifted.from[2] += 8.0;
    shifted.to[2] += 8.0;
    shifted.origin = [8.0, 0.0, 8.0];
    shifted.rotation = [0.0; 3];
    let mut faces = serde_json::Map::new();
    for (index, face) in FACE_NAMES.iter().enumerate() {
        let uv = &cube.uv_faces[index];
        let [u, v, width, height] = uv.rect;
        let (u, v, width, height) = to_java_uv(
            model.texture_width,
            model.texture_height,
            [u, v, width, height],
        );
        let mut face_value = json!({
            "uv": [u, v, u + width, v + height],
            "texture": "#model"
        });
        if uv.rotation != 0 {
            face_value["rotation"] = json!(uv.rotation);
        }
        faces.insert((*face).to_owned(), face_value);
    }
    json!({
        "parent": "minecraft:block/block",
        "textures": {"model": texture, "particle": "#model"},
        "display": {"fixed": {"translation": [0, 8, 0], "scale": [1, 1, 1]}},
        "elements": [{"from": shifted.from, "to": shifted.to, "faces": faces}]
    })
}

fn cube_json(model: &ModelConfig, cube: &super::types::CubeNode) -> Value {
    let mut faces = serde_json::Map::new();
    for (index, face) in FACE_NAMES.iter().enumerate() {
        let uv = &cube.uv_faces[index];
        let [u, v, width, height] = uv.rect;
        let (u, v, width, height) = to_java_uv(
            model.texture_width,
            model.texture_height,
            [u, v, width, height],
        );
        let mut face_value = json!({
            "uv": [u, v, u + width, v + height],
            "texture": "#model"
        });
        if uv.rotation != 0 {
            face_value["rotation"] = json!(uv.rotation);
        }
        faces.insert((*face).to_owned(), face_value);
    }
    let mut body = json!({
        "from": cube.from,
        "to": cube.to,
        "faces": faces
    });
    if let Some((axis, angle)) = cube
        .rotation
        .iter()
        .enumerate()
        .find(|(_, value)| value.abs() > 0.0001)
    {
        let axis = ["x", "y", "z"][axis];
        body["rotation"] = json!({
            "origin": cube.origin,
            "axis": axis,
            "angle": *angle,
            "rescale": false
        });
    }
    body
}

/// Native UV rectangles use texture pixels; Java block models use 16 units for
/// a full texture. Scale both axes independently so non-square atlases work.
fn to_java_uv(texture_width: u32, texture_height: u32, rect: [f32; 4]) -> (f32, f32, f32, f32) {
    let sx = 16.0 / texture_width.max(1) as f32;
    let sy = 16.0 / texture_height.max(1) as f32;
    (rect[0] * sx, rect[1] * sy, rect[2] * sx, rect[3] * sy)
}

pub fn exportable_cubes(model: &ModelConfig) -> impl Iterator<Item = &ModelNode> {
    model
        .nodes
        .iter()
        .filter(|node| node.export && node.kind.cube().is_some())
}

/// Euler rotation shared with the renderer and bbmodel adapter.
pub fn cube_rotation_quaternion(cube: &super::types::CubeNode) -> glam::Quat {
    euler_quat(cube.rotation)
}

/// The Java model's face winding is fixed by the game. This helper is used by
/// tests to verify that our human-readable face order has the same orientation.
pub fn face_is_planar(cube: &super::types::CubeNode, face: usize) -> bool {
    let corners = super::eval::cube_corners(cube);
    let f0 = corners[FACE_CORNERS[face][0]];
    let f1 = corners[FACE_CORNERS[face][1]];
    let f2 = corners[FACE_CORNERS[face][2]];
    (f1 - f0).cross(f2 - f0).length_squared() > 0.0001
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::types::{CubeNode, ModelNode};

    #[test]
    fn invalid_cube_angles_are_reported_not_rounded() {
        let mut model = ModelConfig::default();
        model.nodes[0].kind.cube_mut().unwrap().rotation = [0.0, 13.0, 0.0];
        model.ensure_texture();
        let issues = validate_model(&model, ModelProfile::Static);
        assert!(issues.iter().any(|issue| issue.message.contains("旋转")));
        assert!(java_model_json(&model, ModelProfile::Static, "m").is_err());
    }

    #[test]
    fn valid_uv_and_rotation_export_in_java_units() {
        let mut model = ModelConfig::default();
        model.texture_width = 32;
        model.texture_height = 16;
        model.texture = vec![[0, 0, 0, 255]; 32 * 16];
        let cube = model.nodes[0].kind.cube_mut().unwrap();
        cube.uv_faces[0].rect = [2.0, 3.0, 5.0, 6.0];
        cube.uv_faces[0].rotation = 90;
        cube.rotation = [0.0, 22.5, 0.0];
        let json = java_model_json(&model, ModelProfile::Static, "tex").unwrap();
        assert_eq!(json["elements"][0]["rotation"]["angle"], 22.5);
        assert_eq!(json["elements"][0]["faces"]["north"]["rotation"], 90);
        assert_eq!(json["elements"][0]["faces"]["north"]["uv"][0], 1.0);
        assert_eq!(json["elements"][0]["faces"]["north"]["uv"][1], 3.0);
    }

    #[test]
    fn hidden_is_not_export_exclusion() {
        let mut model = ModelConfig::default();
        model.nodes[0].visible = false;
        assert_eq!(
            java_model_json(&model, ModelProfile::Static, "t").unwrap()["elements"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        model.nodes[0].export = false;
        assert_eq!(
            java_model_json(&model, ModelProfile::Static, "t").unwrap()["elements"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn static_group_with_transform_is_an_error() {
        let mut model = ModelConfig::default();
        let mut group = ModelNode::group("Fold".into(), None);
        group.kind.group_mut().unwrap().rotation = [0.0, 90.0, 0.0];
        model.nodes.push(group);
        let issues = validate_model(&model, ModelProfile::Static);
        assert!(issues.iter().any(|issue| issue.field == Some("rotation")));
        // The animated part runtime consumes rest rotations, but a creature
        // that is not currently playing a preset still uses the root display,
        // so exporting rotated rest bones would silently show the wrong pose.
        assert!(validate_model(&model, ModelProfile::Rigged)
            .iter()
            .any(|issue| issue.field == Some("rotation")));
    }

    #[test]
    fn rig_part_model_is_centred_on_its_own_pivot_and_keeps_shared_uv() {
        let mut model = ModelConfig::default();
        let cube = CubeNode {
            from: [4.0, 0.0, 4.0],
            to: [12.0, 16.0, 12.0],
            origin: [8.0, 8.0, 8.0],
            rotation: [0.0, 22.5, 0.0],
            ..Default::default()
        };
        let json = rig_part_model_json(&model, &cube, "voxel_atlas:item/models/test");
        let element = &json["elements"][0];
        assert_eq!(element["from"], serde_json::json!([4.0, -8.0, 4.0]));
        assert_eq!(element["to"], serde_json::json!([12.0, 8.0, 12.0]));
        assert!(element.get("rotation").is_none());
        assert_eq!(json["textures"]["model"], "voxel_atlas:item/models/test");
        // Pivot centring must not alter the atlas rectangle.
        let old = &model.nodes[0].kind.cube().unwrap().uv_faces[0];
        assert_eq!(
            element["faces"]["north"]["uv"],
            serde_json::json!([
                old.rect[0],
                old.rect[1],
                old.rect[0] + old.rect[2],
                old.rect[1] + old.rect[3]
            ])
        );
        model.nodes.clear();
    }
}
