use crate::minecraft::{self, Pos, World, AIR};
use anyhow::{bail, ensure, Context, Result};
use image::{imageops::FilterType, ImageFormat};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Cursor, Seek, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub use crate::model::{
    CubeNode, FaceUv, GroupNode, ModelConfig, ModelNode, ModelProfile, NodeKind,
};

mod animation;
mod item;
mod logic;
mod map_art;
mod pack;
mod skin;
pub use animation::*;
pub use item::{
    vanilla_items, BookContent, ItemConfig, ItemEnchantment, ItemType, VanillaItem, VanillaUse,
    BOOK_AUTHOR_MAX, BOOK_PAGES_MAX, BOOK_PAGE_MAX, BOOK_TITLE_MAX, ITEM_TEXTURE_SIZE,
};
pub use logic::*;
pub use map_art::{load as load_map_art, rgb as map_art_rgb, SIZE as MAP_ART_SIZE};
pub(crate) use pack::write_logic_trace;
use pack::write_project;
pub(crate) use skin::{
    elements as skin_elements, part_elements as skin_part_elements, Cube as SkinCube,
};
pub use skin::{pixels_from_png as skin_pixels_from_png, preset_skin, preset_slim as skin_is_slim};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const INFO: &str = "datapacks/voxel_atlas/atlas.json";

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Details {
    pub name: String,
    pub description: String,
    pub author: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Block,
    Item,
    Creature,
    Animation,
    Dialogue,
    Region,
    Script,
    Text,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Block,
        Kind::Item,
        Kind::Creature,
        Kind::Animation,
        Kind::Dialogue,
        Kind::Region,
        Kind::Script,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "方块",
            Self::Item => "物品",
            Self::Creature => "生物",
            Self::Animation => "动画",
            Self::Dialogue => "剧情",
            Self::Region => "区域",
            Self::Script => "逻辑图",
            Self::Text => "数据文件",
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Self::Block => "方块",
            Self::Item => "物品",
            Self::Creature => "生物",
            Self::Animation => "动画",
            Self::Dialogue => "剧情",
            Self::Region => "区域",
            Self::Script => "脚本",
            Self::Text => "数据",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Block => "■",
            Self::Item => "◇",
            Self::Creature => "●",
            Self::Animation => "▲",
            Self::Dialogue => "◇",
            Self::Region => "□",
            Self::Script => "◆",
            Self::Text => "≡",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Block => "原版方块载体、材质与状态",
            Self::Item => "物品纹理、属性与使用脚本",
            Self::Creature => "人形或动物生物，可绑定剧情",
            Self::Animation => "K 帧动画时间轴",
            Self::Dialogue => "聊天栏剧情节点，可在剧情编辑器中串联",
            Self::Region => "立方体区域，支持进入与离开事件",
            Self::Script => "连接事件、动作和广播",
            Self::Text => "原样导出的数据包文件，例如 .mcfunction 或 .json",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatureRole {
    #[default]
    Friendly,
    Neutral,
    Hostile,
}

impl CreatureRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Friendly => "友好生物",
            Self::Neutral => "中立生物",
            Self::Hostile => "敌对生物",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockConfig {
    pub description: String,
    pub hardness: f32,
    pub diggable: bool,
    pub gravity: bool,
    pub collision_min: [f32; 3],
    pub collision_max: [f32; 3],
    pub pixels: Vec<[u8; 4]>,
    pub texture_enabled: bool,
    pub state: BTreeMap<String, String>,
}

impl Default for BlockConfig {
    fn default() -> Self {
        Self {
            description: String::new(),
            hardness: 1.5,
            diggable: true,
            gravity: false,
            collision_min: [0.; 3],
            collision_max: [1.; 3],
            pixels: Vec::new(),
            texture_enabled: false,
            state: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatureKind {
    #[default]
    Animal,
    Humanoid,
}

impl CreatureKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Humanoid => "人形生物",
            Self::Animal => "动物生物",
        }
    }
}

/// Vanilla mob AI used by a custom-displayed animal. Data packs cannot replace
/// only pathfinding, so the selected carrier's AI is what the creature uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreaturePathfinding {
    Villager,
    Zombie,
}

impl CreaturePathfinding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Villager => "村民",
            Self::Zombie => "僵尸",
        }
    }

    pub fn entity(self) -> &'static str {
        match self {
            Self::Villager => "minecraft:villager",
            Self::Zombie => "minecraft:zombie",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinConfig {
    pub preset: String,
    pub slim: bool,
    pub pixels: Vec<[u8; 4]>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatureConfig {
    pub kind: CreatureKind,
    pub health: f32,
    pub role: CreatureRole,
    pub model: String,
    pub scale: f32,
    pub parts: Vec<ModelPart>,
    pub skin: SkinConfig,
    pub spawn: Option<Pos>,
    pub dialogue: Option<Uuid>,
    pub trigger_near: bool,
    pub trigger_click: bool,
    pub radius: f32,
    /// 是否可以移动（动物生物）：关闭后导出成 NoAI，原地不动。
    pub movable: bool,
    /// 视角是否一直面向最近的玩家。
    pub look_at_player: bool,
    pub look_distance: f32,
    /// `None` preserves the old behavior where the displayed model entity also
    /// supplies the AI. Custom animals may explicitly choose an AI carrier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pathfinding: Option<CreaturePathfinding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoryTrigger {
    Approach,
    Interact,
}

impl CreatureConfig {
    pub fn story_trigger(&self) -> StoryTrigger {
        // 旧项目允许同时开启两种触发，优先保留右键交互。
        if self.trigger_near && !self.trigger_click {
            StoryTrigger::Approach
        } else {
            StoryTrigger::Interact
        }
    }

    pub fn set_story_trigger(&mut self, trigger: StoryTrigger) {
        self.trigger_near = trigger == StoryTrigger::Approach;
        self.trigger_click = trigger == StoryTrigger::Interact;
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPart {
    pub block: String,
    pub origin: [f32; 3],
    pub size: [f32; 3],
}

impl Default for ModelPart {
    fn default() -> Self {
        Self {
            block: "minecraft:white_wool".into(),
            origin: [-0.35, 0.0, -0.35],
            size: [0.7; 3],
        }
    }
}

impl Default for CreatureConfig {
    fn default() -> Self {
        Self {
            kind: CreatureKind::Animal,
            health: 20.,
            role: CreatureRole::Friendly,
            model: String::new(),
            scale: 1.,
            parts: Vec::new(),
            skin: SkinConfig::default(),
            spawn: None,
            dialogue: None,
            trigger_near: false,
            trigger_click: true,
            radius: 5.,
            movable: true,
            look_at_player: false,
            look_distance: 16.,
            pathfinding: None,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframe {
    pub actor: Option<Uuid>,
    pub tick: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 2],
    #[serde(default, skip_serializing_if = "zero_angle")]
    pub roll: f32,
    /// Read-only compatibility fields for old project files. They are moved
    /// into typed timeline cues or discarded by `AnimationConfig::upgrade` and
    /// are never written into a current project or compiled into commands.
    #[serde(default, skip_serializing)]
    pub sound: String,
    #[serde(default, skip_serializing)]
    pub command: String,
}

fn zero_angle(value: &f32) -> bool {
    *value == 0.
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationConfig {
    pub duration: u32,
    pub actors: Vec<Uuid>,
    pub keyframes: Vec<Keyframe>,
    pub timeline: Option<AnimationTimeline>,
    /// Version of the scene/actor and absolute-route semantics.
    #[serde(default)]
    pub scene_version: u32,
    #[serde(default)]
    pub stage: AnimationStage,
}

impl Default for AnimationConfig {
    fn default() -> Self {
        Self {
            duration: 200,
            actors: Vec::new(),
            keyframes: Vec::new(),
            timeline: None,
            scene_version: 3,
            stage: AnimationStage::default(),
        }
    }
}

/// 一个放置到世界里的方块可以响应的原生事件。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockEventKind {
    #[default]
    Click,
    Press,
    Release,
    Break,
}

impl BlockEventKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Press => "press",
            Self::Release => "release",
            Self::Break => "break",
        }
    }

    pub fn from_key(value: &str) -> Option<Self> {
        match value {
            "click" | "Click" => Some(Self::Click),
            "press" | "Press" => Some(Self::Press),
            "release" | "Release" => Some(Self::Release),
            "break" | "Break" => Some(Self::Break),
            _ => None,
        }
    }

    /// 同一个事件在不同方块上的说法不一样：按钮是“点击”，压力板是“踏下”。
    pub fn label_for(self, usage: BlockUse) -> &'static str {
        match (self, usage) {
            (Self::Click, BlockUse::Door) => "打开 / 关闭门",
            (Self::Click, BlockUse::Note) => "敲击音符盒",
            (Self::Click, BlockUse::Interactive) => "打开 / 使用方块",
            (Self::Click, _) => "点击方块",
            (Self::Press, BlockUse::Button) => "点击按钮",
            (Self::Press, BlockUse::PressurePlate) => "踏下压力板",
            (Self::Press, BlockUse::Lever) => "拉下拉杆",
            (Self::Press, _) => "按下方块",
            (Self::Release, BlockUse::Button) => "松开按钮",
            (Self::Release, BlockUse::PressurePlate) => "离开压力板",
            (Self::Release, BlockUse::Lever) => "拉回拉杆",
            (Self::Release, _) => "松开方块",
            (Self::Break, BlockUse::Button) => "挖掘按钮",
            (Self::Break, BlockUse::PressurePlate) => "挖掘压力板",
            (Self::Break, BlockUse::Lever) => "挖掘拉杆",
            (Self::Break, BlockUse::Door) => "挖掘门",
            (Self::Break, BlockUse::Note) => "挖掘音符盒",
            (Self::Break, _) => "挖掘方块",
        }
    }

    pub fn hint_for(self, usage: BlockUse) -> &'static str {
        match self {
            Self::Click => match usage {
                BlockUse::Door => "玩家右键开关门时触发，原版用 interaction 实体和成就实现。",
                BlockUse::Note => "玩家敲击音符盒时触发，适合做成音乐或机关。",
                BlockUse::Interactive => "玩家右键打开容器或使用方块时触发。",
                _ => "玩家右键点击方块时触发，原版用 interaction 实体和成就实现。",
            },
            Self::Press => match usage {
                BlockUse::Button => "按钮被点击、powered 状态由关变开时触发。",
                BlockUse::PressurePlate => "玩家或生物踩上压力板、powered 由关变开时触发。",
                BlockUse::Lever => "拉杆被拉下、powered 由关变开时触发。",
                _ => "方块 powered 状态由关变开时触发。",
            },
            Self::Release => match usage {
                BlockUse::Button => "按钮回弹、powered 由开变关时触发。",
                BlockUse::PressurePlate => "玩家或生物离开压力板、powered 由开变关时触发。",
                BlockUse::Lever => "拉杆被拉回、powered 由开变关时触发。",
                _ => "方块 powered 状态由开变关时触发。",
            },
            Self::Break => match usage {
                BlockUse::Button => "按钮被破坏后触发一次，每 tick 与原方块状态比对。",
                BlockUse::PressurePlate => "压力板被破坏后触发一次。",
                BlockUse::Lever => "拉杆被破坏后触发一次。",
                BlockUse::Door => "门被破坏后触发一次。",
                BlockUse::Note => "音符盒被破坏后触发一次。",
                _ => "方块消失后触发一次，每 tick 与原方块状态比对。",
            },
        }
    }
}

/// 放置到世界里的方块属于哪一类交互方块，决定事件面板里能选哪些事件。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockUse {
    Button,
    PressurePlate,
    Lever,
    Door,
    Note,
    Interactive,
    Other,
}

