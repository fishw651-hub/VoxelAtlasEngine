use super::*;
use crate::project::{AnimationOperation, ItemChoice, LogicKind as K, LogicNode, LOGIC_CONDITIONS};

struct Logic<'a> {
    pack: &'a mut Pack,
    meta: &'a Meta,
    objectives: BTreeMap<String, String>,
    tick: String,
    listeners: BTreeMap<String, Vec<String>>,
    triggers: BTreeMap<String, Vec<String>>,
    freeze: bool,
    mining: bool,
    trace: bool,
}

struct LogicItem {
    id: String,
    nbt: Option<String>,
}

impl LogicItem {
    fn command_item(&self) -> String {
        self.nbt
            .as_ref()
            .map_or_else(|| self.id.clone(), |nbt| format!("{}{nbt}", self.id))
    }
}

impl Pack {
    pub(super) fn logic(&mut self, meta: &Meta) -> Result<(String, String)> {
        self.compile_logic(meta, false)
    }

    pub(super) fn write_logic_trace(meta: &Meta, world: &Path) -> Result<()> {
        let mut pack = Self::default();
        pack.compile_logic(meta, true)?;
        let directory = world.join("datapacks/voxel_atlas");
        for (path, body) in pack.files {
            if path.starts_with(&format!("{FUNCTIONS}/logic/")) {
                minecraft::atomic_write(&directory.join(path), &body)?;
            }
        }
        Ok(())
    }

    fn compile_logic(&mut self, meta: &Meta, trace: bool) -> Result<(String, String)> {
        let mut compiler = Logic {
            pack: self,
            meta,
            objectives: BTreeMap::new(),
            tick: String::new(),
            listeners: BTreeMap::new(),
            triggers: BTreeMap::new(),
            freeze: false,
            mining: false,
            trace,
        };
        // Animation cues broadcast through the same listener bus as the logic
        // graph's Broadcast node. Registering their names here makes a cue a
        // harmless no-op when no Receive node listens, instead of calling a
        // function that was never generated.
        for entry in &meta.entries {
            for animation in std::iter::once(&entry.animation).chain(
                entry
                    .animation_presets
                    .iter()
                    .map(|preset| &preset.animation),
            ) {
                if let Some(timeline) = animation.timeline.as_ref() {
                    for cue in &timeline.cues {
                        if let AnimationOperation::Broadcast { channel } = &cue.action {
                            compiler
                                .listeners
                                .entry(broadcast(channel.as_str())?)
                                .or_default();
                        }
                    }
                }
            }
        }
        for entry in &meta.entries {
            if entry.logic.is_empty() {
                continue;
            }
            compiler
                .graph(entry)
                .with_context(|| format!("逻辑图「{}」", entry.name))?;
        }
        compiler.finish()
    }
}

