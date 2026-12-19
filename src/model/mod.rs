//! Pure model-domain types and evaluation shared by the editor, importers,
//! exporters and the data-pack compiler. Nothing in this module depends on egui.

mod eval;
mod export;
mod types;

pub use eval::{
    cube_corners, euler_quat, face_name, face_texture_coordinate, local_node_matrix, node_role,
    pivot_matrix, rig_part_poses, rotated_uv, CubeGeometry, FaceGeometry, ModelEvaluator, ModelHit,
    ModelScene, NodePose, NodeRole, PoseMap, RigPartPose, FACE_CORNERS, FACE_NORMALS,
};
pub use export::rig_part_model_json;
pub use export::{
    exportable_cubes, java_model_json, profile_for_kind, validate_model, ModelIssue, Severity,
};
pub use types::{
    CubeNode, FaceUv, GroupNode, ModelConfig, ModelNode, ModelProfile, NodeKind, CUBE_ANGLES,
    FACE_LABELS, FACE_NAMES, MAX_MODEL_CUBES, MAX_TEXTURE_SIZE, MODEL_SCHEMA_VERSION,
};