impl BlockUse {
    pub fn label(self) -> &'static str {
        match self {
            Self::Button => "按钮",
            Self::PressurePlate => "压力板",
            Self::Lever => "拉杆",
            Self::Door => "门",
            Self::Note => "音符盒",
            Self::Interactive => "可交互方块",
            Self::Other => "方块",
        }
    }

    /// 按钮、压力板和拉杆有 powered 状态，可以检测按下与松开。
    pub fn powered(self) -> bool {
        matches!(self, Self::Button | Self::PressurePlate | Self::Lever)
    }
}

/// 按方块 ID 判断交互种类，方块状态后缀会被忽略。
pub fn block_use(state: &str) -> BlockUse {
    let id = state.split('[').next().unwrap_or(state).trim();
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    if name.ends_with("_button") {
        BlockUse::Button
    } else if name.ends_with("_pressure_plate") {
        BlockUse::PressurePlate
    } else if name.ends_with("_lever") || name == "lever" {
        BlockUse::Lever
    } else if name.ends_with("_door")
        || name.ends_with("_trapdoor")
        || name.ends_with("_fence_gate")
    {
        BlockUse::Door
    } else if name == "note_block" {
        BlockUse::Note
    } else if matches!(
        name,
        "chest"
            | "trapped_chest"
            | "barrel"
            | "hopper"
            | "dispenser"
            | "dropper"
            | "furnace"
            | "blast_furnace"
            | "smoker"
            | "brewing_stand"
            | "beacon"
            | "jukebox"
            | "lectern"
            | "crafting_table"
            | "enchanting_table"
            | "grindstone"
            | "stonecutter"
            | "loom"
            | "cartography_table"
            | "smithing_table"
            | "anvil"
            | "chipped_anvil"
            | "damaged_anvil"
            | "conduit"
            | "respawn_anchor"
            | "bell"
            | "composter"
            | "cauldron"
            | "water_cauldron"
            | "lava_cauldron"
            | "powder_snow_cauldron"
            | "decorated_pot"
    ) || name.ends_with("_shulker_box")
        || name.ends_with("_bed")
    {
        BlockUse::Interactive
    } else {
        BlockUse::Other
    }
}

/// 这类方块可以添加的事件，按推荐顺序返回。
pub fn available_events(state: &str) -> Vec<BlockEventKind> {
    if block_use(state).powered() {
        vec![
            BlockEventKind::Press,
            BlockEventKind::Release,
            BlockEventKind::Break,
        ]
    } else {
        vec![BlockEventKind::Click, BlockEventKind::Break]
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockEvent {
    pub kind: BlockEventKind,
    pub actions: Vec<Action>,
    pub script: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Teleport,
    Effect,
    Title,
    Message,
    Sound,
    Give,
    Variable,
    Command,
    Graph,
}

impl ActionKind {
    pub const ALL: [ActionKind; 8] = [
        ActionKind::Teleport,
        ActionKind::Effect,
        ActionKind::Title,
        ActionKind::Message,
        ActionKind::Sound,
        ActionKind::Give,
        ActionKind::Variable,
        ActionKind::Graph,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Teleport => "传送",
            Self::Effect => "给予效果",
            Self::Title => "标题 / 字幕",
            Self::Message => "聊天消息",
            Self::Sound => "播放音效",
            Self::Give => "给予物品",
            Self::Variable => "设置变量",
            Self::Command => "自定义命令",
            Self::Graph => "执行逻辑图",
        }
    }

    pub fn create(self) -> Action {
        match self {
            Self::Teleport => Action::teleport(),
            Self::Effect => Action::effect(),
            Self::Title => Action::title(),
            Self::Message => Action::message(),
            Self::Sound => Action::sound(),
            Self::Give => Action::give(),
            Self::Variable => Action::variable(),
            Self::Command => Action::command(),
            Self::Graph => Action::Graph { graph: None },
        }
    }
}

/// 可视化事件编辑器里的一个动作，每一项都会编译成一条原版命令。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Teleport {
        selector: String,
        position: [f64; 3],
        relative: bool,
    },
    Effect {
        selector: String,
        effect: String,
        seconds: u32,
        amplifier: u8,
        hide_particles: bool,
    },
    Title {
        selector: String,
        text: String,
        subtitle: String,
        fade_in: u32,
        stay: u32,
        fade_out: u32,
        actionbar: bool,
    },
    Message {
        selector: String,
        text: String,
    },
    Sound {
        selector: String,
        sound: String,
        volume: f32,
        pitch: f32,
    },
    Give {
        selector: String,
        item: String,
        count: u32,
    },
    Variable {
        selector: String,
        name: String,
        value: i32,
    },
    Command {
        text: String,
    },
    Graph {
        graph: Option<Uuid>,
    },
}

impl Action {
    pub fn teleport() -> Self {
        Self::Teleport {
            selector: "@s".into(),
            position: [0., 64., 0.],
            relative: false,
        }
    }

    pub fn effect() -> Self {
        Self::Effect {
            selector: "@s".into(),
            effect: "minecraft:regeneration".into(),
            seconds: 5,
            amplifier: 0,
            hide_particles: false,
        }
    }

    pub fn title() -> Self {
        Self::Title {
            selector: "@a".into(),
            text: "标题".into(),
            subtitle: String::new(),
            fade_in: 10,
            stay: 60,
            fade_out: 20,
            actionbar: false,
        }
    }

    pub fn message() -> Self {
        Self::Message {
            selector: "@s".into(),
            text: "&e提示信息".into(),
        }
    }

    pub fn sound() -> Self {
        Self::Sound {
            selector: "@a".into(),
            sound: "minecraft:block.note_block.bell".into(),
            volume: 1.,
            pitch: 1.,
        }
    }

    pub fn give() -> Self {
        Self::Give {
            selector: "@s".into(),
            item: "minecraft:emerald".into(),
            count: 1,
        }
    }

    pub fn variable() -> Self {
        Self::Variable {
            selector: "@s".into(),
            name: "coins".into(),
            value: 1,
        }
    }

    pub fn command() -> Self {
        Self::Command {
            text: "say hello".into(),
        }
    }

    pub fn kind(&self) -> ActionKind {
        match self {
            Self::Teleport { .. } => ActionKind::Teleport,
            Self::Effect { .. } => ActionKind::Effect,
            Self::Title { .. } => ActionKind::Title,
            Self::Message { .. } => ActionKind::Message,
            Self::Sound { .. } => ActionKind::Sound,
            Self::Give { .. } => ActionKind::Give,
            Self::Variable { .. } => ActionKind::Variable,
            Self::Command { .. } => ActionKind::Command,
            Self::Graph { .. } => ActionKind::Graph,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Graph { .. } => "从逻辑图的函数入口开始执行".into(),
            Self::Teleport {
                selector,
                position,
                relative,
            } => format!(
                "传送 {selector} 到 {}{}, {}{}, {}{}",
                if *relative { "~" } else { "" },
                number(position[0]),
                if *relative { "~" } else { "" },
                number(position[1]),
                if *relative { "~" } else { "" },
                number(position[2]),
            ),
            Self::Effect {
                selector,
                effect,
                seconds,
                amplifier,
                ..
            } => format!(
                "给 {selector} 施加 {}（{seconds} 秒，等级 {}）",
                short_id(effect),
                *amplifier as u32 + 1
            ),
            Self::Title {
                text,
                subtitle,
                actionbar,
                ..
            } => {
                if *actionbar {
                    format!("动作栏显示「{}」", plain(text))
                } else {
                    format!("标题「{}」／字幕「{}」", plain(text), plain(subtitle))
                }
            }
            Self::Message { selector, text } => format!("对 {selector} 说「{}」", plain(text)),
            Self::Sound { sound, .. } => format!("播放 {}", short_id(sound)),
            Self::Give {
                selector,
                item,
                count,
            } => {
                format!("给 {selector} {} × {count}", short_id(item))
            }
            Self::Variable {
                selector,
                name,
                value,
            } => {
                format!("把 {selector} 的变量 {name} 设为 {value}")
            }
            Self::Command { text } => format!("执行 /{}", text.trim_start_matches('/')),
        }
    }

