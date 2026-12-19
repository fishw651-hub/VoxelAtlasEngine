use super::*;
use crate::project::{
    vanilla_items, ItemConfig, ItemType, VanillaItem, VanillaUse, ITEM_TEXTURE_SIZE,
};

const EVENT: &str = "va_item_event";
const TIMER: &str = "va_item_time";
const ACTIVE: &str = "va_item_active";
const COOLDOWN: &str = "va_item_cool";
const RAY: &str = "va_item_ray";

pub(super) const CARRIERS: &[&str] = &[
    "paper",
    "bucket",
    "carrot_on_a_stick",
    "wooden_sword",
    "dried_kelp",
    "honey_bottle",
    "mushroom_stew",
];

impl Pack {
    pub(super) fn items(&mut self, meta: &Meta) -> Result<()> {
        let mut names = HashMap::new();
        let mut models = HashSet::new();
        for entry in meta.entries.iter().filter(|entry| entry.kind == Kind::Item) {
            if entry
                .item
                .as_ref()
                .is_some_and(|item| item.vanilla.is_some())
            {
                continue;
            }
            let id = entry.identifier.trim();
            if !id.is_empty() {
                ensure!(
                    valid_identifier(id)
                        && id
                            .split([':', '/'])
                            .all(|part| !matches!(part, "" | "." | "..") && !part.ends_with('.')),
                    "“{}”的物品 ID 需要命名空间，例如 voxel_atlas:amulet",
                    entry.name
                );
                ensure!(names.insert(id, entry).is_none(), "重复的物品 ID {id}");
            }
            ensure!(
                models.insert(model_number(entry.id)),
                "“{}”的物品模型编号重复",
                entry.name
            );
        }
        let mut delays = String::new();
        let mut clicks = String::new();
        let mut sneak = String::new();
        let mut has_items = false;
        let mut ray = false;
        let mut vanilla_load = String::new();
        let mut vanilla_tick = String::new();
        for entry in meta.entries.iter().filter(|entry| entry.kind == Kind::Item) {
            let default = ItemConfig::default();
            let item = entry.item.as_ref().unwrap_or(&default);
            if let Some(vanilla) = &item.vanilla {
                self.vanilla_item(
                    meta,
                    entry,
                    item,
                    vanilla,
                    &mut vanilla_load,
                    &mut vanilla_tick,
                )?;
                continue;
            }
            has_items = true;
            let id = entry.id;
            let root = format!("items/{id}");
            let carrier = item.carrier();
            let model = model_number(id);
            let nbt = format!("{{VAItem:\"{}\"}}", id.simple());
            let mut source = if entry.script.trim().is_empty() {
                String::new()
            } else {
                format!("function voxel_atlas:scripts/{id}/main\n")
            };
            source.push_str(&behavior_call(entry.behavior));
            validate(entry, item)?;
            self.item_texture(entry, item, model, carrier, entry.model.enabled)?;

            let mut tags = vec![
                format!("CustomModelData:{model}"),
                format!("VAItem:\"{}\"", id.simple()),
            ];
            if let Some(id) = entry.identifier.trim().split_once(':') {
                tags.push(format!("VAItemId:{}", snbt_string(entry.identifier.trim())));
                self.function(
                    &format!("items/give/{}/{}", id.0, id.1),
                    format!("function voxel_atlas:{root}/give\n"),
                );
            }
            if let Some(name) = item
                .display_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            {
                tags.push(format!(
                    "display:{{Name:{}}}",
                    snbt_string(&super::super::component(name).to_string())
                ));
            }
            if matches!(carrier, "wooden_sword" | "carrot_on_a_stick") {
                tags.push("Unbreakable:1b".into());
                tags.push("HideFlags:4".into());
            }
            if carrier == "wooden_sword"
                && (item.melee_damage.is_some() || item.melee_cooldown.is_some())
            {
                let damage = item
                    .melee_damage
                    .map_or(3., |damage| f64::from(damage) - 1.);
                let speed = item
                    .melee_cooldown
                    .map_or(-2.4, |ticks| 20. / f64::from(ticks) - 4.);
                tags.push(format!(
                    "AttributeModifiers:[{{AttributeName:\"minecraft:generic.attack_damage\",Name:\"voxel_atlas.attack_damage\",Amount:{}d,Operation:0,UUID:[I;50454346,0,0,1],Slot:\"mainhand\"}},{{AttributeName:\"minecraft:generic.attack_speed\",Name:\"voxel_atlas.attack_speed\",Amount:{}d,Operation:0,UUID:[I;50454346,0,0,2],Slot:\"mainhand\"}}]",
                    number(damage), number(speed),
                ));
            }
            self.function(
                &format!("{root}/give"),
                format!("give @s minecraft:{carrier}{{{}}} 1\n", tags.join(",")),
            );
            self.function(&format!("{root}/script"), source.clone());
            match item.category {
                Some(ItemType::Consumable) => {
                    let mut use_body = String::new();
                    if let Some(damage) = item.consume_damage {
                        use_body.push_str(&format!(
                            "damage @s {} minecraft:generic\n",
                            number(f64::from(damage))
                        ));
                    }
                    use_body.push_str(&source);
                    self.item_advancement(
                        &root,
                        "consume_item",
                        json!({
                            "item":{"items":[format!("minecraft:{carrier}")],"nbt":nbt}
                        }),
                        use_body,
                    )?;
                }
                Some(ItemType::Melee) if carrier == "wooden_sword" => {
                    if !source.is_empty() {
                        self.item_advancement(&root, "player_hurt_entity", json!({
                            "player":{"equipment":{"mainhand":{"items":["minecraft:wooden_sword"],"nbt":nbt}}}
                        }), source)?;
                    }
                }
                _ if carrier == "carrot_on_a_stick" => {
                    let held = format!(
                        "@s[nbt={{SelectedItem:{{id:\"minecraft:{carrier}\",tag:{nbt}}}}}]"
                    );
                    clicks.push_str(&format!("execute as @a[scores={{{EVENT}=1..}}] at @s if entity {held} run function voxel_atlas:{root}/press\n"));
                    let mut press = source.clone();
                    if item.category == Some(ItemType::Ranged) {
                        let mut fire = String::new();
                        if let Some(ammo) = item
                            .ranged_ammo
                            .as_deref()
                            .map(str::trim)
                            .filter(|ammo| !ammo.is_empty())
                        {
                            let ammo = if let Some(entry) = names.get(ammo) {
                                let ammo_carrier =
                                    entry.item.as_ref().map_or("paper", ItemConfig::carrier);
                                format!(
                                    "minecraft:{ammo_carrier}{{VAItem:\"{}\"}}",
                                    entry.id.simple()
                                )
                            } else {
                                ammo.to_owned()
                            };
                            fire.push_str(&format!(
                                "execute store result score @s {RAY} run clear @s {ammo} 1\n"
                            ));
                        } else {
                            fire.push_str(&format!("scoreboard players set @s {RAY} 1\n"));
                        }
                        fire.push_str(&format!("execute if score @s {RAY} matches 1.. run function voxel_atlas:{root}/shot\n"));
                        let mut shot = String::new();
                        if let Some(damage) = item.ranged_damage {
                            ray = true;
                            self.item_ray(&root, 32., damage);
                            shot.push_str(&format!("function voxel_atlas:{root}/trace\n"));
                        }
                        shot.push_str(&source);
                        self.function(&format!("{root}/shot"), shot);
                        self.function(&format!("{root}/fire"), fire);
                        press = if let Some(duration) = item.ranged_charge {
                            delays.push_str(&format!(
                                "execute as @a[scores={{{ACTIVE}={model},{TIMER}=1..}}] at @s unless entity {held} run scoreboard players set @s {ACTIVE} 0\n\
                                 execute as @a[scores={{{ACTIVE}={model},{TIMER}=0}}] at @s if entity {held} run function voxel_atlas:{root}/fire\n\
                                 scoreboard players set @a[scores={{{ACTIVE}={model},{TIMER}=0}}] {ACTIVE} 0\n"
                            ));
                            self.function(&format!("{root}/charge"), format!(
                                "scoreboard players set @s {TIMER} {duration}\nscoreboard players set @s {ACTIVE} {model}\n"
                            ));
                            format!("execute unless score @s {ACTIVE} matches 1.. run function voxel_atlas:{root}/charge\n")
                        } else {
                            format!("function voxel_atlas:{root}/fire\n")
                        };
                    } else if item.category == Some(ItemType::Melee) {
                        let mut hit = String::new();
                        if let Some(delay) = item.melee_cooldown {
                            hit.push_str(&format!(
                                "scoreboard players set @s {COOLDOWN} {delay}\n"
                            ));
                        }
                        if let (Some(reach), Some(damage)) = (item.melee_reach, item.melee_damage) {
                            ray = true;
                            self.item_ray(&root, reach, damage);
                            hit.push_str(&format!("function voxel_atlas:{root}/trace\n"));
                        }
                        hit.push_str(&source);
                        self.function(&format!("{root}/hit"), hit);
                        press = format!("execute unless score @s {COOLDOWN} matches 1.. run function voxel_atlas:{root}/hit\n");
                    }
                    self.function(&format!("{root}/press"), press);
                }
                _ if !source.is_empty() => {
                    sneak.push_str(&format!(
                        "execute if entity @s[nbt={{SelectedItem:{{id:\"minecraft:{carrier}\",tag:{nbt}}}}}] run function voxel_atlas:{root}/script\n"
                    ));
                }
                _ => {}
            }
        }
        let load = if has_items {
            format!(
                "scoreboard objectives add {EVENT} minecraft.used:minecraft.carrot_on_a_stick\n\
                 scoreboard objectives add {TIMER} dummy\nscoreboard objectives add {ACTIVE} dummy\n\
                 scoreboard objectives add {COOLDOWN} dummy\nscoreboard objectives add {RAY} dummy\n\
                 scoreboard players reset * {ACTIVE}\nscoreboard players reset * {TIMER}\n"
            )
        } else {
            String::new()
        };
        self.function("items/load", load + &vanilla_load);
        let sneak_tick = if sneak.is_empty() {
            ""
        } else {
            self.data_json("data/voxel_atlas/predicates/items/sneaking.json", &json!({
                "condition":"minecraft:entity_properties","entity":"this","predicate":{"flags":{"is_sneaking":true}}
            }))?;
            self.function("items/sneak", format!("tag @s add va_item_sneak\n{sneak}"));
            concat!(
                "execute as @a[tag=va_item_sneak] unless predicate voxel_atlas:items/sneaking run tag @s remove va_item_sneak\n",
                "execute as @a[tag=!va_item_sneak,gamemode=!spectator] at @s if predicate voxel_atlas:items/sneaking run function voxel_atlas:items/sneak\n",
            )
        };
        self.function(
            "items/tick",
            (if has_items {
                format!(
                    "scoreboard players remove @a[scores={{{TIMER}=1..}}] {TIMER} 1\n\
                 scoreboard players remove @a[scores={{{COOLDOWN}=1..}}] {COOLDOWN} 1\n\
                 {delays}{clicks}{sneak_tick}scoreboard players set @a[scores={{{EVENT}=1..}}] {EVENT} 0\n"
                )
            } else {
                String::new()
            }) + &vanilla_tick,
        );
        if ray {
            self.data_json(
                "data/voxel_atlas/tags/blocks/item_ray_pass.json",
                &json!({
                    "values":["minecraft:air","minecraft:cave_air","minecraft:void_air"]
                }),
            )?;
        }
        Ok(())
    }