impl Logic<'_> {
    fn item_match(&self, node: &LogicNode) -> Result<LogicItem> {
        match node.item.as_ref() {
            Some(ItemChoice::Vanilla(id)) => Ok(LogicItem {
                id: identifier(id)?.to_owned(),
                nbt: None,
            }),
            Some(ItemChoice::Project(id)) => {
                let entry = self
                    .meta
                    .entry(*id)
                    .filter(|entry| entry.kind == Kind::Item)
                    .context("物品参数引用的项目物品不存在")?;
                if let Some(vanilla) = entry.item.as_ref().and_then(|item| item.vanilla.as_ref()) {
                    return Ok(LogicItem {
                        id: identifier(vanilla.base.trim())?.to_owned(),
                        nbt: None,
                    });
                }
                let item = entry.item.as_ref().context("项目物品缺少物品配置")?;
                Ok(LogicItem {
                    id: format!("minecraft:{}", item.carrier()),
                    nbt: Some(format!("{{VAItem:\"{}\"}}", entry.id.simple())),
                })
            }
            None if node.kind == K::ItemGain => {
                bail!("请先为这个“获得物品”事件选择项目物品或原版物品")
            }
            None => Ok(LogicItem {
                id: identifier(node.arg(0))?.to_owned(),
                nbt: None,
            }),
        }
    }

    fn graph(&mut self, entry: &Entry) -> Result<()> {
        ensure!(
            entry.logic.nodes.len() <= 256,
            "每张逻辑图最多支持 256 个节点"
        );
        let root = format!("logic/{}", entry.id);
        let mut checked = HashSet::new();
        for node in &entry.logic.nodes {
            ensure!(checked.insert(node.id), "有重复的节点 ID");
        }
        for node in &entry.logic.nodes {
            check_links(
                node.id,
                &entry.logic.nodes,
                &mut HashSet::new(),
                &mut HashSet::new(),
            )?;
        }
        let mut calls = String::new();
        for node in &entry.logic.nodes {
            let path = format!("{root}/{}", node.id.simple());
            let next = call_node(&root, node.next);
            let other = call_node(&root, node.other);
            if node.kind.lane() == 0 {
                if next.is_empty() {
                    continue;
                }
                self.pack.function(
                    &path,
                    format!("{}{next}", trace_record(self.trace, &path, "input")),
                );
                self.input(entry, node, &path, &mut calls)
                    .with_context(|| format!("节点「{}」", node.kind.label()))?;
            } else {
                let code = self
                    .operation(node, &path, &next, &other)
                    .with_context(|| format!("节点「{}」", node.kind.label()))?;
                let status = if (node.kind.reference().is_some()
                    || matches!(node.kind, K::Story | K::Preset))
                    && node.reference.is_none()
                {
                    "missing"
                } else {
                    "run"
                };
                self.pack.function(
                    &path,
                    format!("{}{code}", trace_record(self.trace, &path, status)),
                );
            }
        }
        if !calls.is_empty() {
            let object = format!("{FUNCTIONS}/objects/{}.mcfunction", entry.id);
            self.pack
                .files
                .entry(object)
                .or_default()
                .extend_from_slice(calls.as_bytes());
        }
        Ok(())
    }

    fn objective(&mut self, name: &str, criterion: &str) -> Result<()> {
        ensure!(
            valid_score(name) && name.len() <= 16,
            "记分板名称无效：{name}"
        );
        if let Some(previous) = self.objectives.get(name) {
            ensure!(previous == criterion, "记分板「{name}」的类型冲突");
        } else {
            self.objectives
                .insert(name.to_owned(), criterion.to_owned());
        }
        Ok(())
    }

    fn input(
        &mut self,
        entry: &Entry,
        node: &LogicNode,
        path: &str,
        calls: &mut String,
    ) -> Result<()> {
        let a = node.arg(0);
        let short = short_id(entry.id, node);
        let call = format!("function voxel_atlas:{path}");
        match node.kind {
            K::Call => calls.push_str(&format!("{call}\n")),
            K::Tick => self
                .tick
                .push_str(&format!("execute as @a at @s run {call}\n")),
            K::Enter | K::Leave => {
                if node.reference.is_none() {
                    return Ok(());
                }
                let region = self.entry_ref(node, Kind::Region)?.id;
                // The copied pack already contains the region entry points and their calls.
                if self.trace {
                    return Ok(());
                }
                let event = if node.kind == K::Enter {
                    "enter"
                } else {
                    "leave"
                };
                self.pack
                    .files
                    .get_mut(&format!("{FUNCTIONS}/regions/{region}/{event}.mcfunction"))
                    .context("区域事件缺少入口")?
                    .extend_from_slice(format!("execute at @s run {call}\n").as_bytes());
            }
            K::Place => {
                self.advancement(path, "placed_block", json!({"block": identifier(a)?}))?;
            }
            K::Inventory => self.advancement(path, "inventory_changed", json!({}))?,
            K::HitItem => {
                let item = self.item_match(node)?;
                let mut mainhand = json!({"items":[item.id]});
                if let Some(nbt) = &item.nbt {
                    mainhand["nbt"] = json!(nbt);
                }
                self.advancement(
                    path,
                    "player_hurt_entity",
                    json!({"player":{"equipment":{"mainhand":mainhand}}}),
                )?;
            }
            K::Break | K::UseItem => {
                let criterion = if node.kind == K::Break {
                    "mined"
                } else {
                    "used"
                };
                let stat = format!("minecraft.{criterion}:{}", identifier(a)?.replace(':', "."));
                self.objective(&short, &stat)?;
                let reset = format!("{path}/event");
                self.pack.function(
                    &reset,
                    format!("scoreboard players set @s {short} 0\n{call}\n"),
                );
                self.tick.push_str(&format!("execute as @a[scores={{{short}=1..}}] at @s run function voxel_atlas:{reset}\n"));
            }
            K::Health | K::Hunger | K::Slot => {
                let previous = format!("{short}p");
                self.objective(&previous, "dummy")?;
                match node.kind {
                    K::Health => self.objective(&short, "health")?,
                    K::Hunger => self.objective(&short, "food")?,
                    K::Slot => {
                        self.objective(&short, "dummy")?;
                        self.tick.push_str(&format!("execute as @a store result score @s {short} run data get entity @s SelectedItemSlot\n"));
                    }
                    _ => unreachable!(),
                }
                let changed = format!("{path}/changed");
                self.pack.function(
                    &changed,
                    format!("scoreboard players operation @s {previous} = @s {short}\n{call}\n"),
                );
                self.tick.push_str(&format!(
                    "execute as @a if score @s {short} = @s {short} unless score @s {previous} = @s {previous} run scoreboard players operation @s {previous} = @s {short}\n\
                     execute as @a at @s if score @s {short} = @s {short} unless score @s {short} = @s {previous} run function voxel_atlas:{changed}\n"
                ));
            }
            K::SelectItem => {
                let id = identifier(a)?;
                let item = format!("SelectedItem:{{id:\"{id}\"}}");
                let selected = format!("{path}/selected");
                self.pack
                    .function(&selected, format!("tag @s add {short}\n{call}\n"));
                self.tick.push_str(&format!(
                    "tag @a[tag={short},nbt=!{{{item}}}] remove {short}\n\
                     execute as @a[tag=!{short},nbt={{{item}}}] at @s run function voxel_atlas:{selected}\n"
                ));
            }
            K::Button => {
                let position = coords(a)?;
                let block = identifier(node.arg(1))?;
                ensure!(block.ends_with("_button"), "请选择原版按钮");
                self.objective("va_logic_tmp", "dummy")?;
                let run = format!("{path}/press");
                self.pack.function(&run, format!("scoreboard players set #{short} va_logic_tmp 1\nexecute as @p[distance=..6] at @s run {call}\n"));
                self.tick.push_str(&format!(
                    "execute in minecraft:overworld unless block {position} {block}[powered=true] run scoreboard players set #{short} va_logic_tmp 0\n\
                     execute in minecraft:overworld positioned {position} if block {position} {block}[powered=true] unless score #{short} va_logic_tmp matches 1 run function voxel_atlas:{run}\n"
                ));
                ensure!(
                    position
                        .split_whitespace()
                        .all(|axis| axis.parse::<i32>().is_ok()),
                    "按钮事件需要整数绝对坐标"
                );
            }
            K::Command => {
                self.objective(a, "trigger")?;
                self.triggers
                    .entry(a.into())
                    .or_default()
                    .push(format!("{call}\n"));
            }
            K::Receive => self
                .listeners
                .entry(broadcast(a)?)
                .or_default()
                .push(format!("{call}\n")),
            K::BlockEvent => {
                // The placed-block detector invokes this node directly. It must
                // not register another global listener.
            }
            K::ItemGain => {
                let item = self.item_match(node)?;
                let digest = &short[3..];
                let current = format!("vc{}", &digest[..12]);
                let previous = format!("vp{}", &digest[..12]);
                let seen = format!("va_gain_{digest}");
                self.objective(&current, "dummy")?;
                self.objective(&previous, "dummy")?;
                let init = format!("{path}/init");
                let changed = format!("{path}/changed");
                self.pack.function(
                    &init,
                    format!(
                        "scoreboard players operation @s {previous} = @s {current}\ntag @s add {seen}\n"
                    ),
                );
                self.pack.function(
                    &changed,
                    format!("scoreboard players operation @s {previous} = @s {current}\n{call}"),
                );
                let item_text = item.command_item();
                self.tick.push_str(&format!(
                    "execute as @a store result score @s {current} run clear @s {item_text} 0\n\
                     execute as @a[tag=!{seen}] run function voxel_atlas:{init}\n\
                     execute as @a[tag={seen}] if score @s {current} > @s {previous} run function voxel_atlas:{changed}\n\
                     execute as @a[tag={seen}] unless score @s {current} > @s {previous} run scoreboard players operation @s {previous} = @s {current}\n"
                ));
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn advancement(&mut self, path: &str, trigger: &str, conditions: Value) -> Result<()> {
        self.pack.function(&format!("{path}/event"), format!(
            "execute at @s run function voxel_atlas:{path}\nadvancement revoke @s only voxel_atlas:{path}\n"
        ));
        self.pack.data_json(&format!("data/voxel_atlas/advancements/{path}.json"), &json!({
            "criteria":{"event":{"trigger":format!("minecraft:{trigger}"),"conditions":conditions}},
            "rewards":{"function":format!("voxel_atlas:{path}/event")}
        }))
    }

    fn operation(
        &mut self,
        node: &LogicNode,
        path: &str,
        next: &str,
        other: &str,
    ) -> Result<String> {
        let a = node.arg(0);
        let b = node.arg(1);
        let c = node.arg(2);
        let d = node.arg(3);
        let e = node.arg(4);
        // Unconnected nodes are drafts and should not block saving a graph.
        let drafts = node.kind.reference().is_some() || matches!(node.kind, K::Story | K::Preset);
        if drafts && node.reference.is_none() {
            return Ok(next.to_owned());
        }
        let command = match node.kind {
            K::If | K::While => {
                ensure!(LOGIC_CONDITIONS.contains(&a), "未知条件类型「{a}」");
                ensure!(!b.is_empty(), "条件缺少参数");
                self.objective("va_logic_tmp", "dummy")?;
                let test = format!("{} {a} {}", if c == "是" { "unless" } else { "if" }, line(b)?);
                let score = format!("#{}", node.id.simple());
                if node.kind == K::If {
                    self.pack.function(&format!("{path}/true"), format!("{}{next}", trace_record(self.trace, path, "true")));
                    self.pack.function(&format!("{path}/false"), format!("{}{other}", trace_record(self.trace, path, "false")));
                    return Ok(format!(
                        "execute store success score {score} va_logic_tmp {test}\n\
                         execute if score {score} va_logic_tmp matches 1 run function voxel_atlas:{path}/true\n\
                         execute if score {score} va_logic_tmp matches 0 run function voxel_atlas:{path}/false\n"
                    ));
                }
                let count: u8 = value(d, 1, 64)?;
                let branch = format!("{path}/body");
                let step = format!("{path}/step");
                let remaining = format!("#loop{}", node.id.simple());
                self.pack.function(&step, format!("execute if score {remaining} va_logic_tmp matches 1.. {test} run function voxel_atlas:{branch}\n"));
                self.pack.function(&branch, format!("{}scoreboard players remove {remaining} va_logic_tmp 1\n{next}function voxel_atlas:{step}\n", trace_record(self.trace, path, "loop")));
                return Ok(format!("scoreboard players set {remaining} va_logic_tmp {count}\nfunction voxel_atlas:{step}\n{}{other}", trace_record(self.trace, path, "done")));
            }
            K::Title => format!("title {} title {}", target(a)?, message(b)),
            K::Chat => {
                let mut text = message(b);
                if !c.is_empty() {
                    self.objective(c, "trigger")?;
                    text["clickEvent"] = json!({"action":"run_command","value":format!("/trigger {c}")});
                }
                format!("tellraw {} {text}", target(a)?)
            }
            K::Teleport => format!("tp {} {}", target(a)?, coords(b)?),
            K::TeleportMob => format!("execute as {} at @s if entity {} run tp @s {}", target(a)?, self.mob(node)?, self.mob(node)?),
            K::Face => format!("execute as {} at @s if entity @e[type={},distance=0..,limit=1] run tp @s ~ ~ ~ facing entity @e[type={},distance=0..,sort=nearest,limit=1] eyes", target(a)?, identifier(b)?, identifier(b)?),
            K::Move => {
                self.freeze = true;
                let function = if b == "解锁" { "unfreeze" } else { "freeze" };
                format!("execute as {} at @s run function voxel_atlas:logic/{function}", target(a)?)
            }
            K::Mining => {
                self.mining = true;
                let function = if b == "恢复" { "mining_restore" } else { "mining_restrict" };
                format!("execute as {} run function voxel_atlas:logic/{function}", target(a)?)
            }
            K::Effect => format!("effect give {} {} {} {}", target(a)?, identifier(b)?, value(c, 1u32, 1_000_000)?, value(d, 0u8, 255)?),
            K::SetBlock => format!("setblock {} {}", coords(a)?, block(b)?),
            K::Fill => format!("fill {} {} {} {}", coords(a)?, coords(b)?, block(c)?, choice(d, &["replace", "destroy", "keep", "hollow", "outline"])?),
            K::Give | K::Clear => {
                let name = if node.kind == K::Give { "give" } else { "clear" };
                format!("{name} {} {} {}", target(a)?, identifier(b)?, value(c, 1u32, 6400)?)
            }
            K::GiveProject => format!("execute as {} run function voxel_atlas:items/{}/give", target(a)?, self.entry_ref(node, Kind::Item)?.id),
            K::Heal => format!("effect give {} minecraft:instant_health 1 {} true", target(a)?, value(b, 0u8, 6)?),
            K::Feed => format!("effect give {} minecraft:saturation 1 {} true", target(a)?, value(b, 1u8, 20)? - 1),
            K::MaxHealth => format!("execute as {} run attribute @s minecraft:generic.max_health base set {}", target(a)?, value(b, 1u32, 1024)?),
            K::Equip => {
                ensure!(b.starts_with("weapon.") || b.starts_with("armor.") || b.starts_with("hotbar.") || b.starts_with("inventory."), "请选择有效的背包槽位");
                format!("item replace entity {} {} with {} {}", target(a)?, token(b)?, identifier(c)?, value(d, 1u8, 64)?)
            }
            K::Animation | K::Function => {
                let kind = node.kind.reference().context("缺少资源类型")?;
                format!("function voxel_atlas:objects/{}", self.entry_ref(node, kind)?.id)
            }
            K::Preset => {
                let id = node.reference.context("请选择动画预设")?;
                ensure!(self.meta.animation_presets().any(|(_, preset)| preset.id == id), "动画预设不存在");
                format!("function voxel_atlas:animations/{id}/play")
            }
            K::Spawn => format!("execute positioned {} run function voxel_atlas:objects/{}", coords(a)?, self.entry_ref(node, Kind::Creature)?.id),
            K::Kill => format!("kill {}", target(a)?),
            K::Locate => {
                self.objective(b, "dummy")?;
                format!("execute store result score @s {b} run locate structure {}", resource_or_tag(a)?)
            }
            K::Score => {
                self.objective(b, "dummy")?;
                let verb = choice(c, &["set", "add", "remove"])?;
                format!("scoreboard players {verb} {} {b} {}", score_holder(a)?, value(d, if verb == "set" { i32::MIN } else { 0 }, i32::MAX)?)
            }
            K::Math => {
                self.objective(b, "dummy")?;
                self.objective(e, "dummy")?;
                format!("scoreboard players operation {} {b} {} {} {e}", score_holder(a)?, choice(c, &["=", "+=", "-=", "*=", "/=", "%=", "<", ">", "><"])?, score_holder(d)?)
            }
            K::Sound => format!("playsound {} {} {} ~ ~ ~ {} {}", identifier(b)?, choice(c, &["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice"])?, target(a)?, value(d, 0., 100.)?, value(e, 0., 2.)?),
            K::Story => {
                let id = node.reference.context("请选择剧情")?;
                ensure!(self.meta.stories.iter().any(|story| story.id == id), "剧情节点不存在");
                format!("execute if entity @s[type=minecraft:player] run function voxel_atlas:stories/{id}/trigger")
            }
            K::Mode => format!("gamemode {} {}", choice(b, &["survival", "creative", "adventure", "spectator"])?, target(a)?),
            K::Camera => format!("execute as {} at @s if entity {} run function voxel_atlas:{path}/camera", target(a)?, self.mob(node)?),
            K::CameraReset => format!("execute as {} run spectate", target(a)?),
            K::Broadcast => {
                self.objective("va_logic_tmp", "dummy")?;
                let channel = broadcast(a)?;
                self.listeners.entry(channel.clone()).or_default();
                format!("execute unless score #broadcast va_logic_tmp matches 16.. run function voxel_atlas:logic/broadcast/{channel}")
            }
            K::Commands => {
                let mut body = String::new();
                for command in a.lines().map(str::trim).filter(|line| !line.is_empty()) {
                    body.push_str(command.trim_start_matches('/'));
                    body.push('\n');
                }
                body
            }
            K::Code => self
                .pack
                .script(&format!("{path}/code"), &node.kind.label(), a)?
                .map_or_else(String::new, |source| {
                    format!("function voxel_atlas:{source}\n")
                }),
            _ => unreachable!(),
        };
        if node.kind == K::Camera {
            let mob = self.mob(node)?;
            self.pack.function(
                &format!("{path}/camera"),
                format!("gamemode spectator @s\nspectate {mob} @s\n"),
            );
        }
        Ok(format!("{command}\n{next}"))
    }

    fn entry_ref(&self, node: &LogicNode, kind: Kind) -> Result<&Entry> {
        self.meta
            .entry(node.reference.context("请选择项目资源")?)
            .filter(|entry| entry.kind == kind)
            .context("项目资源不存在")
    }

    fn mob(&self, node: &LogicNode) -> Result<String> {
        let entry = self.entry_ref(node, Kind::Creature)?;
        Ok(format!(
            "@e[tag=va_npc_{},distance=0..,sort=nearest,limit=1]",
            entry.id.simple()
        ))
    }

    fn finish(mut self) -> Result<(String, String)> {
        for (channel, calls) in self.listeners {
            self.pack.function(&format!("logic/broadcast/{channel}"), format!(
                "scoreboard players add #broadcast va_logic_tmp 1\n{}scoreboard players remove #broadcast va_logic_tmp 1\n",
                calls.concat(),
            ));
        }
        for (name, calls) in self.triggers {
            self.pack.function(
                &format!("logic/command/{name}"),
                format!("scoreboard players set @s {name} 0\n{}", calls.concat()),
            );
            self.tick.push_str(&format!(
                "execute as @a[scores={{{name}=1..}}] at @s run function voxel_atlas:logic/command/{name}\nscoreboard players enable @a {name}\n"
            ));
        }
        if self.freeze {
            self.objectives.insert("va_lock".into(), "dummy".into());
            self.pack.freeze_logic();
            self.tick.push_str(
                "execute as @a[tag=va_frozen] at @s run function voxel_atlas:logic/lock_tick\n",
            );
        }
        if self.mining {
            self.pack.function(
                "logic/mining_restrict",
                concat!(
                    "tag @s[gamemode=survival] add va_mine_survival\n",
                    "tag @s[gamemode=creative] add va_mine_creative\n",
                    "gamemode adventure @s[tag=va_mine_survival]\n",
                    "gamemode adventure @s[tag=va_mine_creative]\n",
                ),
            );
            self.pack.function(
                "logic/mining_restore",
                concat!(
                    "gamemode survival @s[gamemode=adventure,tag=va_mine_survival]\n",
                    "gamemode creative @s[gamemode=adventure,tag=va_mine_creative]\n",
                    "tag @s remove va_mine_survival\n",
                    "tag @s remove va_mine_creative\n",
                ),
            );
        }
        let load = self
            .objectives
            .into_iter()
            .map(|(name, kind)| format!("scoreboard objectives add {name} {kind}\n"))
            .collect();
        Ok((load, self.tick))
    }
}

fn trace_record(enabled: bool, path: &str, event: &str) -> String {
    if !enabled {
        return String::new();
    }
    let message = json!([
        {"text": format!("[VA_TRACE] {} {event} ", path.trim_start_matches("logic/").replace('/', " "))},
        {"selector": "@s"}
    ]);
    format!("tellraw @a {message}\n")
}

impl Pack {
    fn freeze_logic(&mut self) {
        self.function(
            "logic/freeze",
            "execute unless entity @s[tag=va_frozen] run function voxel_atlas:logic/lock_init\n",
        );
        self.function("logic/lock_init", concat!(
            "scoreboard players add #next va_lock 1\n",
            "scoreboard players operation @s va_lock = #next va_lock\n",
            "summon minecraft:marker ~ ~ ~ {Tags:[\"va_lock_anchor\",\"va_lock_new\"]}\n",
            "scoreboard players operation @e[type=minecraft:marker,tag=va_lock_new,distance=0..,limit=1,sort=nearest] va_lock = @s va_lock\n",
            "tag @e[type=minecraft:marker,tag=va_lock_new,distance=0..] remove va_lock_new\n",
            "attribute @s minecraft:generic.movement_speed modifier add 183d6594-09e0-47dc-aea6-485a80411137 voxel_atlas.freeze -1 multiply\n",
            "tag @s add va_frozen\n",
        ));
        self.function("logic/lock_tick", concat!(
            "scoreboard players operation #owner va_lock = @s va_lock\n",
            "tag @s add va_lock_current\n",
            "execute as @e[type=minecraft:marker,tag=va_lock_anchor,distance=0..] if score @s va_lock = #owner va_lock at @s as @a[tag=va_lock_current,limit=1] unless entity @s[distance=..0.01] run tp @s ~ ~ ~\n",
            "tag @s remove va_lock_current\n",
        ));
        self.function("logic/unfreeze", concat!(
            "scoreboard players operation #owner va_lock = @s va_lock\n",
            "execute as @e[type=minecraft:marker,tag=va_lock_anchor,distance=0..] if score @s va_lock = #owner va_lock run kill @s\n",
            "attribute @s minecraft:generic.movement_speed modifier remove 183d6594-09e0-47dc-aea6-485a80411137\n",
            "tag @s remove va_frozen\n",
        ));
    }
}

fn check_links(
    id: Uuid,
    nodes: &[LogicNode],
    active: &mut HashSet<Uuid>,
    done: &mut HashSet<Uuid>,
) -> Result<()> {
    if done.contains(&id) {
        return Ok(());
    }
    let node = nodes
        .iter()
        .find(|node| node.id == id)
        .context("有连线指向已删除的节点")?;
    ensure!(active.insert(id), "节点连线形成环路，请使用循环节点");
    for target in [node.next, node.other].into_iter().flatten() {
        ensure!(
            nodes
                .iter()
                .any(|node| node.id == target && node.kind.lane() != 0),
            "事件输入不能接收执行连线"
        );
        check_links(target, nodes, active, done)?;
    }
    active.remove(&id);
    done.insert(id);
    Ok(())
}

fn call_node(root: &str, target: Option<Uuid>) -> String {
    target
        .map(|id| format!("function voxel_atlas:{root}/{}\n", id.simple()))
        .unwrap_or_default()
}

fn short_id(id: Uuid, node: &LogicNode) -> String {
    let mut hash = sha1::Sha1::new();
    hash.update(id.as_bytes());
    hash.update(node.id.as_bytes());
    hash.update(node.kind.label());
    hash.update(node.arg(0));
    let digest = format!("{:x}", hash.finalize());
    format!("vl_{}", &digest[..12])
}

fn message(text: &str) -> Value {
    let mut parts = Vec::new();
    for (index, chunk) in text.split("{player}").enumerate() {
        if index != 0 {
            parts.push(json!({"selector":"@s"}));
        }
        parts.extend(text_json(chunk, None));
    }
    json!({"text":"", "extra":parts})
}

pub(super) fn broadcast(name: &str) -> Result<String> {
    ensure!(!name.is_empty(), "广播名称不能为空");
    Ok(format!("{:x}", sha1::Sha1::digest(name.as_bytes())))
}

fn value<T: std::str::FromStr + PartialOrd + Copy>(text: &str, min: T, max: T) -> Result<T> {
    let parsed = text
        .parse::<T>()
        .ok()
        .with_context(|| format!("数值无效「{text}」"))?;
    ensure!(parsed >= min && parsed <= max, "数值超出范围「{text}」");
    Ok(parsed)
}

fn choice<'a>(arg: &'a str, choices: &[&str]) -> Result<&'a str> {
    ensure!(choices.contains(&arg), "选项无效「{arg}」");
    Ok(arg)
}

