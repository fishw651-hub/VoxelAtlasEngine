use super::*;
use crate::project::PlacedBlock;

impl Pack {
    pub(super) fn placed_blocks(&mut self, meta: &Meta) -> Result<()> {
        let mut tick = String::from("tag @e[tag=va_block_rule] add va_block_stale\n");
        let mut positions = HashSet::new();
        for placed in &meta.placed_blocks {
            let [x, y, z] = placed.position;
            ensure!(positions.insert(placed.position), "存在重复的方块属性坐标");
            ensure!(
                (minecraft::MIN_Y..=minecraft::MAX_Y).contains(&y)
                    && x.abs_diff(0) <= 29_999_984
                    && z.abs_diff(0) <= 29_999_984,
                "方块属性坐标超出世界范围"
            );
            let root = format!("placed_blocks/{}", placed.id);
            tick.push_str(&format!(
                "execute positioned {x} {y} {z} if loaded ~ ~ ~ run function voxel_atlas:{root}/tick\n"
            ));
            self.placed_block(placed, &root)?;
        }
        tick.push_str(concat!(
            "execute as @e[tag=va_block_output,tag=va_block_stale] at @s if block ~ ~ ~ minecraft:redstone_block run setblock ~ ~ ~ minecraft:air\n",
            "kill @e[tag=va_block_rule,tag=va_block_stale]\n",
        ));
        self.function("placed_blocks/tick", tick);
        Ok(())
    }