    pub fn commands(&self) -> Vec<String> {
        match self {
            Self::Graph { graph } => graph
                .iter()
                .map(|id| format!("function voxel_atlas:objects/{id}"))
                .collect(),
            Self::Teleport {
                selector,
                position,
                relative,
            } => vec![format!(
                "tp {selector} {}{}{}",
                axis(position[0], *relative, " "),
                axis(position[1], *relative, " "),
                axis(position[2], *relative, ""),
            )],
            Self::Effect {
                selector,
                effect,
                seconds,
                amplifier,
                hide_particles,
            } => vec![format!(
                "effect give {selector} {effect} {seconds} {amplifier}{}",
                if *hide_particles { " true" } else { "" }
            )],
            Self::Title {
                selector,
                text,
                subtitle,
                fade_in,
                stay,
                fade_out,
                actionbar,
            } => {
                let mut lines = vec![format!(
                    "title {selector} times {fade_in} {stay} {fade_out}"
                )];
                if !subtitle.trim().is_empty() {
                    lines.push(format!("title {selector} subtitle {}", component(subtitle)));
                }
                lines.push(format!(
                    "title {selector} {} {}",
                    if *actionbar { "actionbar" } else { "title" },
                    component(text)
                ));
                lines
            }
            Self::Message { selector, text } => {
                vec![format!("tellraw {selector} {}", component(text))]
            }
            Self::Sound {
                selector,
                sound,
                volume,
                pitch,
            } => vec![format!(
                "playsound {sound} master {selector} ~ ~ ~ {} {}",
                number(f64::from(*volume)),
                number(f64::from(*pitch))
            )],
            Self::Give {
                selector,
                item,
                count,
            } => vec![format!("give {selector} {item} {}", (*count).max(1))],
            Self::Variable {
                selector,
                name,
                value,
            } => vec![format!("scoreboard players set {selector} {name} {value}")],
            Self::Command { text } => text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| line.trim_start_matches('/').to_owned())
                .collect(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        let selector = match self {
            Self::Command { .. } | Self::Graph { .. } => None,
            Self::Teleport {
                selector, position, ..
            } => {
                ensure!(
                    position.iter().all(|value| value.is_finite()),
                    "传送坐标无效"
                );
                Some(selector)
            }
            Self::Effect {
                selector, effect, ..
            } => {
                ensure!(valid_identifier(effect), "药水效果 ID 无效：{effect}");
                Some(selector)
            }
            Self::Title { selector, .. } => Some(selector),
            Self::Message { selector, .. } => Some(selector),
            Self::Sound {
                selector, sound, ..
            } => {
                ensure!(valid_identifier(sound), "音效 ID 无效：{sound}");
                Some(selector)
            }
            Self::Give { selector, item, .. } => {
                let id = item.split('[').next().unwrap_or(item).trim();
                ensure!(valid_identifier(id), "物品 ID 无效：{item}");
                Some(selector)
            }
            Self::Variable { selector, name, .. } => {
                ensure!(
                    valid_score(name),
                    "变量名只能包含小写字母、数字、下划线和连字符"
                );
                Some(selector)
            }
        };
        if let Some(selector) = selector {
            ensure!(
                crate::script::valid_selector(selector),
                "目标选择器无效：{selector}"
            );
        }
        Ok(())
    }
}

fn number(value: f64) -> String {
    if value.fract().abs() < 1e-6 {
        format!("{}", value as i64)
    } else {
        format!("{value:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

fn axis(value: f64, relative: bool, separator: &str) -> String {
    if relative {
        format!("~{}{separator}", number(value))
    } else {
        format!("{}{separator}", number(value))
    }
}

pub fn short_id(identifier: &str) -> String {
    identifier
        .strip_prefix("minecraft:")
        .unwrap_or(identifier)
        .replace('_', " ")
}

fn valid_score(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-.".contains(&byte)
        })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionConfig {
    pub min: Pos,
    pub max: Pos,
    pub enter: Vec<Action>,
    pub exit: Vec<Action>,
    pub enter_script: String,
    pub exit_script: String,
}

impl Default for RegionConfig {
    fn default() -> Self {
        Self {
            min: [-4, 60, -4],
            max: [4, 70, 4],
            enter: Vec::new(),
            exit: Vec::new(),
            enter_script: String::new(),
            exit_script: String::new(),
        }
    }
}

impl RegionConfig {
    /// 统一的立方体范围，读出时保证 min 不大于 max。
    pub fn bounds(&self) -> (Pos, Pos) {
        let min = std::array::from_fn(|axis| self.min[axis].min(self.max[axis]));
        let max = std::array::from_fn(|axis| self.min[axis].max(self.max[axis]));
        (min, max)
    }

    pub fn size(&self) -> [i32; 3] {
        let (min, max) = self.bounds();
        std::array::from_fn(|axis| max[axis] - min[axis] + 1)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Compare {
    #[default]
    AtLeast,
    AtMost,
    Equal,
}

impl Compare {
    pub const ALL: [Compare; 3] = [Compare::AtLeast, Compare::AtMost, Compare::Equal];

    pub fn label(self) -> &'static str {
        match self {
            Self::AtLeast => "至少",
            Self::AtMost => "至多",
            Self::Equal => "正好",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Condition {
    pub item: String,
    pub variable: String,
    pub compare: Compare,
    pub value: i32,
    pub story: Option<Uuid>,
}

impl Condition {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.item.trim().is_empty() {
            parts.push(format!("持有 {}", short_id(&self.item)));
        }
        if !self.variable.trim().is_empty() {
            parts.push(format!(
                "变量 {} {} {}",
                self.variable,
                self.compare.label(),
                self.value
            ));
        }
        if self.story.is_some() {
            parts.push("前置剧情已完成".into());
        }
        if parts.is_empty() {
            "无条件".into()
        } else {
            parts.join(" · ")
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogueOption {
    pub label: String,
    pub next: Option<Uuid>,
    pub actions: Vec<Action>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogueLine {
    pub text: String,
    pub options: Vec<DialogueOption>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<StoryAnnotation>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogueConfig {
    pub speaker: String,
    /// 所属剧情（故事线）名称，空字符串归入“未分类”。
    pub story: String,
    /// 剧情内的章节名称，空字符串归入“未分章”。
    pub chapter: String,
    /// 绑定到哪个生物；剧情编辑器里用它显示说话的角色。
    pub actor: Option<Uuid>,
    pub lines: Vec<DialogueLine>,
    pub choice_display: ChoiceDisplay,
    pub once: bool,
    pub locked: String,
    pub repeat: String,
    pub condition: Condition,
    pub next: Option<Uuid>,
    pub node: [f32; 2],
}

impl Default for DialogueConfig {
    fn default() -> Self {
        Self {
            speaker: String::new(),
            story: String::new(),
            chapter: String::new(),
            actor: None,
            lines: vec![DialogueLine::default()],
            choice_display: ChoiceDisplay::default(),
            once: false,
            locked: String::new(),
            repeat: String::new(),
            condition: Condition::default(),
            next: None,
            node: [0., 0.],
        }
    }
}

impl DialogueConfig {
    pub fn speaker(&self, entry: &Entry) -> String {
        let speaker = self.speaker.trim();
        if speaker.is_empty() {
            plain(&entry.name)
        } else {
            speaker.to_owned()
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    pub kind: Kind,
    #[serde(default)]
    pub path: String,
    pub name: String,
    pub identifier: String,
    #[serde(default)]
    pub script: String,
    #[serde(default, skip_serializing_if = "LogicGraph::is_empty")]
    pub logic: LogicGraph,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<Uuid>,
    #[serde(default)]
    pub block: BlockConfig,
    #[serde(default)]
    pub model: ModelConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemConfig>,
    #[serde(default)]
    pub creature: CreatureConfig,
    #[serde(default)]
    pub animation: AnimationConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animation_presets: Vec<AnimationPreset>,
    #[serde(default)]
    pub dialogue: DialogueConfig,
    #[serde(default)]
    pub region: RegionConfig,
    #[serde(default)]
    pub text: String,
}

impl Entry {
    pub fn new(kind: Kind, name: impl Into<String>, identifier: impl Into<String>) -> Self {
        let name = name.into();
        let identifier = identifier.into();
        let id = Uuid::new_v4();
        let short: String = id.simple().to_string().chars().take(8).collect();
        let mut block = BlockConfig::default();
        if kind == Kind::Block {
            if let Some(vanilla) = minecraft::vanilla_block(&identifier) {
                block.hardness = vanilla.hardness.max(0.);
                block.diggable = vanilla.diggable;
                block.state.clone_from(&vanilla.state);
            }
        }
        let identifier = if kind == Kind::Text && identifier.trim().is_empty() {
            format!("functions/{short}.mcfunction")
        } else {
            identifier
        };
        Self {
            id,
            kind,
            path: join_path(kind.folder(), &sanitize_segment(&plain(&name))),
            name,
            identifier,
            script: String::new(),
            block,
            model: ModelConfig::default(),
            logic: LogicGraph::default(),
            behavior: None,
            item: (kind == Kind::Item).then(ItemConfig::default),
            creature: CreatureConfig::default(),
            animation: AnimationConfig::default(),
            animation_presets: Vec::new(),
            dialogue: DialogueConfig::default(),
            region: RegionConfig::default(),
            text: String::new(),
        }
    }

    pub fn placement_block(&self) -> String {
        pack::carrier(self)
    }

    pub fn block_state(&self) -> String {
        if self.block.state.is_empty() {
            return self.identifier.clone();
        }
        let values = self
            .block
            .state
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{}[{values}]", self.identifier)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Meta {
    pub id: Uuid,
    pub created: i64,
    pub details: Details,
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub bindings: Vec<BlockBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorations: Vec<Decoration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed_blocks: Vec<PlacedBlock>,
    #[serde(default)]
    pub folders: Vec<String>,
    /// The graph used by new events when no more specific graph is linked.
    /// [`Meta::normalize`] repairs it so an authorable project always has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_graph: Option<Uuid>,
    /// 剧情编辑器里的“内容”节点。
    #[serde(default)]
    pub stories: Vec<StoryNode>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacedBlockRules {
    pub hardness: Option<f32>,
    pub gravity: Option<bool>,
    pub diggable: Option<bool>,
    pub mining_items: String,
    pub redstone: Option<Face>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PlacedBlock {
    pub id: Uuid,
    pub position: Pos,
    pub state: String,
    pub rules: PlacedBlockRules,
}

pub fn can_simulate_block(state: &str) -> bool {
    let id = minecraft::block_name(state).trim_start_matches("minecraft:");
    !id.starts_with("potted_")
        && ![
            "_bed",
            "_door",
            "_sign",
            "_banner",
            "_head",
            "_skull",
            "_shulker_box",
        ]
        .iter()
        .any(|suffix| id.ends_with(suffix))
        && !matches!(
            id,
            "air"
                | "cave_air"
                | "void_air"
                | "water"
                | "lava"
                | "moving_piston"
                | "piston_head"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "chest"
                | "trapped_chest"
                | "ender_chest"
                | "shulker_box"
                | "barrel"
                | "dispenser"
                | "dropper"
                | "hopper"
                | "brewing_stand"
                | "enchanting_table"
                | "lectern"
                | "beacon"
                | "conduit"
                | "bell"
                | "campfire"
                | "soul_campfire"
                | "spawner"
                | "comparator"
                | "jukebox"
                | "end_gateway"
                | "end_portal"
                | "structure_block"
                | "command_block"
                | "chain_command_block"
                | "repeating_command_block"
                | "jigsaw"
                | "sculk_sensor"
                | "sculk_catalyst"
                | "sculk_shrieker"
                | "decorated_pot"
                | "chiseled_bookshelf"
                | "suspicious_sand"
                | "daylight_detector"
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Face {
    pub fn wall_right(self) -> Pos {
        let [x, _, z] = self.offset();
        [z, 0, -x]
    }
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Down => "下",
            Self::Up => "上",
            Self::North => "北",
            Self::South => "南",
            Self::West => "西",
            Self::East => "东",
        }
    }

    pub fn between(support: Pos, position: Pos) -> Option<Self> {
        match std::array::from_fn(|axis| position[axis] - support[axis]) {
            [0, -1, 0] => Some(Self::Down),
            [0, 1, 0] => Some(Self::Up),
            [0, 0, -1] => Some(Self::North),
            [0, 0, 1] => Some(Self::South),
            [-1, 0, 0] => Some(Self::West),
            [1, 0, 0] => Some(Self::East),
            _ => None,
        }
    }

    pub fn offset(self) -> Pos {
        match self {
            Self::Down => [0, -1, 0],
            Self::Up => [0, 1, 0],
            Self::North => [0, 0, -1],
            Self::South => [0, 0, 1],
            Self::West => [-1, 0, 0],
            Self::East => [1, 0, 0],
        }
    }

    pub fn item_frame(self) -> u8 {
        match self {
            Self::Down => 0,
            Self::Up => 1,
            Self::North => 2,
            Self::South => 3,
            Self::West => 4,
            Self::East => 5,
        }
    }

    pub fn painting(self) -> Option<u8> {
        match self {
            Self::South => Some(0),
            Self::West => Some(1),
            Self::North => Some(2),
            Self::East => Some(3),
            Self::Down | Self::Up => None,
        }
    }
}

pub const PAINTINGS: &[(&str, &str, [u8; 2])] = &[
    ("kebab", "烤肉串", [1, 1]),
    ("aztec", "阿兹特克", [1, 1]),
    ("alban", "阿尔班", [1, 1]),
    ("aztec2", "阿兹特克 2", [1, 1]),
    ("bomb", "炸弹", [1, 1]),
    ("plant", "植物", [1, 1]),
    ("wasteland", "荒地", [1, 1]),
    ("pool", "泳池", [2, 1]),
    ("courbet", "库尔贝", [2, 1]),
    ("sea", "海", [2, 1]),
    ("sunset", "日落", [2, 1]),
    ("creebet", "苦力怕", [2, 1]),
    ("wanderer", "漫步者", [1, 2]),
    ("graham", "格雷厄姆", [1, 2]),
    ("match", "火柴", [2, 2]),
    ("bust", "半身像", [2, 2]),
    ("stage", "舞台", [2, 2]),
    ("void", "虚空", [2, 2]),
    ("skull_and_roses", "骷髅与玫瑰", [2, 2]),
    ("wither", "凋灵", [2, 2]),
    ("fighters", "格斗", [4, 2]),
    ("pointer", "指针", [4, 4]),
    ("pigscene", "猪与画家", [4, 4]),
    ("burning_skull", "燃烧的骷髅", [4, 4]),
    ("skeleton", "骷髅", [4, 3]),
    ("donkey_kong", "大金刚", [4, 3]),
    ("earth", "大地", [2, 2]),
    ("wind", "风", [2, 2]),
    ("water", "水", [2, 2]),
    ("fire", "火", [2, 2]),
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Decoration {
    pub id: Uuid,
    pub position: Pos,
    pub face: Option<Face>,
    pub content: DecorationContent,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum DecorationContent {
    Sign {
        block: String,
        lines: [Option<String>; 4],
    },
    ItemFrame {
        item: String,
        invisible: bool,
        allow_take: bool,
    },
    Painting {
        variant: String,
    },
    MapArt {
        colors: Vec<u8>,
    },
}

impl DecorationContent {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Sign { .. } => "告示牌文字",
            Self::ItemFrame { .. } => "物品展示框",
            Self::Painting { .. } => "原版画",
            Self::MapArt { .. } => "地图画",
        }
    }
}

impl Decoration {
    pub fn painting_cells(&self, size: [u8; 2]) -> impl Iterator<Item = (Pos, Pos)> {
        let face = self.face.unwrap_or(Face::South);
        let [right_x, _, right_z] = face.wall_right();
        let offset = face.offset();
        let [x, y, z] = self.position;
        let [width, height] = size.map(i32::from);
        (0..height).flat_map(move |row| {
            (0..width).map(move |column| {
                let horizontal = column - (width - 1) / 2;
                let cell = [
                    x + horizontal * right_x,
                    y + row - (height - 1) / 2,
                    z + horizontal * right_z,
                ];
                let support = std::array::from_fn(|axis| cell[axis] - offset[axis]);
                (cell, support)
            })
        })
    }
    pub fn support(&self) -> Pos {
        let offset = self.face.map_or([0; 3], Face::offset);
        std::array::from_fn(|axis| self.position[axis] - offset[axis])
    }
}

/// 剧情编辑器里的一个内容节点。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryNode {
    pub id: Uuid,
    pub name: String,
    /// 触发生物及其剧情触发设置。
    pub actor: Option<Uuid>,
    /// 前提条件。
    pub condition: Condition,
    /// 剧情内容（结构树）。
    pub fields: Vec<StoryField>,
    pub choice_display: ChoiceDisplay,
    /// 给予的物品，例如 `minecraft:bread 3`。
    pub items: Vec<String>,
    /// 触发时执行的命令。
    pub commands: Vec<String>,
    /// 后续任务：达成后自动在聊天栏提示。
    pub goal: Option<StoryGoal>,
    /// 主 out：这个内容结束后解锁哪个内容。
    pub next: Option<Uuid>,
    /// 图上的位置。
    pub position: [f32; 2],
}

impl Default for StoryNode {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: "新内容".into(),
            actor: None,
            condition: Condition::default(),
            fields: Vec::new(),
            choice_display: ChoiceDisplay::default(),
            items: Vec::new(),
            commands: Vec::new(),
            goal: None,
            next: None,
            position: [40., 40.],
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    #[default]
    Text,
    Option,
}

impl FieldKind {}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceDisplay {
    #[default]
    ActionBar,
    Chat,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoryAnnotation {
    /// Half-open character range in the edited text.
    pub start: usize,
    pub end: usize,
    pub note: String,
}

pub(crate) fn annotated_segments<'a>(
    text: &'a str,
    annotations: &'a [StoryAnnotation],
) -> Vec<(&'a str, Option<&'a str>)> {
    if annotations.is_empty() {
        return vec![(text, None)];
    }
    let offsets: Vec<_> = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut annotations: Vec<_> = annotations
        .iter()
        .filter(|note| !note.note.trim().is_empty())
        .collect();
    annotations.sort_by_key(|note| note.start);
    let mut parts = Vec::new();
    let mut end = 0;
    for note in annotations {
        let Some((&from, &to)) = offsets.get(note.start).zip(offsets.get(note.end)) else {
            continue;
        };
        if from < end || to <= from {
            continue;
        }
        if end < from {
            parts.push((&text[end..from], None));
        }
        parts.push((&text[from..to], Some(note.note.as_str())));
        end = to;
    }
    if end < text.len() {
        parts.push((&text[end..], None));
    }
    parts
}

/// 剧情内容里的一个字段（文字或选项），可以带子内容。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryField {
    pub id: Uuid,
    pub kind: FieldKind,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<StoryAnnotation>,
    /// 空字符串表示默认颜色；支持 `#RRGGBB` 或 `red` / `yellow` 等。
    pub color: String,
    pub bold: bool,
    pub underline: bool,
    /// 和下一行之间的间隔（0..40）。
    pub spacing: f32,
    /// 显示这个字段时执行的命令（每行一条）。旧项目里的 `command` 字符串会自动转成一行。
    #[serde(alias = "command", deserialize_with = "story_field_commands")]
    pub commands: Vec<String>,
    /// 选项被选中时执行的命令。
    pub option_commands: Vec<String>,
    pub actions: Vec<StoryAnimation>,
    /// 选项的特殊 out：只有选这个选项才会解锁这个内容。
    pub out: Option<Uuid>,
    /// 子内容：选项被选中后显示。
    pub children: Vec<StoryField>,
}

impl Default for StoryField {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: FieldKind::Text,
            text: "新的文字".into(),
            annotations: Vec::new(),
            color: String::new(),
            bold: false,
            underline: false,
            spacing: 0.,
            commands: Vec::new(),
            option_commands: Vec::new(),
            actions: Vec::new(),
            out: None,
            children: Vec::new(),
        }
    }
}

fn story_field_commands<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    let value = Option::<OneOrMany>::deserialize(deserializer)?;
    Ok(match value {
        Some(OneOrMany::One(text)) => {
            if text.trim().is_empty() {
                Vec::new()
            } else {
                vec![text]
            }
        }
        Some(OneOrMany::Many(commands)) => commands,
        None => Vec::new(),
    })
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum GoalKind {
    #[default]
    KillMob,
    Item,
    Reach,
    Score,
}

impl GoalKind {
    pub const ALL: [GoalKind; 4] = [
        GoalKind::KillMob,
        GoalKind::Item,
        GoalKind::Reach,
        GoalKind::Score,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::KillMob => "击杀生物",
            Self::Item => "收集物品",
            Self::Reach => "到达位置",
            Self::Score => "记分板数值",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::KillMob => "目标填生物 ID，数量填需要击杀的数量",
            Self::Item => "目标填物品 ID，数量填需要收集的数量",
            Self::Reach => "目标填 x y z（可选半径），例如 0 64 0 5",
            Self::Score => "目标填记分板目标，数量填达到的数值",
        }
    }
}

/// 后续任务：达成条件后自动提示。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryGoal {
    pub kind: GoalKind,
    pub target: String,
    pub count: i32,
    pub message: String,
}

impl Default for StoryGoal {
    fn default() -> Self {
        Self {
            kind: GoalKind::KillMob,
            target: String::new(),
            count: 1,
            message: "任务完成！".into(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BlockBinding {
    pub id: Uuid,
    pub position: Pos,
    pub block: String,
    pub preset: Option<Uuid>,
    pub script: String,
    #[serde(default)]
    pub events: Vec<BlockEvent>,
}

impl Meta {
    fn new(details: Details) -> Self {
        let mut meta = Self {
            id: Uuid::new_v4(),
            created: minecraft::now(),
            details,
            entries: Vec::new(),
            bindings: Vec::new(),
            decorations: Vec::new(),
            placed_blocks: Vec::new(),
            folders: Vec::new(),
            default_graph: None,
            stories: Vec::new(),
        };
        meta.ensure_default_graph();
        meta
    }

    /// Return a default graph for event authoring, creating one if the project
    /// somehow lost it. Existing graphs are preferred over creating another.
    pub fn ensure_default_graph(&mut self) -> Uuid {
        if let Some(id) = self.default_graph {
            if self
                .entry(id)
                .is_some_and(|entry| entry.kind == Kind::Script)
            {
                return id;
            }
        }
        if let Some(id) = self
            .entries
            .iter()
            .find(|entry| entry.kind == Kind::Script)
            .map(|entry| entry.id)
        {
            self.default_graph = Some(id);
            return id;
        }
        let mut name = "默认逻辑图".to_owned();
        let mut number = 2;
        while self.entries.iter().any(|entry| entry.name == name) {
            name = format!("默认逻辑图 {number}");
            number += 1;
        }
        let mut entry = Entry::new(Kind::Script, name.clone(), "");
        entry.path = join_path(Kind::Script.folder(), &sanitize_segment(&name));
        let id = entry.id;
        self.entries.push(entry);
        self.default_graph = Some(id);
        id
    }

    pub fn default_graph(&self) -> Option<&Entry> {
        self.default_graph
            .and_then(|id| self.entry(id))
            .filter(|entry| entry.kind == Kind::Script)
    }

    /// Block-event triggers live in logic graphs. The binding is only the
    /// placement that those triggers belong to.
    pub fn block_trigger_nodes(
        &self,
        binding: Uuid,
    ) -> impl Iterator<Item = (Uuid, Uuid, BlockEventKind, &LogicNode)> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == Kind::Script)
            .flat_map(move |entry| {
                entry
                    .logic
                    .nodes
                    .iter()
                    .filter(move |node| {
                        node.kind == LogicKind::BlockEvent && node.binding == Some(binding)
                    })
                    .map(move |node| (entry.id, node.id, node.block_event_kind().unwrap(), node))
            })
    }

    pub fn block_event_exists(&self, binding: Uuid, kind: BlockEventKind) -> Option<(Uuid, Uuid)> {
        self.block_trigger_nodes(binding)
            .find_map(|(graph, node, event, _)| (event == kind).then_some((graph, node)))
    }

    pub fn block_event_target_graph(&self, binding: Uuid) -> Option<Uuid> {
        self.bindings
            .iter()
            .find(|candidate| candidate.id == binding)
            .and_then(|binding| {
                binding
                    .preset
                    .and_then(|id| self.entry(id))
                    .filter(|entry| entry.kind == Kind::Block)
                    .and_then(|entry| entry.behavior)
                    .filter(|id| {
                        self.entry(*id)
                            .is_some_and(|entry| entry.kind == Kind::Script)
                    })
            })
            .or_else(|| {
                self.default_graph.filter(|id| {
                    self.entry(*id)
                        .is_some_and(|entry| entry.kind == Kind::Script)
                })
            })
    }

    /// Add the canonical block-event trigger. The returned location is what
    /// the authoring panel opens after confirming the add action.
    pub fn add_block_event(&mut self, binding: Uuid, kind: BlockEventKind) -> Option<(Uuid, Uuid)> {
        if let Some(existing) = self.block_event_exists(binding, kind) {
            return Some(existing);
        }
        if !self
            .bindings
            .iter()
            .any(|candidate| candidate.id == binding)
        {
            return None;
        }
        let graph_id = self
            .block_event_target_graph(binding)
            .or_else(|| Some(self.ensure_default_graph()))?;
        let graph = &mut self.entry_mut(graph_id)?.logic;
        let y = graph
            .nodes
            .iter()
            .map(|node| node.position[1])
            .fold(40.0_f32, f32::max)
            + 102.0;
        let node = graph.add_at(LogicKind::BlockEvent, [48.0, y]);
        let trigger = graph.node_mut(node)?;
        trigger.args[0] = kind.key().to_owned();
        trigger.binding = Some(binding);
        Some((graph_id, node))
    }

    pub fn remove_block_trigger(&mut self, graph: Uuid, node: Uuid) -> bool {
        let Some(entry) = self
            .entry_mut(graph)
            .filter(|entry| entry.kind == Kind::Script)
        else {
            return false;
        };
        let removed = entry
            .logic
            .nodes
            .iter()
            .any(|candidate| candidate.id == node && candidate.kind == LogicKind::BlockEvent);
        if !removed {
            return false;
        }
        entry.logic.nodes.retain(|candidate| candidate.id != node);
        for candidate in &mut entry.logic.nodes {
            if candidate.next == Some(node) {
                candidate.next = None;
            }
            if candidate.other == Some(node) {
                candidate.other = None;
            }
        }
        true
    }

    /// 剧情编辑器左栏用的分组：一部剧情下面有若干章节和节点数。
    pub fn entry(&self, id: Uuid) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn entry_mut(&mut self, id: Uuid) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    pub fn entry_index(&self, id: Uuid) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == id)
    }

    /// 删除资源后清理所有指向它的引用，避免保存时校验失败。
    pub fn forget(&mut self, removed: &[Uuid]) {
        if removed.is_empty() {
            return;
        }
        let gone = |id: Uuid| removed.contains(&id);
        for binding in &mut self.bindings {
            if binding.preset.is_some_and(gone) {
                binding.preset = None;
            }
            for event in &mut binding.events {
                forget_action_graphs(&mut event.actions, removed);
            }
        }
        for entry in &mut self.entries {
            entry.logic.forget(removed);
            if entry.behavior.is_some_and(gone) {
                entry.behavior = None;
            }
            if let Some(item) = entry.item.as_mut().and_then(|item| item.vanilla.as_mut()) {
                if item.use_graph.is_some_and(gone) {
                    item.use_graph = None;
                }
            }
            entry.animation.remove_entries(removed);
            for preset in &mut entry.animation_presets {
                preset.animation.remove_entries(removed);
            }
            if entry.creature.dialogue.is_some_and(gone) {
                entry.creature.dialogue = None;
            }
            let dialogue = &mut entry.dialogue;
            if dialogue.condition.story.is_some_and(gone) {
                dialogue.condition.story = None;
            }
            if dialogue.next.is_some_and(gone) {
                dialogue.next = None;
            }
            for line in &mut dialogue.lines {
                for option in &mut line.options {
                    if option.next.is_some_and(gone) {
                        option.next = None;
                    }
                    forget_action_graphs(&mut option.actions, removed);
                }
            }
            forget_action_graphs(&mut entry.region.enter, removed);
            forget_action_graphs(&mut entry.region.exit, removed);
            entry
                .animation
                .actors
                .retain(|actor| !removed.contains(actor));
            for frame in &mut entry.animation.keyframes {
                if frame.actor.is_some_and(gone) {
                    frame.actor = None;
                }
            }
        }
    }

    pub fn dialogues(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == Kind::Dialogue)
    }

    pub fn regions(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == Kind::Region)
    }

    /// 把旧项目的数据补齐成完整的资源文件树。
    pub fn normalize(&mut self) {
        self.ensure_default_graph();
        let mut seen = std::collections::HashSet::new();
        let mut folders: Vec<String> = self
            .folders
            .iter()
            .map(|path| normalize_path(path))
            .filter(|path| !path.is_empty())
            .collect();
        for entry in &mut self.entries {
            let mut path = normalize_path(&entry.path);
            if path.is_empty() {
                path = join_path(entry.kind.folder(), &sanitize_segment(&plain(&entry.name)));
            }
            while !seen.insert(path.to_lowercase()) {
                path = numbered_path(&path, 2);
                if !seen.contains(&path.to_lowercase()) {
                    seen.insert(path.to_lowercase());
                    break;
                }
            }
            entry.path = path;
            let mut parent = parent_path(&entry.path).to_owned();
            while !parent.is_empty() {
                if !folders.contains(&parent) {
                    folders.push(parent.clone());
                }
                parent = parent_path(&parent).to_owned();
            }
        }
        folders.sort();
        folders.dedup();
        folders.retain(|folder| !folder.is_empty() && !seen.contains(&folder.to_lowercase()));
        self.folders = folders;
        self.bindings.retain(|binding| binding.block != AIR);
        for node in &mut self.stories {
            node.name = node.name.trim().to_owned();
            if node.name.is_empty() {
                node.name = "未命名内容".into();
            }
            if !node.position[0].is_finite() || !node.position[1].is_finite() {
                node.position = [40., 40.];
            }
        }
        // Animation files and presets used to carry camera objects and free-form
        // command text. Upgrade them at the document boundary so neither the
        // editors nor the packer can observe an executable legacy record.
        let entries_snapshot = self.entries.clone();
        for entry in &mut self.entries {
            entry.animation.upgrade(&entries_snapshot);
            for preset in &mut entry.animation_presets {
                preset.animation.upgrade(&entries_snapshot);
            }
        }
    }

    /// Move the old per-binding action lists into graph nodes. This runs only
    /// at the document boundary; new edits use graph triggers directly.
    pub fn migrate_block_events_to_graphs(&mut self) -> bool {
        let pending: Vec<BlockBinding> = self
            .bindings
            .iter()
            .filter(|binding| !binding.events.is_empty() || !binding.script.trim().is_empty())
            .cloned()
            .collect();
        if pending.is_empty() {
            return false;
        }
        self.ensure_default_graph();
        for binding in pending {
            let target = binding
                .preset
                .and_then(|id| self.entry(id))
                .filter(|entry| entry.kind == Kind::Block)
                .and_then(|entry| entry.behavior)
                .filter(|id| {
                    self.entry(*id)
                        .is_some_and(|entry| entry.kind == Kind::Script)
                })
                .or_else(|| {
                    self.default_graph.filter(|id| {
                        self.entry(*id)
                            .is_some_and(|entry| entry.kind == Kind::Script)
                    })
                });
            let Some(graph_id) = target else {
                continue;
            };
            let Some(index) = self.entry_index(graph_id) else {
                continue;
            };
            let graph = &mut self.entries[index].logic;
            let mut jobs: Vec<(BlockEventKind, String, String)> = binding
                .events
                .iter()
                .map(|event| {
                    (
                        event.kind,
                        event
                            .actions
                            .iter()
                            .flat_map(Action::commands)
                            .collect::<Vec<_>>()
                            .join("\n"),
                        event.script.clone(),
                    )
                })
                .collect();
            if !binding.script.trim().is_empty() {
                if let Some(job) = jobs
                    .iter_mut()
                    .find(|(kind, _, _)| *kind == BlockEventKind::Click)
                {
                    if job.2.trim().is_empty() {
                        job.2.clone_from(&binding.script);
                    } else {
                        job.2.push('\n');
                        job.2.push_str(&binding.script);
                    }
                } else {
                    jobs.push((BlockEventKind::Click, String::new(), binding.script.clone()));
                }
            }
            for (kind, commands, code) in jobs {
                let exists = graph.nodes.iter().any(|node| {
                    node.kind == LogicKind::BlockEvent
                        && node.binding == Some(binding.id)
                        && node.block_event_kind() == Some(kind)
                });
                if exists {
                    continue;
                }
                let next_y = graph
                    .nodes
                    .iter()
                    .map(|node| node.position[1])
                    .fold(40.0_f32, f32::max)
                    + 102.0;
                let trigger = graph.add_at(LogicKind::BlockEvent, [48.0, next_y]);
                if let Some(node) = graph.node_mut(trigger) {
                    node.args[0] = kind.key().to_owned();
                    node.binding = Some(binding.id);
                }
                let mut tail = trigger;
                if !commands.trim().is_empty() {
                    let id = graph.add_at(LogicKind::Commands, [300.0, next_y]);
                    if let Some(node) = graph.node_mut(id) {
                        node.args[0] = commands;
                    }
                    if let Some(node) = graph.node_mut(tail) {
                        node.next = Some(id);
                    }
                    tail = id;
                }
                if !code.trim().is_empty() {
                    let id = graph.add_at(LogicKind::Code, [552.0, next_y]);
                    if let Some(node) = graph.node_mut(id) {
                        node.args[0] = code;
                    }
                    if let Some(node) = graph.node_mut(tail) {
                        node.next = Some(id);
                    }
                }
            }
        }
        for binding in &mut self.bindings {
            if !binding.events.is_empty() || !binding.script.is_empty() {
                binding.events.clear();
                binding.script.clear();
            }
        }
        true
    }
}

fn forget_action_graphs(actions: &mut [Action], removed: &[Uuid]) {
    for action in actions {
        if let Action::Graph { graph } = action {
            if graph.is_some_and(|id| removed.contains(&id)) {
                *graph = None;
            }
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Cover {
    Keep,
    Replace(Vec<u8>),
    Remove,
}

pub struct Document {
    pub meta: Meta,
    pub world: World,
    pub dirty: bool,
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn project(&self, id: Uuid) -> PathBuf {
        self.root.join(id.to_string())
    }

    pub fn world(&self, id: Uuid) -> PathBuf {
        self.project(id).join("world")
    }

    pub fn list(&self) -> Result<Vec<Meta>> {
        let mut projects: Vec<Meta> = Vec::new();
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let Some(dir) = item
                .file_name()
                .to_str()
                .and_then(|name| Uuid::parse_str(name).ok())
            else {
                continue;
            };
            let path = item.path().join("project.json");
            let meta: Meta = serde_json::from_slice(
                &fs::read(&path).with_context(|| format!("读取 {}", path.display()))?,
            )
            .with_context(|| format!("解析 {}", path.display()))?;
            ensure!(
                dir == meta.id,
                "{} 的项目 ID 与文件夹不一致",
                path.display()
            );
            let mut meta = meta;
            meta.normalize();
            projects.push(meta);
        }
        projects.sort_by_key(|meta| std::cmp::Reverse(meta.created));
        Ok(projects)
    }

    pub fn create(&self, details: Details, cover: &Cover) -> Result<Meta> {
        validate_details(&details)?;
        let meta = Meta::new(details);
        let staging = tempfile::tempdir_in(&self.root)?;
        write_project(staging.path(), &meta, cover)?;
        fs::rename(staging.path(), self.project(meta.id))?;
        Ok(meta)
    }

    pub fn import(&self, source: &Path) -> Result<Meta> {
        let extracted;
        let source = if source.is_dir() {
            source
        } else if source.file_name().is_some_and(|name| name == "level.dat") {
            source.parent().context("level.dat 缺少父目录")?
        } else {
            extracted = tempfile::tempdir_in(&self.root)?;
            unzip(source, extracted.path())?;
            &find_world(extracted.path(), 0)?
        };
        let level = minecraft::read_level(source)?;
        let name = minecraft::level_name(&level)?;
        let mut meta = match fs::read(source.join(INFO)) {
            Ok(info) => {
                let mut meta: Meta =
                    serde_json::from_slice(&info).context("无法解析地图中的 Atlas 项目信息")?;
                meta.id = Uuid::new_v4();
                meta
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut meta = Meta::new(Details {
                    name: name.into(),
                    ..Details::default()
                });
                if let Ok(created) =
                    fs::metadata(source.join("level.dat")).and_then(|file| file.created())
                {
                    if let Ok(elapsed) = created.duration_since(std::time::UNIX_EPOCH) {
                        meta.created = elapsed.as_millis() as i64;
                    }
                }
                meta
            }
            Err(error) => return Err(error.into()),
        };
        if plain(&meta.details.name).trim().is_empty() {
            meta.details.name = "未命名地图".into();
        }
        let staging = tempfile::tempdir_in(&self.root)?;
        copy_dir(source, &staging.path().join("world"))?;
        World::open(&staging.path().join("world"))?;
        minecraft::atomic_write(
            &staging.path().join("project.json"),
            &serde_json::to_vec_pretty(&meta)?,
        )?;
        fs::rename(staging.path(), self.project(meta.id))?;
        Ok(meta)
    }

    pub fn open(&self, meta: Meta) -> Result<Document> {
        let mut meta = meta;
        let project_file = self.project(meta.id).join("project.json");
        let raw_project = fs::read_to_string(&project_file).unwrap_or_default();
        let migrated_block_events = meta.migrate_block_events_to_graphs();
        let logic_backup = self
            .project(meta.id)
            .join("project.json.before-logic-events.bak");
        let made_logic_backup =
            if migrated_block_events && !raw_project.is_empty() && !logic_backup.exists() {
                minecraft::atomic_write(&logic_backup, raw_project.as_bytes())?;
                true
            } else {
                false
            };
        let has_retired_animation = raw_project_has_retired_animation(&raw_project);
        let backup = self
            .project(meta.id)
            .join("project.json.before-animation-v2.bak");
        let made_backup = if has_retired_animation && !backup.exists() {
            minecraft::atomic_write(&backup, raw_project.as_bytes())?;
            true
        } else {
            false
        };
        let scene_backup = self
            .project(meta.id)
            .join("project.json.before-scene-v2.bak");
        let made_scene_backup =
            if raw_project_needs_scene_migration(&raw_project) && !scene_backup.exists() {
                minecraft::atomic_write(&scene_backup, raw_project.as_bytes())?;
                true
            } else {
                false
            };
        meta.normalize();
        let world = self.world(meta.id);
        let dirty = made_logic_backup
            || made_backup
            || made_scene_backup
            || meta.entries.iter().any(|entry| {
                entry.kind == Kind::Creature
                    && entry.creature.trigger_near == entry.creature.trigger_click
            })
            || pack::needs_skin_rebuild(&world, &meta)
            || pack::needs_choice_rebuild(&world, &meta);
        Ok(Document {
            world: World::open(&world)?,
            meta,
            dirty,
        })
    }

    pub fn save(&self, doc: &mut Document, cover: &Cover) -> Result<()> {
        validate_details(&doc.meta.details)?;
        doc.meta.placed_blocks.retain_mut(|block| {
            let Some(state) = doc.world.edits.get(&block.position) else {
                return true;
            };
            if minecraft::is_air(state) {
                return false;
            }
            block.state.clone_from(state);
            true
        });
        doc.meta.normalize();
        for entry in &mut doc.meta.entries {
            if entry.kind == Kind::Creature {
                entry
                    .creature
                    .set_story_trigger(entry.creature.story_trigger());
            }
        }
        let generated = pack::build(&doc.meta, &self.project(doc.meta.id))?;
        doc.world.save()?;
        generated.write(&self.project(doc.meta.id), &doc.meta, cover)?;
        doc.dirty = false;
        Ok(())
    }

    pub fn export(&self, meta: &Meta, target: &Path) -> Result<()> {
        let project = self.project(meta.id);
        let world = self.world(meta.id);
        ensure!(!target.starts_with(&project), "请选择项目目录外的 ZIP 位置");
        if pack::needs_choice_rebuild(&world, meta) {
            write_project(&project, meta, &Cover::Keep)?;
        } else if pack::needs_skin_rebuild(&world, meta) {
            pack::build(meta, &project)?.write_resources(&world)?;
        }
        let parent = target.parent().context("ZIP 缺少父目录")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut zip = ZipWriter::new(temp.as_file_mut());
        let prefix = format!("Atlas - {}", filename(&meta.details.name));
        zip_dir(&mut zip, &world, &prefix)?;
        zip.finish()?;
        temp.persist(target).context("无法写入导出的 ZIP")?;
        Ok(())
    }

    pub fn remove(&self, id: Uuid) -> Result<()> {
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash)?;
        fs::rename(
            self.project(id),
            trash.join(format!("{}-{id}", minecraft::now())),
        )?;
        Ok(())
    }
}

fn raw_project_has_retired_animation(raw: &str) -> bool {
    fn animation(value: &Value) -> bool {
        if value
            .get("keyframes")
            .and_then(Value::as_array)
            .is_some_and(|frames| {
                frames
                    .iter()
                    .any(|frame| frame.get("command").is_some() || frame.get("sound").is_some())
            })
        {
            return true;
        }
        if value
            .get("actors")
            .and_then(Value::as_array)
            .is_some_and(|actors| !actors.is_empty())
        {
            return true;
        }
        let Some(timeline) = value.get("timeline").filter(|value| !value.is_null()) else {
            return false;
        };
        if timeline.get("camera").and_then(Value::as_bool) == Some(true)
            || timeline.get("audience").is_some()
        {
            return true;
        }
        timeline
            .get("tracks")
            .and_then(Value::as_array)
            .is_some_and(|tracks| {
                tracks.iter().any(|track| match track.get("subject") {
                    Some(Value::String(subject)) => subject == "Camera",
                    Some(subject) => subject.get("Camera").is_some(),
                    None => false,
                })
            })
    }

    let Ok(meta) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    meta.get("entries")
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry.get("animation").is_some_and(animation)
                    || entry
                        .get("animation_presets")
                        .and_then(Value::as_array)
                        .is_some_and(|presets| {
                            presets
                                .iter()
                                .any(|preset| preset.get("animation").is_some_and(animation))
                        })
            })
        })
}

fn raw_project_needs_scene_migration(raw: &str) -> bool {
    let Ok(meta) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    meta.get("entries")
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries.iter().any(|entry| {
                let animation_needs = |animation: &Value| {
                    animation
                        .get("scene_version")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        < u64::from(crate::project::animation::ANIMATION_SCENE_VERSION)
                };
                (entry
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("animation"))
                    && entry.get("animation").is_some_and(animation_needs))
                    || entry
                        .get("animation_presets")
                        .and_then(Value::as_array)
                        .is_some_and(|presets| {
                            presets
                                .iter()
                                .any(|preset| preset.get("animation").is_some_and(animation_needs))
                        })
            })
        })
}

pub fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .collect::<Vec<_>>()
        .join("/")
}

pub fn sanitize_segment(text: &str) -> String {
    let cleaned: String = plain(text)
        .chars()
        .take(64)
        .map(|character| {
            if "<>:\"/\\|?*".contains(character) || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches(['.', ' ']).trim();
    if cleaned.is_empty() {
        "新建".into()
    } else {
        cleaned.to_owned()
    }
}

pub fn join_path(parent: &str, name: &str) -> String {
    let parent = normalize_path(parent);
    let name = name.trim().trim_matches('/');
    if parent.is_empty() {
        name.to_owned()
    } else if name.is_empty() {
        parent
    } else {
        format!("{parent}/{name}")
    }
}

pub fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub fn file_label(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

pub fn numbered_path(path: &str, number: u32) -> String {
    let (stem, extension) = split_extension(path);
    format!("{stem} {number}{extension}")
}

fn split_extension(path: &str) -> (&str, &str) {
    let name = file_label(path);
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !extension.is_empty()
                && extension.len() <= 8
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric()) =>
        {
            let cut = path.len() - name.len() + stem.len();
            (&path[..cut], &path[cut..])
        }
        _ => (path, ""),
    }
}

pub fn filename(name: &str) -> String {
    let short: String = plain(name)
        .chars()
        .take(48)
        .map(|character| {
            if "<>:\"/\\|?*".contains(character) || character.is_control() {
                '_'
            } else {
                character
            }
        })
        .collect();
    let short = short.trim_matches([' ', '.']);
    let base = short
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if short.is_empty()
        || matches!(
            base.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    {
        "Minecraft World".into()
    } else {
        short.into()
    }
}

pub fn load_cover(path: &Path) -> Result<Vec<u8>> {
    let image = image::ImageReader::open(path)?
        .with_guessed_format()?
        .decode()
        .context("无法读取封面图片")?;
    let mut output = Cursor::new(Vec::new());
    image
        .resize_to_fill(64, 64, FilterType::Lanczos3)
        .write_to(&mut output, ImageFormat::Png)?;
    Ok(output.into_inner())
}

/// 优先从客户端 JAR 读取原版 Steve / Alex 皮肤，找不到时用内置配色绘制。
pub fn default_skin(name: &str) -> Vec<[u8; 4]> {
    let suffix = "versions/1.19.4/1.19.4.jar";
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("VOXEL_ATLAS_MINECRAFT_JAR") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(path).join(".minecraft").join(suffix));
    }
    if let Some(path) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(path).join(".minecraft").join(suffix));
    }
    for path in candidates {
        if path.is_file() {
            if let Some(pixels) = skin::from_path(&path, name) {
                return pixels;
            }
        }
    }
    preset_skin(name).unwrap_or_default()
}