    fn vanilla_item(
        &mut self,
        meta: &Meta,
        entry: &Entry,
        item: &ItemConfig,
        vanilla: &VanillaItem,
        load: &mut String,
        tick: &mut String,
    ) -> Result<()> {
        let id = entry.id;
        let root = format!("items/{id}");
        let base = vanilla
            .base
            .strip_prefix("minecraft:")
            .unwrap_or(&vanilla.base);
        ensure!(
            vanilla_items().any(|item| item == base),
            "请选择 1.19.4 原版物品「{}」",
            vanilla.base
        );
        let item_id = format!("minecraft:{base}");
        let mut tags = vec![format!("VAItem:\"{}\"", id.simple())];
        let mut display = Vec::new();
        if let Some(name) = item
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            display.push(format!(
                "Name:{}",
                snbt_string(&super::super::component(name).to_string())
            ));
        }
        if !vanilla.lore.trim().is_empty() {
            let lore = vanilla
                .lore
                .lines()
                .map(|line| {
                    snbt_string(
                        &json!({"text":"","italic":false,"extra":text_json(line, None)})
                            .to_string(),
                    )
                })
                .collect::<Vec<_>>();
            display.push(format!("Lore:[{}]", lore.join(",")));
        }
        if !display.is_empty() {
            tags.push(format!("display:{{{}}}", display.join(",")));
        }
        if !vanilla.enchantments.is_empty() {
            let enchantments = vanilla
                .enchantments
                .iter()
                .map(|enchant| {
                    ensure!(
                        valid_identifier(&enchant.id) && enchant.level > 0,
                        "附魔 ID 或等级无效"
                    );
                    Ok(format!("{{id:\"{}\",lvl:{}s}}", enchant.id, enchant.level))
                })
                .collect::<Result<Vec<_>>>()?;
            let key = if base == "enchanted_book" {
                "StoredEnchantments"
            } else {
                "Enchantments"
            };
            tags.push(format!("{key}:[{}]", enchantments.join(",")));
        }
        let raw = nbt_contents(&vanilla.nbt)?;
        if !raw.is_empty() {
            // Structured controls are appended last so their values win for the same key.
            tags.insert(0, raw.to_owned());
        }
        if base == "written_book" {
            if let Some(book) = &vanilla.book {
                book.validate()
                    .with_context(|| format!("“{}”的成书内容无效", entry.name))?;
                tags.push(format!("title:{}", snbt_string(book.title.trim())));
                tags.push(format!("author:{}", snbt_string(book.author.trim())));
                let pages = book
                    .pages
                    .iter()
                    .map(|page| {
                        let component = json!({
                            "text": "",
                            "extra": text_json(page, None)
                        })
                        .to_string();
                        snbt_string(&component)
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                tags.push(format!("pages:[{pages}]"));
                tags.push("generation:0".into());
            }
        }
        self.function(
            &format!("{root}/give"),
            format!("give @s {item_id}{{{}}} 1\n", tags.join(",")),
        );
        let Some(graph) = vanilla.use_graph else {
            return Ok(());
        };
        ensure!(
            meta.entry(graph)
                .is_some_and(|entry| entry.kind == Kind::Script),
            "物品用法引用的逻辑图不存在"
        );
        let action = format!("execute at @s run function voxel_atlas:objects/{graph}\n");
        let nbt = format!("{{VAItem:\"{}\"}}", id.simple());
        let item_match = json!({"items":[item_id],"nbt":nbt});
        let held = format!("nbt={{SelectedItem:{{id:\"{item_id}\",tag:{nbt}}}}}");
        let tag = format!("va_item_{}", id.simple());
        match vanilla.usage {
            VanillaUse::Held => {
                self.function(
                    &format!("{root}/select"),
                    format!("tag @s add {tag}\n{action}"),
                );
                tick.push_str(&format!("tag @a[tag={tag},{}] remove {tag}\nexecute as @a[tag=!{tag},{held}] at @s run function voxel_atlas:{root}/select\n", held.replacen("nbt=", "nbt=!", 1)));
            }
            VanillaUse::Attack => self.item_advancement(
                &root,
                "player_hurt_entity",
                json!({"player":{"equipment":{"mainhand":item_match}}}),
                action,
            )?,
            VanillaUse::Consume => {
                self.item_advancement(&root, "consume_item", json!({"item":item_match}), action)?
            }
            VanillaUse::Use => {
                let objective = format!("vi_{:012x}", id.as_u128() as u64 & 0xffffffffffff);
                load.push_str(&format!(
                    "scoreboard objectives add {objective} minecraft.used:minecraft.{base}\n"
                ));
                self.function(
                    &format!("{root}/use"),
                    format!("scoreboard players set @s {objective} 0\n{action}"),
                );
                tick.push_str(&format!("execute as @a[scores={{{objective}=1..}},{held}] at @s run function voxel_atlas:{root}/use\nscoreboard players set @a[scores={{{objective}=1..}}] {objective} 0\n"));
            }
        }
        Ok(())
    }

    fn item_texture(
        &mut self,
        entry: &Entry,
        item: &ItemConfig,
        model: u32,
        carrier: &str,
        custom_model: bool,
    ) -> Result<()> {
        let id = entry.id;
        if custom_model {
            return Ok(());
        }
        let width = ITEM_TEXTURE_SIZE as u32;
        let path = format!("items/{}", id.simple());
        let pixels: Vec<_> = item.pixels.iter().flatten().copied().collect();
        let image = image::RgbaImage::from_raw(width, width, pixels)
            .context("物品纹理需要 16 × 16 像素")?;
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut png, image::ImageFormat::Png)?;
        self.assets.insert(
            format!("assets/voxel_atlas/textures/item/{path}.png"),
            png.into_inner(),
        );
        let parent = if matches!(item.category, Some(ItemType::Melee | ItemType::Ranged)) {
            "item/handheld"
        } else {
            "item/generated"
        };
        self.assets.insert(format!("assets/voxel_atlas/models/item/{path}.json"),
            serde_json::to_vec(&json!({"parent":format!("minecraft:{parent}"),"textures":{"layer0":format!("voxel_atlas:item/{path}")}}))?);
        let override_value = json!({"predicate":{"custom_model_data":model},"model":format!("voxel_atlas:item/{path}")});
        if carrier == "paper" {
            self.overrides.push(override_value);
        } else {
            self.item_overrides
                .entry(carrier.to_owned())
                .or_default()
                .push(override_value);
        }
        Ok(())
    }

