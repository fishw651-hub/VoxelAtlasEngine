use super::*;
use crate::project::{DecorationContent, Face, PAINTINGS};
use sha1::{Digest, Sha1};

const STORAGE: &str = "voxel_atlas:decorations";

impl Pack {
    pub(super) fn decorations(&mut self, meta: &Meta, data: &Path) -> Result<()> {
        if meta
            .decorations
            .iter()
            .any(|decoration| matches!(decoration.content, DecorationContent::MapArt { .. }))
        {
            self.map_art = crate::project::map_art::MapFiles::read(data)?;
        }
        let mut tick = String::from("tag @e[tag=va_decoration] add va_decoration_stale\n");
        let mut ids = HashSet::new();
        let mut locations = HashSet::new();
        for decoration in &meta.decorations {
            let id = decoration.id;
            let [x, y, z] = decoration.position;
            ensure!(
                ids.insert(id) && locations.insert((decoration.position, decoration.face)),
                "地图包含重复的装饰"
            );
            ensure!(
                (minecraft::MIN_Y..=minecraft::MAX_Y).contains(&y)
                    && x.abs_diff(0) <= 29_999_984
                    && z.abs_diff(0) <= 29_999_984,
                "装饰的位置超出了世界范围"
            );
            let tag = format!("va_decoration_{}", id.simple());
            let key = format!("d_{}", id.simple());
            let function = format!("decorations/{id}/apply");
            let mut body = String::new();
            let mut condition = String::new();
            match &decoration.content {
                DecorationContent::Sign { block, lines } => {
                    ensure!(
                        decoration.face.is_none()
                            && valid_identifier(block)
                            && block.starts_with("minecraft:")
                            && block.ends_with("_sign")
                            && minecraft::vanilla_block(block).is_some(),
                        "告示牌类型无效"
                    );
                    let fields = lines
                        .iter()
                        .enumerate()
                        .filter_map(|(i, line)| {
                            let value =
                                snbt_string(&crate::project::component(line.as_ref()?).to_string());
                            Some(format!("Text{}:{value}", i + 1))
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    condition.push_str(&format!(
                        " if block ~ ~ ~ {block} if data block ~ ~ ~ Text1"
                    ));
                    body.push_str(&format!("data merge block ~ ~ ~ {{{fields}}}\n"));
                }
                content => {
                    let face = decoration.face.context("展示框或画缺少放置方向")?;
                    let [sx, sy, sz] = decoration.support();
                    ensure!(
                        (minecraft::MIN_Y..=minecraft::MAX_Y).contains(&sy),
                        "装饰的支撑方块超出了世界高度"
                    );
                    condition.push_str(&format!(" if loaded {sx} {sy} {sz}"));
                    for air in ["air", "cave_air", "void_air"] {
                        condition
                            .push_str(&format!(" unless block {sx} {sy} {sz} minecraft:{air}"));
                    }
                    tick.push_str(&format!("tag @e[tag={tag}] remove va_decoration_stale\n"));
                    body.push_str(&format!("kill @e[tag={tag}]\n"));
                    let mount =
                        format!("TileX:{x},TileY:{y},TileZ:{z},Tags:[\"{tag}\",\"va_decoration\"]");
                    match content {
                        DecorationContent::ItemFrame {
                            item,
                            invisible,
                            allow_take,
                        } => {
                            let item = item.trim();
                            let item = if item.is_empty() || item == "minecraft:air" {
                                String::new()
                            } else {
                                ensure!(valid_identifier(item), "展示框物品需要完整的资源 ID");
                                format!(",Item:{{id:\"{item}\",Count:1b}}")
                            };
                            body.push_str(&item_frame(
                                &mount,
                                face,
                                *invisible,
                                *allow_take,
                                &item,
                            ));
                        }
                        DecorationContent::Painting { variant } => {
                            let facing = face.painting().context("画只能挂在墙面")?;
                            let size = PAINTINGS
                                .iter()
                                .find(|(id, _, _)| *id == variant)
                                .context("原版画类型无效")?
                                .2;
                            for ([x, y, z], [support_x, support_y, support_z]) in
                                decoration.painting_cells(size)
                            {
                                ensure!(
                                    (minecraft::MIN_Y..=minecraft::MAX_Y).contains(&y),
                                    "画作超出世界高度"
                                );
                                condition.push_str(&format!(" if loaded {x} {y} {z} if loaded {support_x} {support_y} {support_z} if block {x} {y} {z} #voxel_atlas:painting_air"));
                                condition.push_str(&format!(" unless block {support_x} {support_y} {support_z} #voxel_atlas:painting_air"));
                            }
                            body.push_str(&format!(
                                "summon minecraft:painting ~ ~ ~ {{{mount},facing:{facing}b,variant:\"minecraft:{variant}\"}}\n"
                            ));
                        }
                        DecorationContent::MapArt { colors } => {
                            ensure!(face.painting().is_some(), "地图画只能挂在墙面");
                            let map = self.map_art.add(id, decoration.position, colors)?;
                            body.push_str(&item_frame(
                                &mount,
                                face,
                                true,
                                false,
                                &format!(
                                ",Item:{{id:\"minecraft:filled_map\",Count:1b,tag:{{map:{map}}}}}"
                            ),
                            ));
                        }
                        DecorationContent::Sign { .. } => unreachable!(),
                    }
                }
            }
            let revision = format!("{:x}", Sha1::digest(body.as_bytes()));
            let record = format!("{{revision:\"{revision}\"}}");
            tick.push_str(&format!(
                "execute positioned {x} {y} {z} if loaded ~ ~ ~{condition} unless data storage {STORAGE} {key}{record} run function voxel_atlas:{function}\n"
            ));
            if matches!(decoration.content, DecorationContent::Painting { .. }) {
                tick.push_str(&format!("execute positioned {x} {y} {z} if loaded ~ ~ ~{condition} if data storage {STORAGE} {key}{record} unless entity @e[type=minecraft:painting,tag={tag},distance=..5] run function voxel_atlas:{function}\n"));
            }
            if decoration.face.is_some() {
                body.push_str(&format!(
                    "execute if entity @e[tag={tag},distance=..5] run "
                ));
            }
            body.push_str(&format!(
                "data modify storage {STORAGE} {key} set value {record}\n"
            ));
            self.function(&function, body);
        }
        tick.push_str("kill @e[tag=va_decoration,tag=va_decoration_stale]\n");
        self.function("decorations/tick", tick);
        if meta
            .decorations
            .iter()
            .any(|decoration| matches!(decoration.content, DecorationContent::Painting { .. }))
        {
            self.data_json(
                "data/voxel_atlas/tags/blocks/painting_air.json",
                &json!({
                    "values": ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
                }),
            )?;
        }
        Ok(())
    }
}

fn item_frame(mount: &str, face: Face, invisible: bool, allow_take: bool, item: &str) -> String {
    let facing = face.item_frame();
    let invisible = u8::from(invisible);
    let fixed = u8::from(!allow_take);
    format!(
        "summon minecraft:item_frame ~ ~ ~ {{{mount},Facing:{facing}b,Invisible:{invisible}b,Fixed:{fixed}b{item}}}\n"
    )
}