fn validate_details(details: &Details) -> Result<()> {
    ensure!(!plain(&details.name).trim().is_empty(), "请填写地图名称");
    ensure!(
        !details.name.chars().any(char::is_control),
        "地图名称须为单行文本"
    );
    ensure!(
        !details.author.chars().any(char::is_control),
        "地图作者须为单行文本"
    );
    Ok(())
}

pub fn valid_identifier(identifier: &str) -> bool {
    let Some((namespace, path)) = identifier.split_once(':') else {
        return false;
    };
    fn token(byte: u8) -> bool {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
    }
    !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(token)
        && path.bytes().all(|byte| token(byte) || byte == b'/')
}

fn code(character: char) -> Option<char> {
    let character = character.to_ascii_lowercase();
    "0123456789abcdefklmnor"
        .contains(character)
        .then_some(character)
}

pub fn legacy(input: &str) -> String {
    let mut chars = input.chars().peekable();
    let mut output = String::new();
    while let Some(character) = chars.next() {
        if let Some(style) = matches!(character, '&' | '§')
            .then(|| chars.peek().copied().and_then(code))
            .flatten()
        {
            output.push('§');
            output.push(style);
            chars.next();
        } else {
            output.push(character);
        }
    }
    output
}

pub const COLORS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

#[derive(Clone, Copy, Default)]
pub struct TextStyle {
    pub color: Option<usize>,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
    pub strikethrough: bool,
    pub obfuscated: bool,
}