    fn item_advancement(
        &mut self,
        root: &str,
        trigger: &str,
        conditions: Value,
        body: String,
    ) -> Result<()> {
        self.data_json(&format!("data/voxel_atlas/advancements/{root}/use.json"), &json!({
            "criteria":{"use":{"trigger":format!("minecraft:{trigger}"),"conditions":conditions}},
            "rewards":{"function":format!("voxel_atlas:{root}/use")}
        }))?;
        self.function(
            &format!("{root}/use"),
            format!("advancement revoke @s only voxel_atlas:{root}/use\n{body}"),
        );
        Ok(())
    }

    fn item_ray(&mut self, root: &str, reach: f32, damage: f32) {
        let steps = (reach * 4.).ceil() as u32;
        self.function(&format!("{root}/trace"), format!(
            "tag @s add va_item_shooter\nscoreboard players set #step {RAY} {steps}\nscoreboard players set #hit {RAY} 0\n\
             execute anchored eyes positioned ^ ^ ^ anchored feet run function voxel_atlas:{root}/ray\n\
             tag @s remove va_item_shooter\n"
        ));
        self.function(&format!("{root}/ray"), format!(
            "execute positioned ~-0.5 ~-0.5 ~-0.5 as @e[tag=!va_item_shooter,dx=0,dy=0,dz=0,sort=nearest] if data entity @s Health unless score #hit {RAY} matches 1.. \
             store success score #hit {RAY} run damage @s {} minecraft:player_attack by @a[tag=va_item_shooter,limit=1]\n\
             scoreboard players remove #step {RAY} 1\n\
             execute if score #step {RAY} matches 1.. unless score #hit {RAY} matches 1.. positioned ^ ^ ^0.25 if block ~ ~ ~ #voxel_atlas:item_ray_pass run function voxel_atlas:{root}/ray\n",
            number(f64::from(damage)),
        ));
    }
}

