use super::{Atlas, SpecialQuad, FACES, TILE};
use glam::{Quat, Vec3};
use image::{imageops, RgbaImage};

#[derive(Clone, Copy)]
enum SignMount {
    Standing,
    Wall,
    Ceiling,
    WallHanging,
}

impl SignMount {
    fn detect(name: &str) -> Option<(&str, Self)> {
        [
            ("_wall_hanging_sign", Self::WallHanging),
            ("_hanging_sign", Self::Ceiling),
            ("_wall_sign", Self::Wall),
            ("_sign", Self::Standing),
        ]
        .into_iter()
        .find_map(|(suffix, mount)| name.strip_suffix(suffix).map(|wood| (wood, mount)))
    }

    fn hanging(self) -> bool {
        matches!(self, Self::WallHanging | Self::Ceiling)
    }

    fn wall(self) -> bool {
        matches!(self, Self::Wall | Self::WallHanging)
    }
}

impl Atlas {
    pub(super) fn insert_sign_material(&mut self, name: &str, image: &RgbaImage) {
        let hanging = name.starts_with("hanging/");
        let regions = if hanging {
            [
                ("face", [2, 14, 14, 10]),
                ("edge", [2, 12, 14, 2]),
                ("support", [4, 0, 16, 4]),
                ("chain", [0, 6, 3, 6]),
                ("attached", [14, 6, 12, 6]),
            ]
            .as_slice()
        } else {
            [
                ("face", [2, 2, 24, 12]),
                ("edge", [2, 0, 24, 2]),
                ("support", [2, 16, 2, 14]),
            ]
            .as_slice()
        };
        let scale = image.width() / 64;
        if scale == 0 || image.width() != 64 * scale || image.height() != 32 * scale {
            return;
        }
        for &(part, [x, y, width, height]) in regions {
            let region =
                imageops::crop_imm(image, x * scale, y * scale, width * scale, height * scale);
            let tile = imageops::resize(
                &region.to_image(),
                TILE,
                TILE,
                imageops::FilterType::Nearest,
            );
            self.insert(&format!("sign/{name}/{part}"), &tile);
        }
    }

    pub(super) fn sign_quads<'a>(
        &self,
        name: &str,
        property: impl Fn(&str) -> Option<&'a str>,
    ) -> Option<Vec<SpecialQuad>> {
        let (wood, mount) = SignMount::detect(name)?;
        let fallback = self
            .textures
            .get(&format!("{wood}_planks"))
            .or_else(|| self.textures.get("oak_planks"))
            .copied()
            .unwrap_or(0);
        let prefix = if mount.hanging() {
            "sign/hanging/"
        } else {
            "sign/"
        };
        let tile = |part| {
            self.textures
                .get(&format!("{prefix}{wood}/{part}"))
                .copied()
                .unwrap_or(fallback)
        };
        let yaw = if mount.wall() {
            match property("facing") {
                Some("south") => 0.,
                Some("east") => 90.,
                Some("west") => 270.,
                _ => 180.,
            }
        } else {
            // Rotation 0 reads from the south, with 16 steps around the post.
            -22.5
                * f32::from(
                    property("rotation")
                        .and_then(|value| value.parse::<u8>().ok())
                        .unwrap_or(0),
                )
        };
        let origin = Vec3::new(0.5, 0., 0.5);
        let rotation = Quat::from_rotation_y(yaw.to_radians());
        let mut quads = Vec::with_capacity(18);
        let mut cuboid = |min: [f32; 3], max: [f32; 3], tiles: [u32; 2]| {
            for (direction, &(_, corners, shade)) in FACES.iter().enumerate() {
                let texture = if direction >= 4 { tiles[0] } else { tiles[1] };
                quads.push(sign_quad(
                    corners.map(|unit| {
                        let point = Vec3::from_array(std::array::from_fn(|i| {
                            min[i] + (max[i] - min[i]) * unit[i]
                        }));
                        (origin + rotation * point).to_array()
                    }),
                    texture,
                    shade,
                ));
            }
        };
        match mount {
            SignMount::Standing | SignMount::Wall => {
                let (bottom, z) = if mount.wall() {
                    (0.3, -0.4375)
                } else {
                    (0.53, 0.)
                };
                cuboid(
                    [-0.55, bottom, z - 0.047],
                    [0.55, bottom + 0.5, z + 0.047],
                    [tile("face"), tile("edge")],
                );
                if matches!(mount, SignMount::Standing) {
                    cuboid(
                        [-0.042, 0., -0.042],
                        [0.042, 0.53, 0.042],
                        [tile("support"); 2],
                    );
                }
            }
            SignMount::Ceiling | SignMount::WallHanging => {
                cuboid(
                    [-0.42, 0.08, -0.063],
                    [0.42, 0.65, 0.063],
                    [tile("face"), tile("edge")],
                );
                let top = if matches!(mount, SignMount::WallHanging) {
                    cuboid([-0.5, 0.84, -0.105], [0.5, 1., 0.105], [tile("support"); 2]);
                    0.84
                } else {
                    1.
                };
                let attached = property("attached") == Some("true");
                let strips: &[(f32, f32)] = if attached {
                    &[(-0.34, 0.34)]
                } else {
                    &[(-0.34, -0.19), (0.19, 0.34)]
                };
                for &(left, right) in strips {
                    let corners = [
                        [left, 0.65, 0.],
                        [right, 0.65, 0.],
                        [right, top, 0.],
                        [left, top, 0.],
                    ]
                    .map(|point| (origin + rotation * Vec3::from_array(point)).to_array());
                    let texture = tile(if attached { "attached" } else { "chain" });
                    quads.push(sign_quad(corners, texture, 0.86));
                    let [a, b, c, d] = corners;
                    quads.push(sign_quad([b, a, d, c], texture, 0.86));
                }
            }
        }
        Some(quads)
    }
}