    fn placed_block(&mut self, placed: &PlacedBlock, root: &str) -> Result<()> {
        let rules = &placed.rules;
        let state = &placed.state;
        let name = minecraft::block_name(state);
        let block = minecraft::vanilla_block(name).context("方块属性需要原版方块 ID")?;
        ensure!(!minecraft::is_air(name), "空气无法设置方块属性");
        let model = block_state_tag(state)?;
        let tool_ids: BTreeSet<_> = rules
            .mining_items
            .split([',', '，', ' ', '\t'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect();
        for item in &tool_ids {
            ensure!(
                valid_identifier(item),
                "挖掘工具需要完整的物品 ID，例如 minecraft:iron_pickaxe"
            );
        }
        if let Some(hardness) = rules.hardness {
            ensure!(
                (0. ..=1000.).contains(&hardness),
                "自定义硬度必须在 0 至 1000 之间"
            );
        }
        let native_falling = is_falling(name);
        let simulatable = crate::project::can_simulate_block(state);
        let needs_proxy = simulatable
            && (rules.hardness.is_some()
                || rules.diggable == Some(false)
                || (rules.diggable == Some(true) && !block.diggable)
                || !tool_ids.is_empty()
                || (native_falling && rules.gravity == Some(false)));
        let behavior_tag = format!("va_rule_{}", placed.id.simple());
        let model_at = format!("@e[type=minecraft:block_display,tag={behavior_tag},distance=..2]");
        let hit_at =
            format!("@e[type=minecraft:interaction,tag={behavior_tag},distance=..2,limit=1]");
        let tags = format!("[\"va_block_rule\",\"{behavior_tag}\"]");
        let mut tick = String::new();
        if needs_proxy {
            let mut install = format!(
                "setblock ~ ~ ~ minecraft:barrier\nsummon minecraft:block_display ~-0.5 ~ ~-0.5 {{block_state:{model},Tags:{tags}}}\n"
            );
            if rules.diggable != Some(false) && (block.diggable || rules.diggable == Some(true)) {
                install.push_str(&format!(
                    "summon minecraft:interaction ~ ~-0.021 ~ {{width:1.042f,height:1.042f,response:1b,Tags:{tags}}}\n"
                ));
                let hits = rules
                    .hardness
                    .unwrap_or(block.hardness.max(0.))
                    .ceil()
                    .max(1.) as u32;
                let mut attack = String::new();
                if tool_ids.is_empty() {
                    attack.push_str(&format!(
                        "scoreboard players add {hit_at} va_block_hits 1\n"
                    ));
                } else {
                    for tool in tool_ids {
                        attack.push_str(&format!(
                            "execute if entity @s[nbt={{SelectedItem:{{id:\"{tool}\"}}}}] run scoreboard players add {hit_at} va_block_hits 1\n"
                        ));
                    }
                }
                let [x, y, z] = placed.position;
                attack.push_str(&format!("execute if score {hit_at} va_block_hits matches {hits}.. run function voxel_atlas:{root}/break\n"));
                self.function(&format!("{root}/attack"), attack);
                self.function(&format!("{root}/break"), format!(
                    "setblock {x} {y} {z} {state}\n\
                     execute if entity @s[gamemode=!creative] run loot spawn ~ ~ ~ mine {x} {y} {z} mainhand\n\
                     setblock {x} {y} {z} minecraft:air\n\
                     kill {model_at}\nkill {hit_at}\n"
                ));
                tick.push_str(&format!(
                    "execute if block ~ ~ ~ minecraft:barrier as {hit_at} if data entity @s attack on attacker if entity @s[type=minecraft:player] run function voxel_atlas:{root}/attack\n\
                     execute as {hit_at} if data entity @s attack run data remove entity @s attack\n"
                ));
            }
            self.function(&format!("{root}/install"), install);
            tick.push_str(&format!(
                "execute if block ~ ~ ~ {state} unless entity {model_at} run function voxel_atlas:{root}/install\n"
            ));
            tick.push_str(&format!(
                "execute if block ~ ~ ~ minecraft:barrier run tag @e[tag={behavior_tag},distance=..2] remove va_block_stale\n"
            ));
        }
        let active = format!("if block ~ ~ ~ {name}");
        let proxy = format!("if block ~ ~ ~ minecraft:barrier if entity {model_at}");
        if simulatable
            && rules.gravity == Some(true)
            && !native_falling
            && placed.position[1] > minecraft::MIN_Y
        {
            self.function(&format!("{root}/fall"), format!(
                "setblock ~ ~ ~ minecraft:air\nsummon minecraft:falling_block ~ ~ ~ {{BlockState:{model},Time:1,DropItem:1b}}\n"
            ));
            for air in ["air", "cave_air", "void_air"] {
                tick.push_str(&format!(
                    "execute {active} if block ~ ~-1 ~ minecraft:{air} run function voxel_atlas:{root}/fall\n"
                ));
                if needs_proxy {
                    tick.push_str(&format!(
                        "execute {proxy} if block ~ ~-1 ~ minecraft:{air} run function voxel_atlas:{root}/fall\n"
                    ));
                }
            }
        }
        if let Some(face) = rules.redstone {
            let [dx, dy, dz] = face.offset();
            let [x, y, z] = placed.position;
            ensure!(
                (minecraft::MIN_Y..=minecraft::MAX_Y).contains(&(y + dy))
                    && (x + dx).abs_diff(0) <= 29_999_984
                    && (z + dz).abs_diff(0) <= 29_999_984,
                "红石输出位置超出世界范围"
            );
            let output = format!("va_output_{}", placed.id.simple());
            let marker = format!("@e[type=minecraft:marker,tag={output},distance=..0.3]");
            self.function(&format!("{root}/output"), format!(
                "execute if block ~ ~ ~ minecraft:redstone_block run tag {marker} remove va_block_stale\n\
                 execute if block ~ ~ ~ minecraft:air unless entity {marker} run function voxel_atlas:{root}/power\n"
            ));
            self.function(&format!("{root}/power"), format!(
                "setblock ~ ~ ~ minecraft:redstone_block\n\
                 summon minecraft:marker ~ ~ ~ {{Tags:[\"va_block_rule\",\"va_block_output\",\"{output}\"]}}\n"
            ));
            for source in [Some(active.as_str()), needs_proxy.then_some(proxy.as_str())]
                .into_iter()
                .flatten()
            {
                tick.push_str(&format!(
                    "execute {source} positioned ~{dx} ~{dy} ~{dz} if loaded ~ ~ ~ run function voxel_atlas:{root}/output\n"
                ));
            }
        }
        self.function(&format!("{root}/tick"), tick);
        Ok(())
    }
}

fn block_state_tag(state: &str) -> Result<String> {
    use fastnbt::Value;
    let Value::Compound(mut tag) = minecraft::palette_tag(state)? else {
        unreachable!()
    };
    let Some(Value::String(name)) = tag.remove("Name") else {
        unreachable!()
    };
    let mut result = format!("{{Name:\"{name}\"");
    if let Some(Value::Compound(properties)) = tag.remove("Properties") {
        let mut values: Vec<_> = properties
            .into_iter()
            .filter_map(|(key, value)| {
                if let Value::String(value) = value {
                    Some(format!("{key}:\"{value}\""))
                } else {
                    None
                }
            })
            .collect();
        values.sort_unstable();
        result.push_str(&format!(",Properties:{{{}}}", values.join(",")));
    }
    result.push('}');
    Ok(result)
}
