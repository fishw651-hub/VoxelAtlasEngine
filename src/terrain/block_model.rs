use super::{json_vec3, split_state, Atlas, SpecialQuad, FACES};
use crate::minecraft::vanilla_block;
use glam::{Quat, Vec3};
use serde_json::Value;
use std::collections::HashMap;

const DIRECTIONS: [&str; 6] = ["east", "west", "up", "down", "south", "north"];

impl Atlas {
    pub fn special_quads(&self, block: &str) -> Option<Vec<SpecialQuad>> {
        let (name, overrides) = split_state(block);
        let defaults = vanilla_block(name).map(|block| &block.state);
        let property = |key: &str| {
            overrides
                .iter()
                .find_map(|(name, value)| (*name == key).then_some(*value))
                .or_else(|| defaults?.get(key).map(String::as_str))
        };
        if let Some(quads) = self.sign_quads(name, property) {
            return Some(quads);
        }
        let state = self.blockstates.get(name)?;
        let mut quads = Vec::new();
        if let Some(variants) = state["variants"].as_object() {
            if let Some((_, model)) = variants.iter().find(|(key, _)| {
                key.is_empty()
                    || key.split(',').all(|part| {
                        part.split_once('=')
                            .is_some_and(|(key, value)| property(key) == Some(value))
                    })
            }) {
                self.append_model(model, &mut quads);
            }
        }
        if let Some(parts) = state["multipart"].as_array() {
            for part in parts {
                if part
                    .get("when")
                    .is_none_or(|when| condition_matches(when, &property))
                {
                    self.append_model(&part["apply"], &mut quads);
                }
            }
        }
        (!quads.is_empty()).then_some(quads)
    }

    fn append_model(&self, variant: &Value, quads: &mut Vec<SpecialQuad>) {
        // Weighted variants differ cosmetically. The first entry gives a stable preview.
        let variant = variant
            .as_array()
            .and_then(|variants| variants.first())
            .unwrap_or(variant);
        let Some(mut model) = variant["model"].as_str() else {
            return;
        };
        let mut elements = None;
        let mut textures = HashMap::new();
        for _ in 0..16 {
            let Some(data) = self.models.get(block_asset(model)) else {
                break;
            };
            elements = elements.or_else(|| data["elements"].as_array());
            if let Some(entries) = data["textures"].as_object() {
                for (key, value) in entries {
                    if let Some(path) = value.as_str() {
                        textures.entry(key.as_str()).or_insert(path);
                    }
                }
            }
            let Some(parent) = data["parent"].as_str() else {
                break;
            };
            model = parent;
        }
        let Some(elements) = elements else { return };
        let x = variant["x"].as_f64().unwrap_or_default() as f32;
        let y = variant["y"].as_f64().unwrap_or_default() as f32;
        let rotation =
            Quat::from_rotation_y(-y.to_radians()) * Quat::from_rotation_x(-x.to_radians());
        let uv_lock = variant["uvlock"].as_bool().unwrap_or_default();
        for element in elements {
            let Some(from) = json_vec3(element.get("from")) else {
                continue;
            };
            let Some(to) = json_vec3(element.get("to")) else {
                continue;
            };
            let Some(faces) = element["faces"].as_object() else {
                continue;
            };
            let transform = element_rotation(element.get("rotation"));
            for (name, face) in faces {
                let Some(direction) = direction(name) else {
                    continue;
                };
                let Some(texture) = face["texture"]
                    .as_str()
                    .and_then(|key| resolve_texture(key, &textures))
                else {
                    continue;
                };
                let tile = self
                    .textures
                    .get(block_asset(texture))
                    .copied()
                    .unwrap_or(0);
                let uv = face["uv"]
                    .as_array()
                    .filter(|values| values.len() == 4 && values.iter().all(Value::is_number))
                    .map(|values| std::array::from_fn(|i| values[i].as_f64().unwrap() as f32))
                    .unwrap_or_else(|| default_uv(direction, from, to));
                let [u1, v1, u2, v2] = uv.map(|value| value / 16.);
                let mut uvs = [[u1, v2], [u2, v2], [u2, v1], [u1, v1]];
                let turns = face["rotation"].as_u64().unwrap_or_default() / 90;
                uvs.rotate_left((turns % 4) as usize);
                let (normal, unit_corners, _) = FACES[direction];
                let rotated_face = rotated_direction(rotation, direction);
                if uv_lock && (x != 0. || y != 0.) {
                    let first_corner =
                        rotate_around_center(rotation, Vec3::from_array(unit_corners[0]));
                    if let Some(index) = FACES[rotated_face].1.iter().position(|&corner| {
                        first_corner.distance_squared(Vec3::from_array(corner)) < 1e-5
                    }) {
                        uvs.rotate_left(index);
                    }
                }
                let corners = unit_corners.map(|corner| {
                    let point = Vec3::from_array(std::array::from_fn(|axis| {
                        from[axis] + (to[axis] - from[axis]) * corner[axis]
                    }));
                    rotate_around_center(rotation, transform.point(point) / 16.).to_array()
                });
                let shade = if element["shade"] == false {
                    1.
                } else {
                    FACES[closest_direction(
                        rotation * transform.rotation * Vec3::from_array(normal.map(|v| v as f32)),
                    )]
                    .2
                };
                let cull = face["cullface"]
                    .as_str()
                    .and_then(self::direction)
                    .map(|direction| rotated_direction(rotation, direction));
                quads.push(SpecialQuad {
                    tile,
                    corners,
                    uvs: uvs.map(|uv| Atlas::uv(tile, uv)),
                    shade,
                    cull,
                });
            }
        }
    }
}

