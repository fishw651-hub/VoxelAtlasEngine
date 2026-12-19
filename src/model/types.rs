use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const MODEL_SCHEMA_VERSION: u32 = 2;
pub const MAX_MODEL_CUBES: usize = 256;
pub const MAX_TEXTURE_SIZE: u32 = 2048;

pub const FACE_NAMES: [&str; 6] = ["north", "south", "east", "west", "up", "down"];
pub const FACE_LABELS: [&str; 6] = ["北", "南", "东", "西", "上", "下"];
/// The only cube rotations accepted by a Java Edition block/item model.
pub const CUBE_ANGLES: [f32; 5] = [-45.0, -22.5, 0.0, 22.5, 45.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelProfile {
    /// A block or item model that compiles to one Java block/item model.
    Static,
    /// A creature rig. Groups are bones and may be posed/exported as display parts.
    Rigged,
}

impl ModelProfile {
    pub fn is_rigged(self) -> bool {
        matches!(self, Self::Rigged)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FaceUv {
    /// Left, top, width and height in texture pixels.
    pub rect: [f32; 4],
    /// Clockwise rotation in degrees: 0, 90, 180 or 270.
    pub rotation: u16,
}

impl Default for FaceUv {
    fn default() -> Self {
        Self {
            rect: [0.0, 0.0, 16.0, 16.0],
            rotation: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CubeNode {
    /// Two opposite corners in the parent's coordinate space before the cube's
    /// own rotation. `from` is not required to be smaller than `to`.
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub origin: [f32; 3],
    /// Euler XYZ in degrees. Java cube models may only use one allowed angle.
    pub rotation: [f32; 3],
    pub uv_faces: [FaceUv; 6],
}

impl Default for CubeNode {
    fn default() -> Self {
        Self {
            from: [4.0, 0.0, 4.0],
            to: [12.0, 16.0, 12.0],
            origin: [8.0, 8.0, 8.0],
            rotation: [0.0; 3],
            uv_faces: std::array::from_fn(|_| FaceUv::default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupNode {
    pub origin: [f32; 3],
    /// Rest rotation in degrees, Euler XYZ.
    pub rotation: [f32; 3],
}

impl Default for GroupNode {
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            rotation: [0.0; 3],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    Group(GroupNode),
    Cube(CubeNode),
}

impl NodeKind {
    pub fn is_group(&self) -> bool {
        matches!(self, Self::Group(_))
    }

    pub fn cube(&self) -> Option<&CubeNode> {
        match self {
            Self::Cube(cube) => Some(cube),
            Self::Group(_) => None,
        }
    }

    pub fn cube_mut(&mut self) -> Option<&mut CubeNode> {
        match self {
            Self::Cube(cube) => Some(cube),
            Self::Group(_) => None,
        }
    }

    pub fn group(&self) -> Option<&GroupNode> {
        match self {
            Self::Group(group) => Some(group),
            Self::Cube(_) => None,
        }
    }

    pub fn group_mut(&mut self) -> Option<&mut GroupNode> {
        match self {
            Self::Group(group) => Some(group),
            Self::Cube(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelNode {
    pub id: Uuid,
    pub name: String,
    pub parent: Option<Uuid>,
    pub visible: bool,
    pub locked: bool,
    pub export: bool,
    #[serde(flatten)]
    pub kind: NodeKind,
}

impl Default for ModelNode {
    fn default() -> Self {
        Self::cube("Cube".into(), CubeNode::default(), None)
    }
}

impl ModelNode {
    pub fn cube(name: String, cube: CubeNode, parent: Option<Uuid>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            parent,
            visible: true,
            locked: false,
            export: true,
            kind: NodeKind::Cube(cube),
        }
    }

    pub fn group(name: String, parent: Option<Uuid>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            parent,
            visible: true,
            locked: false,
            export: true,
            kind: NodeKind::Group(GroupNode::default()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModelConfig {
    pub enabled: bool,
    pub texture: Vec<[u8; 4]>,
    pub texture_width: u32,
    pub texture_height: u32,
    /// Ordered document nodes. Sibling order is their order in this vector.
    pub nodes: Vec<ModelNode>,
    /// Imported data from a v1 project. It is kept for recovery/reference only
    /// and is never consulted by the editor or exporters.
    pub legacy_import: Option<Value>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            texture: vec![[116, 153, 92, 255]; 256],
            texture_width: 16,
            texture_height: 16,
            nodes: vec![ModelNode::default()],
            legacy_import: None,
        }
    }
}

impl ModelConfig {
    pub fn cube_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|node| node.kind.cube().is_some())
            .count()
    }

    pub fn node(&self, id: Uuid) -> Option<&ModelNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: Uuid) -> Option<&mut ModelNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn children(&self, parent: Option<Uuid>) -> impl Iterator<Item = &ModelNode> {
        self.nodes.iter().filter(move |node| node.parent == parent)
    }

    /// Returns the selected node and its ancestors, nearest parent first.
    pub fn ancestors(&self, id: Uuid) -> Vec<Uuid> {
        let mut result = Vec::new();
        let mut parent = self.node(id).and_then(|node| node.parent);
        while let Some(id) = parent {
            if result.contains(&id) || result.len() >= self.nodes.len() {
                break;
            }
            result.push(id);
            parent = self.node(id).and_then(|node| node.parent);
        }
        result
    }

    pub fn descendants(&self, id: Uuid) -> Vec<Uuid> {
        let mut result = Vec::new();
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            for child in self.children(Some(current)) {
                if child.id != id && !result.contains(&child.id) {
                    result.push(child.id);
                    stack.push(child.id);
                }
            }
        }
        result
    }

    pub fn valid_texture(&self) -> bool {
        (1..=MAX_TEXTURE_SIZE).contains(&self.texture_width)
            && (1..=MAX_TEXTURE_SIZE).contains(&self.texture_height)
            && self.texture.len() == (self.texture_width * self.texture_height) as usize
    }

    pub fn ensure_texture(&mut self) {
        let width = self.texture_width.max(1);
        let height = self.texture_height.max(1);
        let len = (width as usize).saturating_mul(height as usize);
        if self.texture.len() != len {
            self.texture.resize(len, [0, 0, 0, 0]);
        }
    }

    pub fn texture_pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.texture_width || y >= self.texture_height {
            return None;
        }
        self.texture
            .get((y * self.texture_width + x) as usize)
            .copied()
    }
}

fn schema_version() -> u32 {
    MODEL_SCHEMA_VERSION
}

#[derive(Serialize)]
struct ModelConfigOut<'a> {
    schema_version: u32,
    enabled: bool,
    texture: &'a Vec<[u8; 4]>,
    texture_width: u32,
    texture_height: u32,
    nodes: &'a Vec<ModelNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_import: &'a Option<Value>,
}

impl Serialize for ModelConfig {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ModelConfigOut {
            schema_version: MODEL_SCHEMA_VERSION,
            enabled: self.enabled,
            texture: &self.texture,
            texture_width: self.texture_width,
            texture_height: self.texture_height,
            nodes: &self.nodes,
            legacy_import: &self.legacy_import,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
struct ModelConfigIn {
    #[serde(default = "schema_version")]
    schema_version: u32,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    texture: Vec<[u8; 4]>,
    #[serde(default = "default_texture_size")]
    texture_width: u32,
    #[serde(default = "default_texture_size")]
    texture_height: u32,
    #[serde(default)]
    nodes: Option<Vec<ModelNode>>,
    #[serde(default)]
    elements: Option<Vec<LegacyModelElement>>,
    #[serde(default)]
    legacy_import: Option<Value>,
    #[serde(default)]
    blockbench_source: Option<Value>,
}

fn default_texture_size() -> u32 {
    16
}

impl<'de> Deserialize<'de> for ModelConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let input = ModelConfigIn::deserialize(deserializer)?;
        let legacy_import = input.legacy_import.or(input.blockbench_source);
        if let Some(nodes) = input.nodes {
            let mut model = Self {
                enabled: input.enabled,
                texture: input.texture,
                texture_width: input.texture_width,
                texture_height: input.texture_height,
                nodes,
                legacy_import,
            };
            if model.texture_width == 0 || model.texture_height == 0 {
                model.texture_width = 16;
                model.texture_height = 16;
            }
            model.ensure_texture();
            model.repair_missing_parents();
            return Ok(model);
        }
        let mut model = Self {
            enabled: input.enabled,
            texture: input.texture,
            texture_width: input.texture_width.max(1),
            texture_height: input.texture_height.max(1),
            nodes: Vec::new(),
            legacy_import,
        };
        if model.texture.is_empty() {
            model.texture =
                vec![[0, 0, 0, 0]; (model.texture_width * model.texture_height) as usize];
        }
        model.ensure_texture();
        let elements = input.elements.unwrap_or_default();
        if elements.is_empty() && input.schema_version <= 1 {
            model.nodes.push(ModelNode::default());
        } else {
            model.nodes =
                migrate_legacy_elements(&elements, model.texture_width, model.texture_height);
        }
        Ok(model)
    }
}

impl ModelConfig {
    fn repair_missing_parents(&mut self) {
        let valid: std::collections::HashSet<_> = self.nodes.iter().map(|node| node.id).collect();
        for node in &mut self.nodes {
            if node
                .parent
                .is_some_and(|parent| !valid.contains(&parent) || parent == node.id)
            {
                node.parent = None;
            }
        }
    }
}

#[derive(Clone, Deserialize)]
struct LegacyModelElement {
    #[serde(default)]
    id: Option<Uuid>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    parent: Option<Uuid>,
    #[serde(default = "default_from")]
    from: [f32; 3],
    #[serde(default = "default_to")]
    to: [f32; 3],
    #[serde(default = "default_origin")]
    origin: [f32; 3],
    #[serde(default)]
    rotation_euler: [f32; 3],
    #[serde(default = "default_axis")]
    rotation_axis: String,
    #[serde(default)]
    rotation: f32,
    #[serde(default = "default_legacy_uv")]
    uv_faces: [[f32; 4]; 6],
    #[serde(default = "default_true")]
    visible: bool,
}

fn default_from() -> [f32; 3] {
    [4.0, 0.0, 4.0]
}
fn default_to() -> [f32; 3] {
    [12.0, 16.0, 12.0]
}
fn default_origin() -> [f32; 3] {
    [8.0, 8.0, 8.0]
}
fn default_axis() -> String {
    "y".into()
}
fn default_legacy_uv() -> [[f32; 4]; 6] {
    [[0.0, 0.0, 16.0, 16.0]; 6]
}
fn default_true() -> bool {
    true
}

fn legacy_rotation(element: &LegacyModelElement) -> [f32; 3] {
    if element.rotation_euler != [0.0; 3] {
        element.rotation_euler
    } else {
        let mut rotation = [0.0; 3];
        let axis = match element.rotation_axis.as_str() {
            "x" => 0,
            "z" => 2,
            _ => 1,
        };
        rotation[axis] = element.rotation;
        rotation
    }
}

pub fn legacy_uv_to_pixels(uv: [f32; 4], width: u32, height: u32) -> FaceUv {
    let scale_x = width.max(1) as f32 / 16.0;
    let scale_y = height.max(1) as f32 / 16.0;
    FaceUv {
        rect: [
            uv[0] * scale_x,
            uv[1] * scale_y,
            uv[2] * scale_x,
            uv[3] * scale_y,
        ],
        rotation: 0,
    }
}

fn migrate_legacy_elements(
    elements: &[LegacyModelElement],
    texture_width: u32,
    texture_height: u32,
) -> Vec<ModelNode> {
    use std::collections::HashSet;
    let parents: HashSet<Uuid> = elements
        .iter()
        .filter_map(|element| element.parent)
        .collect();
    let mut ids: HashSet<Uuid> = elements.iter().filter_map(|element| element.id).collect();
    let mut nodes = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        let id = element.id.unwrap_or_else(Uuid::new_v4);
        let rotation = legacy_rotation(element);
        let uv_faces = std::array::from_fn(|face| {
            legacy_uv_to_pixels(element.uv_faces[face], texture_width, texture_height)
        });
        let name = if element.name.trim().is_empty() {
            format!("Cube {}", index + 1)
        } else {
            element.name.clone()
        };
        let has_children = element.id.is_some_and(|id| parents.contains(&id));
        if has_children {
            let mut group = ModelNode::group(name.clone(), element.parent);
            group.id = id;
            group.visible = element.visible;
            group.export = element.visible;
            if let Some(data) = group.kind.group_mut() {
                data.origin = element.origin;
                data.rotation = rotation;
            }
            nodes.push(group);
            let mut cube_id = Uuid::new_v4();
            while !ids.insert(cube_id) {
                cube_id = Uuid::new_v4();
            }
            let mut cube = ModelNode::cube(
                name,
                CubeNode {
                    from: element.from,
                    to: element.to,
                    origin: element.origin,
                    rotation: [0.0; 3],
                    uv_faces,
                },
                Some(id),
            );
            cube.id = cube_id;
            cube.visible = element.visible;
            cube.export = element.visible;
            nodes.push(cube);
        } else {
            let mut cube = ModelNode::cube(
                name,
                CubeNode {
                    from: element.from,
                    to: element.to,
                    origin: element.origin,
                    rotation,
                    uv_faces,
                },
                element.parent,
            );
            cube.id = id;
            cube.visible = element.visible;
            cube.export = element.visible;
            nodes.push(cube);
        }
    }
    // Broken legacy parent references are cleared in the ordinary migration
    // path as well, after every id has been collected.
    let valid: HashSet<Uuid> = nodes.iter().map(|node| node.id).collect();
    for node in &mut nodes {
        if node
            .parent
            .is_some_and(|parent| !valid.contains(&parent) || parent == node.id)
        {
            node.parent = None;
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_document_is_read_into_cubes_and_groups_without_losing_hierarchy() {
        let parent = Uuid::new_v4();
        let json = serde_json::json!({
            "enabled": true,
            "texture": vec![[255u8,0,0,255]; 256],
            "texture_width": 16,
            "texture_height": 16,
            "elements": [
                {"id": parent, "name": "Body", "from": [0,0,0], "to": [8,8,8], "origin": [4,4,4], "rotation_euler": [0,22.5,0], "visible": true},
                {"id": Uuid::new_v4(), "name": "Head", "parent": parent, "from": [0,8,0], "to": [8,16,8], "origin": [4,8,4], "visible": false}
            ]
        });
        let model: ModelConfig = serde_json::from_value(json).unwrap();
        assert_eq!(model.nodes.len(), 3);
        let group = model.node(parent).unwrap();
        assert!(group.kind.is_group());
        assert_eq!(group.kind.group().unwrap().rotation, [0.0, 22.5, 0.0]);
        let head = model.nodes.iter().find(|n| n.name == "Head").unwrap();
        assert_eq!(head.parent, Some(parent));
        assert!(!head.export);
        assert_eq!(model.cube_count(), 2);
    }

    #[test]
    fn new_format_round_trips_without_reinterpreting_uvs() {
        let mut model = ModelConfig::default();
        model.nodes[0].kind.cube_mut().unwrap().uv_faces[0].rect = [2.0, 3.0, 5.0, 6.0];
        model.nodes[0].kind.cube_mut().unwrap().uv_faces[0].rotation = 90;
        let value = serde_json::to_value(&model).unwrap();
        assert_eq!(value["schema_version"], 2);
        let back: ModelConfig = serde_json::from_value(value).unwrap();
        assert_eq!(back.nodes, model.nodes);
    }

    #[test]
    fn legacy_uv_is_converted_to_actual_pixels() {
        let face = legacy_uv_to_pixels([0.0, 0.0, 8.0, 4.0], 32, 64);
        assert_eq!(face.rect, [0.0, 0.0, 16.0, 16.0]);
    }
}
