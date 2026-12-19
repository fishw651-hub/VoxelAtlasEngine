use serde::{Deserialize, Serialize};

pub const ITEM_TEXTURE_SIZE: usize = 16;

pub fn vanilla_items() -> impl Iterator<Item = &'static str> {
    include_str!("../../assets/vanilla_item_ids_1.19.4.txt")
        .lines()
        .filter(|id| !crate::minecraft::experimental_block(id))
        .filter(|id| {
            !matches!(
                *id,
                "air" | "brush" | "camel_spawn_egg" | "sniffer_spawn_egg" | "torchflower_seeds"
            )
        })
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VanillaItem {
    pub base: String,
    pub lore: String,
    pub enchantments: Vec<ItemEnchantment>,
    pub nbt: String,
    pub use_graph: Option<uuid::Uuid>,
    pub usage: VanillaUse,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VanillaUse {
    #[default]
    Held,
    Attack,
    Consume,
    Use,
}

impl VanillaUse {
    pub const ALL: [Self; 4] = [Self::Held, Self::Attack, Self::Consume, Self::Use];

    pub fn label(self) -> &'static str {
        match self {
            Self::Held => "切到主手",
            Self::Attack => "左键命中",
            Self::Consume => "消耗后",
            Self::Use => "物品使用统计增加时",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ItemEnchantment {
    pub id: String,
    pub level: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemType {
    Consumable,
    Melee,
    Ranged,
    Misc,
}

impl ItemType {
    pub const ALL: [Self; 4] = [Self::Consumable, Self::Melee, Self::Ranged, Self::Misc];

    pub fn label(self) -> &'static str {
        match self {
            Self::Consumable => "消耗品",
            Self::Melee => "近战武器",
            Self::Ranged => "远程武器",
            Self::Misc => "杂物",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vanilla: Option<VanillaItem>,
    pub category: Option<ItemType>,
    pub display_name: Option<String>,
    pub stack: u8,
    pub pixels: Vec<[u8; 4]>,
    pub melee_damage: Option<f32>,
    pub melee_reach: Option<f32>,
    pub melee_cooldown: Option<u32>,
    pub ranged_ammo: Option<String>,
    pub ranged_charge: Option<u32>,
    pub ranged_damage: Option<f32>,
    pub consume_damage: Option<f32>,
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            vanilla: None,
            category: None,
            display_name: None,
            stack: 64,
            pixels: vec![[0; 4]; ITEM_TEXTURE_SIZE * ITEM_TEXTURE_SIZE],
            melee_damage: None,
            melee_reach: None,
            melee_cooldown: None,
            ranged_ammo: None,
            ranged_charge: None,
            ranged_damage: None,
            consume_damage: None,
        }
    }
}

impl ItemConfig {
    pub fn stack_options(&self) -> &'static [u8] {
        match self.category {
            Some(ItemType::Melee | ItemType::Ranged) => &[1],
            _ => &[1, 16, 64],
        }
    }

    pub fn carrier(&self) -> &'static str {
        match (self.category, self.stack) {
            (Some(ItemType::Melee), _) if self.melee_reach.is_none() => "wooden_sword",
            (Some(ItemType::Melee | ItemType::Ranged), _) => "carrot_on_a_stick",
            (Some(ItemType::Consumable), 1) => "mushroom_stew",
            (Some(ItemType::Consumable), 16) => "honey_bottle",
            (Some(ItemType::Consumable), _) => "dried_kelp",
            (_, 1) => "carrot_on_a_stick",
            (_, 16) => "bucket",
            _ => "paper",
        }
    }
}