fn line(arg: &str) -> Result<&str> {
    ensure!(!arg.contains(['\r', '\n', '\0']), "单个参数不可包含换行");
    Ok(arg)
}

fn token(arg: &str) -> Result<&str> {
    ensure!(
        !arg.is_empty() && !arg.chars().any(char::is_whitespace),
        "无效参数「{arg}」"
    );
    line(arg)
}

fn target(arg: &str) -> Result<&str> {
    line(arg)?;
    ensure!(script::valid_selector(arg), "目标选择器无效");
    Ok(arg)
}

fn score_holder(arg: &str) -> Result<&str> {
    if let Some(name) = arg.strip_prefix('#') {
        ensure!(
            valid_score(name) && name.len() < 40,
            "全局变量持有者名称无效"
        );
        return Ok(arg);
    }
    target(arg)
}

fn identifier(arg: &str) -> Result<&str> {
    ensure!(valid_identifier(arg), "资源 ID 无效「{arg}」");
    Ok(arg)
}

fn resource_or_tag(arg: &str) -> Result<&str> {
    identifier(arg.strip_prefix('#').unwrap_or(arg))?;
    Ok(arg)
}

fn block(arg: &str) -> Result<&str> {
    identifier(minecraft::block_name(arg))?;
    token(arg)
}

fn coords(arg: &str) -> Result<&str> {
    line(arg)?;
    let coords: Vec<_> = arg.split_whitespace().collect();
    ensure!(
        coords.len() == 3
            && coords.iter().all(|axis| {
                if let Some(value) = axis.strip_prefix(['~', '^']) {
                    value.is_empty() || value.parse::<f64>().is_ok_and(f64::is_finite)
                } else {
                    axis.parse::<f64>().is_ok_and(f64::is_finite)
                }
            }),
        "坐标无效「{arg}」"
    );
    ensure!(
        !arg.contains('^') || coords.iter().all(|axis| axis.starts_with('^')),
        "局部坐标必须全部使用 ^"
    );
    Ok(arg)
}

use sha1::Digest;