fn nbt_contents(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok("");
    }
    ensure!(
        text.starts_with('{') && text.ends_with('}'),
        "NBT 需要使用 {{…}} 的 SNBT 对象"
    );
    ensure!(!text.contains(['\r', '\n', '\0']), "NBT 请输入单行 SNBT");
    let inner = text[1..text.len() - 1].trim();
    let mut stack = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => ensure!(stack.pop() == Some(ch), "NBT 括号不匹配"),
            _ => {}
        }
    }
    ensure!(
        stack.is_empty() && quote.is_none(),
        "NBT 的括号或引号未闭合"
    );
    Ok(inner.trim_end_matches(',').trim_end())
}

pub(super) fn model_number(id: Uuid) -> u32 {
    let bytes = id.as_bytes();
    300_000 + u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]) % 15_000_000
}

fn validate(entry: &Entry, item: &ItemConfig) -> Result<()> {
    ensure!(
        item.stack_options().contains(&item.stack),
        "“{}”的堆叠量与原版载体不符",
        entry.name
    );
    ensure!(
        item.pixels.len() == ITEM_TEXTURE_SIZE.pow(2),
        "“{}”的纹理需要 16 × 16 像素",
        entry.name
    );
    for damage in [item.melee_damage, item.ranged_damage, item.consume_damage]
        .into_iter()
        .flatten()
    {
        ensure!(
            (0.5..=2048.).contains(&damage),
            "“{}”的伤害值超出范围",
            entry.name
        );
    }
    if let Some(reach) = item.melee_reach {
        ensure!(
            (1. ..=12.).contains(&reach),
            "“{}”的攻击距离超出范围",
            entry.name
        );
    }
    for ticks in [item.ranged_charge, item.melee_cooldown]
        .into_iter()
        .flatten()
    {
        ensure!(
            (1..=200).contains(&ticks),
            "“{}”的冷却或蓄力时间超出范围",
            entry.name
        );
    }
    if let Some(ammo) = item
        .ranged_ammo
        .as_deref()
        .map(str::trim)
        .filter(|ammo| !ammo.is_empty())
    {
        ensure!(
            valid_identifier(ammo),
            "“{}”的消耗物品需要完整资源 ID",
            entry.name
        );
        ensure!(
            ammo != entry.identifier.trim(),
            "“{}”需要使用其他物品作为弹药",
            entry.name
        );
    }
    Ok(())
}