fn sign_quad(corners: [[f32; 3]; 4], tile: u32, shade: f32) -> SpecialQuad {
    SpecialQuad {
        tile,
        corners,
        uvs: [[0., 1.], [1., 1.], [1., 0.], [0., 0.]].map(|uv| Atlas::uv(tile, uv)),
        shade,
        cull: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_keep_their_mount_and_orientation_with_fallback_materials() {
        let atlas = Atlas::fallback();
        let standing = atlas
            .special_quads("minecraft:oak_sign[rotation=0]")
            .unwrap();
        assert_eq!(standing.len(), 12);
        let rotated = atlas
            .special_quads("minecraft:oak_sign[rotation=4]")
            .unwrap();
        let span = |quads: &[SpecialQuad], axis: usize| {
            let (min, max) = quads
                .iter()
                .flat_map(|quad| quad.corners)
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), point| {
                    (min.min(point[axis]), max.max(point[axis]))
                });
            max - min
        };
        assert!(span(&standing, 0) > 1. && span(&standing, 2) < 0.1);
        assert!(span(&rotated, 0) < 0.1 && span(&rotated, 2) > 1.);
        let wall = atlas
            .special_quads("minecraft:oak_wall_sign[facing=north]")
            .unwrap();
        assert_eq!(wall.len(), 6);
        assert!(wall
            .iter()
            .flat_map(|quad| quad.corners)
            .all(|point| point[2] >= 0.89));
        assert!(standing
            .iter()
            .chain(&rotated)
            .chain(&wall)
            .all(|quad| quad.tile != 0));
    }

    #[test]
    fn signs_use_wood_specific_materials_from_the_1194_client() {
        let Some(path) = super::super::client_jar_candidates()
            .into_iter()
            .find(|path| path.is_file())
        else {
            return;
        };
        let atlas = Atlas::from_jar(&path).unwrap();
        let uses_face = |block: &str, material: &str| {
            let quads = atlas.special_quads(block).unwrap();
            let slot = atlas.textures[material];
            assert_ne!(slot, 0);
            assert_eq!(quads.iter().filter(|quad| quad.tile == slot).count(), 2);
            quads
        };
        uses_face("minecraft:oak_sign", "sign/oak/face");
        uses_face(
            "minecraft:spruce_wall_sign[facing=east]",
            "sign/spruce/face",
        );
        uses_face(
            "minecraft:warped_wall_hanging_sign[facing=south]",
            "sign/hanging/warped/face",
        );
        for (attached, part, count) in [(true, "attached", 2), (false, "chain", 4)] {
            let quads = uses_face(
                &format!("minecraft:oak_hanging_sign[attached={attached},rotation=8]"),
                "sign/hanging/oak/face",
            );
            let tile = atlas.textures[&format!("sign/hanging/oak/{part}")];
            assert_eq!(quads.iter().filter(|quad| quad.tile == tile).count(), count);
        }
    }
}
