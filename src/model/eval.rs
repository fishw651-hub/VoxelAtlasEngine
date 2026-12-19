use super::types::{CubeNode, ModelConfig, ModelNode, ModelProfile, FACE_NAMES};
use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

/// An additive pose applied over the rest model. Animations never rewrite the
/// rest nodes; the same pose can therefore be previewed, scrubbed or exported.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodePose {
    /// Euler XYZ degrees added to the node's rest rotation.
    pub rotation: [f32; 3],
    /// Translation in the parent's coordinate space.
    pub position: [f32; 3],
}

pub type PoseMap = HashMap<Uuid, NodePose>;

/// The order is bottom-left, bottom-right, top-right, top-left when the face
/// is viewed from outside. Indices refer to `cube_corners`.
pub const FACE_CORNERS: [[usize; 4]; 6] = [
    [1, 0, 3, 2], // north, -Z
    [4, 5, 6, 7], // south, +Z
    [5, 1, 2, 6], // east, +X
    [0, 4, 7, 3], // west, -X
    [4, 5, 6, 7], // up, +Y
    [0, 1, 5, 4], // down, -Y
];

pub const FACE_NORMALS: [Vec3; 6] = [
    Vec3::new(0.0, 0.0, -1.0),
    Vec3::new(0.0, 0.0, 1.0),
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(-1.0, 0.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, -1.0, 0.0),
];

pub fn euler_quat(rotation: [f32; 3]) -> Quat {
    Quat::from_euler(
        EulerRot::XYZ,
        rotation[0].to_radians(),
        rotation[1].to_radians(),
        rotation[2].to_radians(),
    )
}

/// Rotation and translation around an explicit pivot. The returned matrix maps
/// points in the node's parent space to that same parent space.
pub fn pivot_matrix(origin: [f32; 3], rotation: [f32; 3], position: [f32; 3]) -> Mat4 {
    let origin = Vec3::from_array(origin);
    let position = Vec3::from_array(position);
    Mat4::from_translation(origin + position)
        * Mat4::from_quat(euler_quat(rotation))
        * Mat4::from_translation(-origin)
}

pub fn cube_corners(cube: &CubeNode) -> [Vec3; 8] {
    let min = Vec3::from_array(cube.from).min(Vec3::from_array(cube.to));
    let max = Vec3::from_array(cube.from).max(Vec3::from_array(cube.to));
    let (x0, y0, z0) = (min.x, min.y, min.z);
    let (x1, y1, z1) = (max.x, max.y, max.z);
    [
        Vec3::new(x0, y0, z0),
        Vec3::new(x1, y0, z0),
        Vec3::new(x1, y1, z0),
        Vec3::new(x0, y1, z0),
        Vec3::new(x0, y0, z1),
        Vec3::new(x1, y0, z1),
        Vec3::new(x1, y1, z1),
        Vec3::new(x0, y1, z1),
    ]
}

pub fn rotated_uv(uv: [f32; 4], rotation: u16) -> [Vec2; 4] {
    // UVs use the texture's top-left origin. Base order matches FACE_CORNERS:
    // bottom-left, bottom-right, top-right, top-left.
    let [u, v, w, h] = uv;
    let mut points = [
        Vec2::new(u, v + h),
        Vec2::new(u + w, v + h),
        Vec2::new(u + w, v),
        Vec2::new(u, v),
    ];
    for point in &mut points {
        let mut x = (*point - Vec2::new(u, v)) / Vec2::new(w.max(0.0001), h.max(0.0001));
        let turns = (rotation / 90) % 4;
        for _ in 0..turns {
            // Clockwise in image space, where Y grows downward.
            let old = x;
            x = Vec2::new(1.0 - old.y, old.x);
        }
        *point = Vec2::new(u, v) + x * Vec2::new(w, h);
    }
    points
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    Folder,
    Bone,
    Cube,
}

pub fn node_role(node: &ModelNode, profile: ModelProfile) -> NodeRole {
    match node.kind {
        super::types::NodeKind::Cube(_) => NodeRole::Cube,
        super::types::NodeKind::Group(_) if profile.is_rigged() => NodeRole::Bone,
        super::types::NodeKind::Group(_) => NodeRole::Folder,
    }
}