fn block_asset(path: &str) -> &str {
    let path = path.strip_prefix("minecraft:").unwrap_or(path);
    path.strip_prefix("block/").unwrap_or(path)
}

fn resolve_texture<'a>(mut key: &'a str, textures: &HashMap<&str, &'a str>) -> Option<&'a str> {
    for _ in 0..16 {
        let Some(reference) = key.strip_prefix('#') else {
            return Some(key);
        };
        key = textures.get(reference)?;
    }
    None
}

fn condition_matches<'a>(condition: &Value, property: &impl Fn(&str) -> Option<&'a str>) -> bool {
    condition.as_object().is_some_and(|conditions| {
        conditions.iter().all(|(key, value)| match key.as_str() {
            "OR" => value
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|node| condition_matches(node, property))),
            "AND" => value
                .as_array()
                .is_some_and(|nodes| nodes.iter().all(|node| condition_matches(node, property))),
            _ => property(key)
                .zip(value.as_str())
                .is_some_and(|(actual, expected)| {
                    if let Some(excluded) = expected.strip_prefix('!') {
                        !excluded.split('|').any(|value| value == actual)
                    } else {
                        expected.split('|').any(|value| value == actual)
                    }
                }),
        })
    })
}

pub(super) fn collect_conditions(
    condition: &Value,
    properties: &mut HashMap<String, std::collections::HashSet<String>>,
) {
    let Some(conditions) = condition.as_object() else {
        return;
    };
    for (name, value) in conditions {
        if let Some(nodes) = value.as_array() {
            for node in nodes {
                collect_conditions(node, properties);
            }
        } else if let Some(values) = value.as_str() {
            properties
                .entry(name.clone())
                .or_default()
                .extend(values.trim_start_matches('!').split('|').map(str::to_owned));
        }
    }
}

fn direction(name: &str) -> Option<usize> {
    DIRECTIONS.iter().position(|direction| *direction == name)
}

fn closest_direction(normal: Vec3) -> usize {
    FACES
        .iter()
        .enumerate()
        .max_by(|(_, (a, _, _)), (_, (b, _, _))| {
            normal
                .dot(Vec3::from_array(a.map(|v| v as f32)))
                .total_cmp(&normal.dot(Vec3::from_array(b.map(|v| v as f32))))
        })
        .map(|(index, _)| index)
        .unwrap()
}

fn rotated_direction(rotation: Quat, direction: usize) -> usize {
    closest_direction(rotation * Vec3::from_array(FACES[direction].0.map(|v| v as f32)))
}

fn rotate_around_center(rotation: Quat, point: Vec3) -> Vec3 {
    let center = Vec3::splat(0.5);
    center + rotation * (point - center)
}

fn default_uv(direction: usize, [x1, y1, z1]: [f32; 3], [x2, y2, z2]: [f32; 3]) -> [f32; 4] {
    match direction {
        0 => [16. - z2, 16. - y2, 16. - z1, 16. - y1],
        1 => [z1, 16. - y2, z2, 16. - y1],
        2 => [x1, z1, x2, z2],
        3 => [x1, 16. - z2, x2, 16. - z1],
        4 => [x1, 16. - y2, x2, 16. - y1],
        5 => [16. - x2, 16. - y2, 16. - x1, 16. - y1],
        _ => unreachable!(),
    }
}

