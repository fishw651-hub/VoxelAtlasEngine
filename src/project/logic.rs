use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const LOGIC_CONDITIONS: &[&str] = &[
    "entity",
    "block",
    "blocks",
    "score",
    "data",
    "predicate",
    "biome",
    "dimension",
    "loaded",
];

/// An item parameter keeps project references by UUID and vanilla resources by ID.
/// A project item is not flattened to its vanilla carrier when it is saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemChoice {
    Project(Uuid),
    Vanilla(String),
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogicGraph {
    pub nodes: Vec<LogicNode>,
}

impl LogicGraph {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn add(&mut self, kind: LogicKind) -> Uuid {
        let id = Uuid::new_v4();
        let index = self.nodes.len();
        self.nodes.push(LogicNode {
            id,
            kind,
            args: kind
                .defaults()
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            position: [
                48. + (index % 4) as f32 * 232.,
                52. + (index / 4) as f32 * 96.,
            ],
            next: None,
            other: None,
            reference: None,
            binding: None,
            item: None,
        });
        id
    }

    pub fn add_at(&mut self, kind: LogicKind, position: [f32; 2]) -> Uuid {
        let id = self.add(kind);
        if let Some(node) = self.nodes.iter_mut().find(|node| node.id == id) {
            node.position = position;
        }
        id
    }