pub fn local_node_matrix(node: &ModelNode, pose: Option<NodePose>) -> Mat4 {
    match &node.kind {
        super::types::NodeKind::Group(group) => {
            let pose = pose.unwrap_or_default();
            let rotation = add_degrees(group.rotation, pose.rotation);
            pivot_matrix(group.origin, rotation, pose.position)
        }
        super::types::NodeKind::Cube(cube) => {
            let pose = pose.unwrap_or_default();
            let rotation = add_degrees(cube.rotation, pose.rotation);
            pivot_matrix(cube.origin, rotation, pose.position)
        }
    }
}

fn add_degrees(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// A read-only evaluated view of a model under one pose. The editor viewport,
/// picking, UV painting, exporters and the data-pack rig compiler all use this.
pub struct ModelEvaluator<'a> {
    model: &'a ModelConfig,
    profile: ModelProfile,
    poses: &'a PoseMap,
    world: HashMap<Uuid, Mat4>,
}

impl<'a> ModelEvaluator<'a> {
    pub fn new(model: &'a ModelConfig, profile: ModelProfile, poses: &'a PoseMap) -> Self {
        let mut evaluator = Self {
            model,
            profile,
            poses,
            world: HashMap::with_capacity(model.nodes.len()),
        };
        let ids: Vec<_> = model.nodes.iter().map(|node| node.id).collect();
        for id in ids {
            evaluator.node_world_matrix(id);
        }
        evaluator
    }

    pub fn node_world_matrix(&mut self, id: Uuid) -> Mat4 {
        if let Some(matrix) = self.world.get(&id) {
            return *matrix;
        }
        let Some(node) = self.model.node(id) else {
            return Mat4::IDENTITY;
        };
        let local = local_node_matrix(node, self.poses.get(&id).copied());
        let parent = node
            .parent
            .filter(|parent| *parent != id)
            .map(|parent| self.node_world_matrix(parent))
            .unwrap_or(Mat4::IDENTITY);
        let matrix = parent * local;
        self.world.insert(id, matrix);
        matrix
    }

    pub fn world_matrix(&self, id: Uuid) -> Mat4 {
        self.world.get(&id).copied().unwrap_or(Mat4::IDENTITY)
    }

    pub fn parent_world_matrix(&self, id: Uuid) -> Mat4 {
        self.model
            .node(id)
            .and_then(|node| node.parent)
            .filter(|parent| *parent != id)
            .and_then(|parent| self.world.get(&parent).copied())
            .unwrap_or(Mat4::IDENTITY)
    }

    pub fn cube(&self, node: &ModelNode, cube: &CubeNode) -> CubeGeometry {
        let local = cube_corners(cube);
        let matrix = self.world_matrix(node.id);
        let corners = local.map(|point| matrix.transform_point3(point));
        let faces = std::array::from_fn(|index| {
            let quad = FACE_CORNERS[index].map(|corner| corners[corner]);
            let uv = rotated_uv(cube.uv_faces[index].rect, cube.uv_faces[index].rotation);
            let normal = matrix
                .transform_vector3(FACE_NORMALS[index])
                .normalize_or_zero();
            FaceGeometry {
                index,
                corners: quad,
                uv,
                normal,
            }
        });
        CubeGeometry {
            node_id: node.id,
            name: node.name.clone(),
            visible: node.visible,
            export: node.export,
            corners,
            faces,
            matrix,
            parent_matrix: self.parent_world_matrix(node.id),
        }
    }

    pub fn scene(&self) -> ModelScene {
        let mut cubes = Vec::new();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for node in &self.model.nodes {
            let Some(cube) = node.kind.cube() else {
                continue;
            };
            let geometry = self.cube(node, cube);
            if node.visible {
                for corner in geometry.corners {
                    min = min.min(corner);
                    max = max.max(corner);
                }
            }
            cubes.push(geometry);
        }
        if !min.is_finite() || !max.is_finite() || min.x > max.x {
            min = Vec3::splat(0.0);
            max = Vec3::splat(16.0);
        }
        ModelScene {
            cubes,
            bounds_min: min,
            bounds_max: max,
            profile: self.profile,
        }
    }