pub fn segments(input: &str) -> Vec<(String, TextStyle)> {
    let legacy = legacy(input);
    let mut chars = legacy.chars().peekable();
    let mut style = TextStyle::default();
    let mut result = Vec::new();
    let mut current = String::new();
    while let Some(character) = chars.next() {
        if let Some(next) = (character == '§')
            .then(|| chars.peek().copied().and_then(code))
            .flatten()
        {
            if !current.is_empty() {
                result.push((std::mem::take(&mut current), style));
            }
            chars.next();
            if let Some(color) = next.to_digit(16) {
                style = TextStyle {
                    color: Some(color as usize),
                    ..TextStyle::default()
                };
            } else {
                match next {
                    'k' => style.obfuscated = true,
                    'l' => style.bold = true,
                    'm' => style.strikethrough = true,
                    'n' => style.underlined = true,
                    'o' => style.italic = true,
                    'r' => style = TextStyle::default(),
                    _ => {}
                }
            }
        } else {
            current.push(character);
        }
    }
    if !current.is_empty() {
        result.push((current, style));
    }
    result
}

pub fn plain(text: &str) -> String {
    segments(text).into_iter().map(|(text, _)| text).collect()
}

/// 把带 & 颜色代码的文本转换成聊天组件数组。
pub fn text_json(input: &str, fallback: Option<&str>) -> Vec<Value> {
    let mut parts = Vec::new();
    for (text, style) in segments(input) {
        let mut part = json!({
            "text": text, "bold": style.bold, "italic": style.italic,
            "underlined": style.underlined, "strikethrough": style.strikethrough, "obfuscated": style.obfuscated
        });
        if let Some(index) = style.color {
            part["color"] = json!(COLORS[index]);
        } else if let Some(fallback) = fallback {
            part["color"] = json!(fallback);
        }
        parts.push(part);
    }
    parts
}