    pub fn node(&self, id: Uuid) -> Option<&LogicNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: Uuid) -> Option<&mut LogicNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn forget(&mut self, removed: &[Uuid]) {
        for node in &mut self.nodes {
            if node.reference.is_some_and(|id| removed.contains(&id)) {
                node.reference = None;
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LogicNode {
    pub id: Uuid,
    pub kind: LogicKind,
    pub args: Vec<String>,
    pub position: [f32; 2],
    pub next: Option<Uuid>,
    pub other: Option<Uuid>,
    pub reference: Option<Uuid>,
    /// The placed-block binding for a block-event trigger. This is separate
    /// from `reference`, which points at project resources and is navigated by
    /// the inspector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<Uuid>,
    /// Typed item parameters. Legacy string arguments remain readable so old
    /// projects can migrate without resolving a custom item to its carrier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemChoice>,
}

impl LogicNode {
    pub fn arg(&self, index: usize) -> &str {
        self.args.get(index).map_or("", |value| value.trim())
    }

    pub fn block_event_kind(&self) -> Option<super::BlockEventKind> {
        (self.kind == LogicKind::BlockEvent)
            .then(|| super::BlockEventKind::from_key(self.arg(0)))
            .flatten()
    }
}

macro_rules! kinds {
    ($( $kind:ident, $lane:literal, $label:literal, $reference:expr, [$( $field:literal => $default:literal ),*]; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum LogicKind { $($kind),* }
        impl LogicKind {
            pub const ALL: &[Self] = &[$(Self::$kind),*];
            pub fn lane(self) -> usize { match self { $(Self::$kind => $lane),* } }
            pub fn label(self) -> &'static str { match self { $(Self::$kind => $label),* } }
            pub fn fields(self) -> &'static [&'static str] { match self { $(Self::$kind => &[$($field),*]),* } }
            pub fn defaults(self) -> &'static [&'static str] { match self { $(Self::$kind => &[$($default),*]),* } }
            pub fn reference(self) -> Option<super::Kind> { match self { $(Self::$kind => $reference),* } }
        }
    };
}

kinds! {
    Call, 0, "函数入口", None, [];
    Tick, 0, "游戏刻", None, [];
    Enter, 0, "进入区域", Some(super::Kind::Region), [];
    Leave, 0, "离开区域", Some(super::Kind::Region), [];
    Break, 0, "挖掘方块", None, ["方块 ID" => "minecraft:stone"];
    Place, 0, "放置方块", None, ["方块 ID" => "minecraft:stone"];
    Button, 0, "按下按钮", None, ["位置" => "0 64 0", "按钮 ID" => "minecraft:stone_button"];
    Health, 0, "血量变化", None, [];
    Hunger, 0, "饥饿值变化", None, [];
    Inventory, 0, "背包变化", None, [];
    Slot, 0, "快捷栏切换", None, [];
    SelectItem, 0, "切换到物品", None, ["物品 ID" => "minecraft:compass"];
    UseItem, 0, "右键使用物品", None, ["物品 ID（有使用统计的物品）" => "minecraft:carrot_on_a_stick"];
    HitItem, 0, "物品左键命中", None, ["主手物品 ID" => "minecraft:wooden_sword"];
    Command, 0, "注册命令", None, ["触发命令名" => "va_start"];
    Receive, 0, "收到广播", None, ["广播名" => "开始"];
    If, 1, "如果", None, ["条件类型" => "entity", "条件参数" => "@s", "取反" => "否"];
    While, 1, "当条件成立时循环", None, ["条件类型" => "entity", "条件参数" => "@s", "取反" => "否", "最多次数" => "10"];
    Title, 1, "显示标题", None, ["接收者" => "@s", "标题（{player} 为执行者名称）" => "{player}"];
    Chat, 1, "显示聊天消息", None, ["接收者" => "@s", "文本（{player} 为执行者名称）" => "你好，{player}", "可点击的 /trigger 名称（可空）" => ""];
    Teleport, 1, "传送到坐标", None, ["目标" => "@s", "坐标" => "~ ~ ~"];
    TeleportMob, 1, "传送到生物", Some(super::Kind::Creature), ["目标" => "@a"];
    Face, 1, "面向最近实体", None, ["目标" => "@a", "实体 ID" => "minecraft:zombie"];
    Move, 1, "锁定或恢复移动", None, ["玩家" => "@a", "锁定 / 解锁" => "锁定"];
    Mining, 1, "限制或恢复挖掘", None, ["玩家" => "@a", "限制 / 恢复" => "限制"];
    Effect, 1, "给予效果", None, ["目标" => "@s", "效果 ID" => "minecraft:speed", "秒" => "10", "等级（从 0 开始）" => "0"];
    SetBlock, 1, "放置方块", None, ["坐标" => "~ ~ ~", "方块及状态" => "minecraft:stone"];
    Fill, 1, "填充方块", None, ["起点" => "~ ~ ~", "终点" => "~2 ~2 ~2", "方块及状态" => "minecraft:stone", "模式" => "replace"];
    Give, 1, "给予原版物品", None, ["目标" => "@s", "物品 ID" => "minecraft:bread", "数量" => "1"];
    GiveProject, 1, "给予项目物品", Some(super::Kind::Item), ["目标" => "@s"];
    Clear, 1, "移除物品", None, ["目标" => "@s", "物品 ID" => "minecraft:bread", "数量" => "1"];
    Heal, 1, "恢复血量", None, ["玩家" => "@s", "治疗等级（每级 4 点起）" => "0"];
    Feed, 1, "恢复饥饿值", None, ["玩家" => "@s", "饥饿值增量（0 至 20）" => "4"];
    MaxHealth, 1, "设置最大血量", None, ["玩家" => "@s", "血量" => "20"];
    Equip, 1, "设置背包或装备槽", None, ["目标" => "@s", "槽位" => "weapon.offhand", "物品 ID" => "minecraft:shield", "数量" => "1"];
    Animation, 1, "播放动画文件", Some(super::Kind::Animation), [];
    Preset, 1, "播放动画预设", None, [];
    Function, 1, "执行项目函数", Some(super::Kind::Script), [];
    Spawn, 1, "生成项目生物", Some(super::Kind::Creature), ["坐标" => "~ ~ ~"];
    Kill, 1, "杀死玩家", None, ["玩家" => "@s"];
    Locate, 1, "查找最近结构", None, ["结构 ID" => "minecraft:village_plains", "保存距离到变量" => "distance"];
    Score, 1, "设置或增减变量", None, ["目标" => "@s", "变量" => "points", "set / add / remove" => "set", "数值" => "1"];
    Math, 1, "变量计算", None, ["目标" => "@s", "变量" => "points", "运算符（+=、-=、*=、/=、%= 等）" => "+=", "来源目标" => "@s", "来源变量" => "bonus"];
    Sound, 1, "播放音效或音乐", None, ["目标" => "@s", "音效 ID" => "minecraft:entity.experience_orb.pickup", "声源" => "master", "音量" => "1", "音调" => "1"];
    Story, 1, "触发剧情", None, [];
    Mode, 1, "设置游戏模式", None, ["玩家" => "@s", "游戏模式" => "adventure"];
    Camera, 1, "设置旁观摄像机", Some(super::Kind::Creature), ["玩家" => "@s"];
    CameraReset, 1, "结束旁观", None, ["玩家" => "@s"];
    Broadcast, 2, "发送广播", None, ["广播名" => "开始"];
    BlockEvent, 0, "方块事件", None, ["事件" => "Click"];
    ItemGain, 0, "获得物品", None, [];
    Commands, 1, "执行命令", None, ["命令（每行一条）" => ""];
    Code, 1, "运行脚本", None, ["脚本" => ""];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Action, BlockBinding, BlockEvent, Details, Meta};

    #[test]
    fn new_projects_always_have_a_default_graph() {
        let meta = Meta::new(Details::default());
        let default = meta.default_graph().expect("默认逻辑图");
        assert!(default.kind == super::super::Kind::Script);
        assert!(default.logic.nodes.is_empty());
    }

    #[test]
    fn block_event_creation_is_canonical_and_idempotent() {
        let mut meta = Meta::new(Details::default());
        let binding = Uuid::new_v4();
        meta.bindings.push(BlockBinding {
            id: binding,
            position: [0, 64, 0],
            block: "minecraft:oak_button[powered=false]".into(),
            preset: None,
            script: String::new(),
            events: Vec::new(),
        });
        let (graph, node) = meta
            .add_block_event(binding, super::super::BlockEventKind::Press)
            .expect("添加事件");
        assert_eq!(Some(graph), meta.default_graph);
        assert_eq!(
            meta.add_block_event(binding, super::super::BlockEventKind::Press),
            Some((graph, node))
        );
        let trigger = meta
            .entry(graph)
            .and_then(|entry| entry.logic.node(node))
            .expect("事件节点");
        assert_eq!(trigger.kind, LogicKind::BlockEvent);
        assert_eq!(trigger.binding, Some(binding));
        assert_eq!(
            trigger.block_event_kind(),
            Some(super::super::BlockEventKind::Press)
        );
    }

    #[test]
    fn legacy_block_events_move_into_the_graph_once() {
        let mut meta = Meta::new(Details::default());
        let binding = Uuid::new_v4();
        meta.bindings.push(BlockBinding {
            id: binding,
            position: [1, 65, 2],
            block: "minecraft:oak_button[powered=false]".into(),
            preset: None,
            script: String::new(),
            events: vec![BlockEvent {
                kind: super::super::BlockEventKind::Click,
                actions: vec![Action::message()],
                script: "say legacy".into(),
            }],
        });
        assert!(meta.migrate_block_events_to_graphs());
        assert!(meta.bindings[0].events.is_empty());
        assert!(meta.bindings[0].script.is_empty());
        let graph = meta.default_graph().expect("默认图");
        let trigger = graph
            .logic
            .nodes
            .iter()
            .find(|node| node.kind == LogicKind::BlockEvent)
            .expect("触发节点");
        assert_eq!(trigger.binding, Some(binding));
        assert_eq!(
            trigger.block_event_kind(),
            Some(super::super::BlockEventKind::Click)
        );
        assert!(graph
            .logic
            .nodes
            .iter()
            .any(|node| node.kind == LogicKind::Commands));
        assert!(graph
            .logic
            .nodes
            .iter()
            .any(|node| node.kind == LogicKind::Code));
        assert!(!meta.migrate_block_events_to_graphs(), "迁移不能重复运行");
    }

    #[test]
    fn item_choice_keeps_project_identity_after_serialization() {
        let id = Uuid::new_v4();
        let choice = ItemChoice::Project(id);
        let text = serde_json::to_string(&choice).unwrap();
        assert_eq!(serde_json::from_str::<ItemChoice>(&text).unwrap(), choice);
    }
}