    /// Ray test against visible cubes. Results are ordered nearest first.
    /// Locked nodes are deliberately included; the caller decides whether they
    /// can be selected by the current tool.
    pub fn hit_test(&self, origin: Vec3, direction: Vec3) -> Vec<ModelHit> {
        let direction = direction.normalize_or_zero();
        if direction.length_squared() == 0.0 {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for node in &self.model.nodes {
            if !node.visible {
                continue;
            }
            let Some(cube) = node.kind.cube() else {
                continue;
            };
            let matrix = self.world_matrix(node.id);
            let inverse = matrix.inverse();
            if !inverse.is_finite() {
                continue;
            }
            let local_origin = inverse.transform_point3(origin);
            let local_direction = (inverse * direction.extend(0.0)).truncate();
            let min = Vec3::from_array(cube.from).min(Vec3::from_array(cube.to));
            let max = Vec3::from_array(cube.from).max(Vec3::from_array(cube.to));
            if let Some((t, local_hit, face)) = ray_box(local_origin, local_direction, min, max) {
                let world_t = (matrix.transform_point3(local_hit) - origin)
                    .dot(direction)
                    .max(t.min(0.0));
                // Use world-space distance so nested scaled bones do not bias
                // which face is in front of another.
                let world_t = if world_t > 0.0 { world_t } else { t };
                hits.push(ModelHit {
                    node_id: node.id,
                    face,
                    distance: world_t,
                    world_point: matrix.transform_point3(local_hit),
                    local_point: local_hit,
                });
            }
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits
    }

    pub fn cube_by_face(&self, node_id: Uuid, face: usize) -> Option<FaceGeometry> {
        let node = self.model.node(node_id)?;
        let cube = node.kind.cube()?;
        Some(self.cube(node, cube).faces[face.min(5)].clone())
    }
}

#[derive(Clone, Debug)]
pub struct FaceGeometry {
    pub index: usize,
    /// Bottom-left, bottom-right, top-right, top-left as seen from outside.
    pub corners: [Vec3; 4],
    /// Texture pixel coordinates matching `corners`, top-left texture origin.
    pub uv: [Vec2; 4],
    pub normal: Vec3,
}

#[derive(Clone, Debug)]
pub struct CubeGeometry {
    pub node_id: Uuid,
    pub name: String,
    pub visible: bool,
    pub export: bool,
    pub corners: [Vec3; 8],
    pub faces: [FaceGeometry; 6],
    pub matrix: Mat4,
    pub parent_matrix: Mat4,
}

#[derive(Clone, Debug)]
pub struct ModelScene {
    pub cubes: Vec<CubeGeometry>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub profile: ModelProfile,
}

impl ModelScene {
    pub fn center(&self) -> Vec3 {
        (self.bounds_min + self.bounds_max) * 0.5
    }

    pub fn radius(&self) -> f32 {
        (self.bounds_max - self.bounds_min).length() * 0.5
    }
}

#[derive(Clone, Debug)]
pub struct ModelHit {
    pub node_id: Uuid,
    pub face: usize,
    pub distance: f32,
    pub world_point: Vec3,
    pub local_point: Vec3,
}

/// Rigid transform of one exported cube relative to the model origin. This is
/// the neutral hand-off for runtimes that display bones as separate entities:
/// the geometry inside a part model is centred on `cube.origin`, so a display
/// only needs this pivot translation and rotation.
#[derive(Clone, Copy, Debug)]
pub struct RigPartPose {
    pub node: Uuid,
    pub pivot: Vec3,
    pub rotation: Quat,
}

pub fn rig_part_poses(model: &ModelConfig, poses: &PoseMap) -> Vec<RigPartPose> {
    let evaluator = ModelEvaluator::new(model, ModelProfile::Rigged, poses);
    let mut result = Vec::new();
    for node in &model.nodes {
        let Some(cube) = node.kind.cube() else {
            continue;
        };
        if !node.export {
            continue;
        }
        let matrix = evaluator.world_matrix(node.id);
        let pivot = matrix.transform_point3(Vec3::from_array(cube.origin));
        // Models are rigid. `to_scale_rotation_translation` also works when a
        // parent contains a non-uniform scale, but the runtime compiler must
        // reject scaling because an item_display quaternion cannot carry it.
        let (scale, rotation, _) = matrix.to_scale_rotation_translation();
        if (scale - Vec3::ONE).abs().max_element() > 0.001 {
            continue;
        }
        result.push(RigPartPose {
            node: node.id,
            pivot,
            rotation,
        });
    }
    result
}

fn ray_box(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<(f32, Vec3, usize)> {
    let mut t_min = f32::NEG_INFINITY;
    let mut t_max = f32::INFINITY;
    let mut enter_axis = 0usize;
    let mut enter_sign = 1.0f32;
    for axis in 0..3 {
        let origin = origin[axis];
        let direction = direction[axis];
        if direction.abs() < 1e-7 {
            if origin < min[axis] || origin > max[axis] {
                return None;
            }
            continue;
        }
        let mut t1 = (min[axis] - origin) / direction;
        let mut t2 = (max[axis] - origin) / direction;
        let mut sign = -1.0;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
            sign = 1.0;
        }
        if t1 > t_min {
            t_min = t1;
            enter_axis = axis;
            enter_sign = sign;
        }
        t_max = t_max.min(t2);
        if t_min > t_max {
            return None;
        }
    }
    let t = if t_min > 0.0 {
        t_min
    } else if t_max > 0.0 {
        t_max
    } else {
        return None;
    };
    let point = origin + direction * t;
    // `sign` is -1 when the direction points from the low side toward the box.
    // That is the low face: west, down or north.
    let face = match (enter_axis, enter_sign < 0.0) {
        (0, true) => 3,
        (0, false) => 2,
        (1, true) => 5,
        (1, false) => 4,
        (2, true) => 0,
        (2, false) => 1,
        _ => 0,
    };
    Some((t, point, face))
}

/// Maps a point on a cube face to a pixel coordinate in the texture. Returns
/// fractional texture coordinates; callers floor and bounds-check once.
pub fn face_texture_coordinate(
    cube: &CubeNode,
    face: usize,
    local_point: Vec3,
    texture_width: u32,
    texture_height: u32,
) -> Vec2 {
    let corners = cube_corners(cube);
    let quad = FACE_CORNERS[face.min(5)].map(|index| corners[index]);
    let uv = rotated_uv(
        cube.uv_faces[face.min(5)].rect,
        cube.uv_faces[face.min(5)].rotation,
    );
    let bl = quad[0];
    let br = quad[1];
    let tl = quad[3];
    let ex = br - bl;
    let ey = tl - bl;
    let denom = ex.length_squared() * ey.length_squared() - ex.dot(ey).powi(2);
    if denom.abs() < 1e-8 {
        return uv[0];
    }
    let p = local_point - bl;
    let a = (p.dot(ex) * ey.length_squared() - p.dot(ey) * ex.dot(ey)) / denom;
    let b = (p.dot(ey) * ex.length_squared() - p.dot(ex) * ex.dot(ey)) / denom;
    let value = uv[0] + (uv[1] - uv[0]) * a + (uv[3] - uv[0]) * b;
    Vec2::new(
        value.x.clamp(0.0, texture_width.max(1) as f32),
        value.y.clamp(0.0, texture_height.max(1) as f32),
    )
}

/// Transform a local-space axis or point through a rotation matrix. Kept here
/// so UI tools and exporters share the same convention.
pub fn rotate_vector(rotation: [f32; 3], vector: Vec3) -> Vec3 {
    euler_quat(rotation) * vector
}

pub fn face_name(index: usize) -> &'static str {
    FACE_NAMES[index.min(5)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::types::GroupNode;

    fn fixture() -> ModelConfig {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        let mut bone = ModelNode::group("Arm".into(), None);
        bone.id = Uuid::from_u128(1);
        bone.kind = super::super::types::NodeKind::Group(GroupNode {
            origin: [8.0, 8.0, 8.0],
            rotation: [0.0, 90.0, 0.0],
        });
        let mut cube = ModelNode::cube("Hand".into(), CubeNode::default(), Some(bone.id));
        cube.id = Uuid::from_u128(2);
        if let Some(data) = cube.kind.cube_mut() {
            data.from = [8.0, 0.0, 4.0];
            data.to = [12.0, 4.0, 8.0];
            data.origin = [8.0, 0.0, 4.0];
        }
        model.nodes = vec![bone, cube];
        model
    }

    #[test]
    fn child_cube_follows_bone_pivot() {
        let model = fixture();
        let pose = PoseMap::new();
        let evaluator = ModelEvaluator::new(&model, ModelProfile::Rigged, &pose);
        let node = model.node(Uuid::from_u128(2)).unwrap();
        let geometry = evaluator.cube(node, node.kind.cube().unwrap());
        let center = Vec3::new(10.0, 2.0, 6.0);
        let expected = Vec3::new(8.0, 8.0, 8.0)
            + euler_quat([0.0, 90.0, 0.0]) * (center - Vec3::new(8.0, 8.0, 8.0));
        let actual: Vec3 = geometry.corners.iter().copied().sum::<Vec3>() / 8.0;
        assert!(
            (actual - expected).length() < 0.001,
            "{actual:?} vs {expected:?}"
        );
    }

    #[test]
    fn pose_is_additive_and_does_not_touch_rest_data() {
        let model = fixture();
        let mut poses = PoseMap::new();
        poses.insert(
            Uuid::from_u128(1),
            NodePose {
                rotation: [0.0, -90.0, 0.0],
                position: [0.0; 3],
            },
        );
        let evaluator = ModelEvaluator::new(&model, ModelProfile::Rigged, &poses);
        let node = model.node(Uuid::from_u128(2)).unwrap();
        let geometry = evaluator.cube(node, node.kind.cube().unwrap());
        let center = geometry.corners.iter().copied().sum::<Vec3>() / 8.0;
        assert!((center - Vec3::new(10.0, 2.0, 6.0)).length() < 0.001);
        assert_eq!(
            model
                .node(Uuid::from_u128(1))
                .unwrap()
                .kind
                .group()
                .unwrap()
                .rotation[1],
            90.0
        );
    }

    #[test]
    fn ray_hits_the_actual_rotated_cube_and_reports_a_face() {
        let model = fixture();
        let poses = PoseMap::new();
        let evaluator = ModelEvaluator::new(&model, ModelProfile::Rigged, &poses);
        let hits = evaluator.hit_test(Vec3::new(6.0, 20.0, 6.0), Vec3::new(0.0, -1.0, 0.0));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node_id, Uuid::from_u128(2));
        assert!(hits[0].distance > 0.0);
    }

    #[test]
    fn rotated_uv_keeps_the_rectangle_inside_its_bounds() {
        for rotation in [0, 90, 180, 270] {
            let points = rotated_uv([4.0, 6.0, 8.0, 10.0], rotation);
            for point in points {
                assert!((4.0..=12.0).contains(&point.x));
                assert!((6.0..=16.0).contains(&point.y));
            }
        }
    }

    #[test]
    fn face_texture_coordinate_matches_corners() {
        let cube = CubeNode::default();
        let uv = rotated_uv(cube.uv_faces[0].rect, 0);
        let corners = cube_corners(&cube);
        let quad = FACE_CORNERS[0].map(|i| corners[i]);
        assert!((face_texture_coordinate(&cube, 0, quad[0], 16, 16) - uv[0]).length() < 0.001);
        assert!((face_texture_coordinate(&cube, 0, quad[2], 16, 16) - uv[2]).length() < 0.001);
    }

    #[test]
    fn rig_part_pose_is_the_cube_pivot_and_rotation_after_its_parent_chain() {
        let model = fixture();
        let poses = PoseMap::new();
        let evaluator = ModelEvaluator::new(&model, ModelProfile::Rigged, &poses);
        let cube_node = model.node(Uuid::from_u128(2)).unwrap();
        let cube = cube_node.kind.cube().unwrap();
        let expected_pivot = evaluator
            .world_matrix(cube_node.id)
            .transform_point3(Vec3::from_array(cube.origin));
        let parts = rig_part_poses(&model, &poses);
        assert_eq!(parts.len(), 1);
        let part = &parts[0];
        assert_eq!(part.node, cube_node.id);
        assert!((part.pivot - expected_pivot).length() < 0.001);
        let expected_rotation = euler_quat([0.0, 90.0, 0.0]);
        assert!(part.rotation.dot(expected_rotation).abs() > 0.9999);
    }

    #[test]
    fn rig_part_pose_follows_an_animated_parent_bone() {
        let model = fixture();
        let mut poses = PoseMap::new();
        poses.insert(
            Uuid::from_u128(1),
            NodePose {
                rotation: [0.0, -90.0, 0.0],
                position: [0.0, 4.0, 0.0],
            },
        );
        let part = rig_part_poses(&model, &poses)[0];
        assert!((part.pivot - Vec3::new(8.0, 4.0, 4.0)).length() < 0.001);
        assert!(part.rotation.dot(euler_quat([0.0, 0.0, 0.0])).abs() > 0.9999);
    }
}