fn component(input: &str) -> Value {
    let mut parts = vec![json!({"text": ""})];
    parts.extend(text_json(input, None));
    Value::Array(parts)
}

fn find_world(path: &Path, depth: u8) -> Result<PathBuf> {
    if path.join("level.dat").is_file() {
        return Ok(path.into());
    }
    let mut candidates = Vec::new();
    let mut queue = vec![(path.to_path_buf(), depth)];
    while let Some((dir, depth)) = queue.pop() {
        if depth >= 4 {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            if !item.file_type()?.is_dir() || item.file_name() == "__MACOSX" {
                continue;
            }
            let path = item.path();
            if path.join("level.dat").is_file() {
                candidates.push(path);
            } else {
                queue.push((path, depth + 1));
            }
        }
    }
    match candidates.len() {
        0 => bail!("ZIP 中找不到 Minecraft Java 世界的 level.dat"),
        1 => Ok(candidates.remove(0)),
        _ => bail!("ZIP 含有多个世界，请分别导入"),
    }
}

fn skip_file(name: &std::ffi::OsStr) -> bool {
    name == "session.lock"
}

fn copy_dir(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = target.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() && !skip_file(&entry.file_name()) {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn unzip(source: &Path, target: &Path) -> Result<()> {
    let mut archive = ZipArchive::new(File::open(source)?).context("无法打开 ZIP")?;
    for index in 0..archive.len() {
        let mut item = archive.by_index(index)?;
        let relative = item.enclosed_name().context("ZIP 包含不安全的文件路径")?;
        ensure!(
            relative.components().all(|part| match part {
                std::path::Component::Normal(name) => {
                    name.to_str().is_some_and(|name| {
                        !name.contains([':', '\\']) && !name.trim_end_matches(['.', ' ']).is_empty()
                    })
                }
                _ => false,
            }),
            "ZIP 包含不安全的文件路径"
        );
        let path = target.join(relative);
        ensure!(!item.is_symlink(), "ZIP 包含符号链接");
        if item.is_dir() {
            fs::create_dir_all(path)?;
        } else {
            fs::create_dir_all(path.parent().context("ZIP 路径无效")?)?;
            io::copy(
                &mut item,
                &mut File::options().write(true).create_new(true).open(path)?,
            )?;
        }
    }
    Ok(())
}

fn zip_dir<T: Write + Seek>(zip: &mut ZipWriter<T>, dir: &Path, prefix: &str) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.add_directory(format!("{prefix}/"), options)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let path = format!("{prefix}/{}", name.to_str().context("文件名必须是 UTF-8")?);
        if kind.is_dir() {
            zip_dir(zip, &entry.path(), &path)?;
        } else if kind.is_file() && !skip_file(&name) {
            zip.start_file(
                path,
                options.large_file(entry.metadata()?.len() >= u64::from(u32::MAX)),
            )?;
            io::copy(&mut File::open(entry.path())?, zip)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_projects_get_a_file_tree() {
        let json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "created": 0,
            "details": {"name": "旧项目", "description": "", "author": ""},
            "entries": [
                {"id": "00000000-0000-0000-0000-000000000002", "kind": "Block",
                 "name": "&a玉块", "identifier": "minecraft:stone"},
                {"id": "00000000-0000-0000-0000-000000000003", "kind": "Block",
                 "name": "&a玉块", "identifier": "minecraft:dirt"}
            ],
            "bindings": []
        }"#;
        let mut meta: Meta = serde_json::from_str(json).expect("旧项目必须能读取");
        meta.normalize();
        assert_eq!(meta.entries[0].path, "方块/玉块");
        assert_eq!(meta.entries[1].path, "方块/玉块 2");
        assert!(meta.folders.contains(&"方块".to_owned()));
        assert!(meta.entries[0].dialogue.lines.len() == 1);
    }

    #[test]
    fn block_events_compile_to_commands() {
        let event = BlockEvent {
            kind: BlockEventKind::Click,
            actions: vec![
                Action::teleport(),
                Action::effect(),
                Action::title(),
                Action::message(),
            ],
            script: String::new(),
        };
        let commands: Vec<_> = event.actions.iter().flat_map(Action::commands).collect();
        assert_eq!(commands[0], "tp @s 0 64 0");
        assert_eq!(commands[1], "effect give @s minecraft:regeneration 5 0");
        assert!(commands
            .iter()
            .any(|line| line.starts_with("title @a times")));
        assert!(commands
            .iter()
            .any(|line| line.starts_with("tellraw @s") && line.contains("\"color\":\"yellow\"")));
        for action in &event.actions {
            assert!(action.validate().is_ok(), "默认动作必须有效");
        }
    }

    #[test]
    fn action_validation_rejects_broken_targets() {
        let mut action = Action::give();
        if let Action::Give { item, .. } = &mut action {
            *item = "minecraft:not a real item".into();
        }
        assert!(action.validate().is_err());
        let mut action = Action::teleport();
        if let Action::Teleport { selector, .. } = &mut action {
            *selector = "not a selector".into();
        }
        assert!(action.validate().is_err());
    }

    #[test]
    fn events_match_the_block_kind() {
        assert_eq!(
            block_use("minecraft:oak_button[powered=false]"),
            BlockUse::Button
        );
        assert_eq!(
            block_use("minecraft:stone_pressure_plate"),
            BlockUse::PressurePlate
        );
        assert_eq!(block_use("minecraft:lever"), BlockUse::Lever);
        assert_eq!(block_use("minecraft:oak_door"), BlockUse::Door);
        assert_eq!(block_use("minecraft:oak_trapdoor"), BlockUse::Door);
        assert_eq!(block_use("minecraft:chest"), BlockUse::Interactive);
        assert_eq!(block_use("minecraft:white_bed"), BlockUse::Interactive);
        assert_eq!(block_use("minecraft:stone"), BlockUse::Other);

        // 有 powered 的方块只给按下 / 松开 / 挖掘，避免右键同时触发点击。
        assert_eq!(
            available_events("minecraft:oak_button"),
            vec![
                BlockEventKind::Press,
                BlockEventKind::Release,
                BlockEventKind::Break
            ]
        );
        assert_eq!(
            available_events("minecraft:stone_pressure_plate"),
            vec![
                BlockEventKind::Press,
                BlockEventKind::Release,
                BlockEventKind::Break
            ]
        );
        assert_eq!(
            available_events("minecraft:stone"),
            vec![BlockEventKind::Click, BlockEventKind::Break]
        );

        assert_eq!(
            BlockEventKind::Press.label_for(BlockUse::PressurePlate),
            "踏下压力板"
        );
        assert_eq!(
            BlockEventKind::Release.label_for(BlockUse::PressurePlate),
            "离开压力板"
        );
        assert_eq!(
            BlockEventKind::Press.label_for(BlockUse::Button),
            "点击按钮"
        );
        assert_eq!(
            BlockEventKind::Release.label_for(BlockUse::Button),
            "松开按钮"
        );
        assert_eq!(
            BlockEventKind::Click.label_for(BlockUse::Interactive),
            "打开 / 使用方块"
        );
        assert_eq!(
            BlockEventKind::Click.label_for(BlockUse::Door),
            "打开 / 关闭门"
        );
        assert_eq!(BlockEventKind::Break.label_for(BlockUse::Other), "挖掘方块");
    }
}