struct ElementRotation {
    origin: Vec3,
    rotation: Quat,
    scale: Vec3,
}

impl ElementRotation {
    fn point(&self, point: Vec3) -> Vec3 {
        self.origin + (self.rotation * (point - self.origin)) * self.scale
    }
}

fn element_rotation(definition: Option<&Value>) -> ElementRotation {
    let origin = definition.and_then(|value| json_vec3(value.get("origin")));
    let axis = match definition.and_then(|value| value["axis"].as_str()) {
        Some("x") => Vec3::X,
        Some("z") => Vec3::Z,
        _ => Vec3::Y,
    };
    let angle = (definition
        .and_then(|value| value["angle"].as_f64())
        .unwrap_or_default() as f32)
        .to_radians();
    let rescale = definition.is_some_and(|value| value["rescale"] == true);
    let scale = if rescale {
        axis + (Vec3::ONE - axis) / angle.cos()
    } else {
        Vec3::ONE
    };
    ElementRotation {
        origin: Vec3::from_array(origin.unwrap_or([8.; 3])),
        rotation: Quat::from_axis_angle(axis, angle),
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_blocks_follow_the_1194_models() {
        let Some(path) = super::super::client_jar_candidates()
            .into_iter()
            .find(|path| path.is_file())
        else {
            return;
        };
        let atlas = Atlas::from_jar(&path).unwrap();
        let quads = |block: &str| {
            atlas
                .special_quads(block)
                .unwrap_or_else(|| panic!("{block}"))
        };
        let cake = quads("minecraft:cake");
        assert_eq!(cake.len(), 6);
        assert!(cake
            .iter()
            .flat_map(|quad| quad.corners)
            .all(|point| point[1] <= 0.5));
        let bitten = quads("minecraft:cake[bites=4]");
        assert!(bitten
            .iter()
            .flat_map(|quad| quad.corners)
            .all(|point| point[0] >= 9. / 16.));
        let brewing_stand = quads("minecraft:brewing_stand");
        let with_bottle = quads("minecraft:brewing_stand[has_bottle_0=true]");
        assert!(brewing_stand.len() > 24);
        assert!(brewing_stand
            .iter()
            .chain(&with_bottle)
            .all(|quad| quad.tile != 0));
        assert!(
            brewing_stand
                .iter()
                .zip(&with_bottle)
                .any(|(a, b)| a.uvs != b.uvs)
                || brewing_stand.len() != with_bottle.len()
        );
        let cobweb = quads("minecraft:cobweb");
        assert_eq!(cobweb.len(), 4);
        for quad in cobweb {
            let [a, b, _, _] = quad.corners;
            assert!((a[0] - b[0]).abs() > 0.5 && (a[2] - b[2]).abs() > 0.5);
        }
        let ladder = quads("minecraft:ladder[facing=east]");
        assert_eq!(ladder.len(), 2);
        assert!(ladder
            .iter()
            .flat_map(|quad| quad.corners)
            .all(|point| (point[0] - 0.05).abs() < 1e-5));
        for (id, height) in [
            ("enchanting_table", 12. / 16.),
            ("end_portal_frame", 13. / 16.),
        ] {
            assert!(quads(id)
                .iter()
                .flat_map(|quad| quad.corners)
                .all(|point| point[1] <= height));
        }
        assert!(quads("minecraft:end_portal_frame[eye=true]").len() > 6);
    }

    #[test]
    fn multipart_conditions_support_nested_groups_and_multiple_values() {
        let condition = serde_json::json!({"OR":[
            {"AND":[{"facing":"east|west"}, {"powered":"true"}]},
            {"waterlogged":"true"}
        ]});
        let value = |key: &str| match key {
            "facing" => Some("east"),
            "powered" => Some("true"),
            _ => Some("false"),
        };
        assert!(condition_matches(&condition, &value));
        assert!(!condition_matches(&condition, &|_| Some("false")));
        let mut properties = HashMap::new();
        collect_conditions(&condition, &mut properties);
        assert_eq!(
            properties["facing"],
            ["east".to_owned(), "west".to_owned()].into()
        );
    }
}
