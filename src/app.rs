use crate::{
    minecraft::{self, Pos, AIR},
    project::{
        self, BlockBinding, BlockEvent, Cover, CreatureKind, Details, Document, Entry, Kind, Meta,
        RegionConfig, SkinConfig, Store,
    },
    terrain::{self, Atlas, Camera, Vertex},
};
use anyhow::{ensure, Result};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, FontId, Frame, Layout, Margin, Rect,
    RichText, Stroke, StrokeKind, Ui,
};
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

mod actions;
mod animation;
mod authoring;
mod block_preview;
mod decorations;
mod file_tree;
mod history;
mod item_editor;
mod logic_editor;
mod logic_templates;
mod logic_trace;
mod model_editor;
mod model_viewport;
mod navigation;
mod palette;
mod placed_block;
mod settings;
mod story;
mod widgets;
use authoring::inspector;
use file_tree::{file_tree, TreeState};
use palette::{drawer, DrawerState, Pick};
use story::{story_editor, StoryState};

const BG: Color32 = Color32::from_rgb(9, 9, 11);
const HEADER: Color32 = Color32::from_rgb(14, 14, 17);
const TITLEBAR: Color32 = Color32::from_rgb(24, 24, 28);
const PANEL: Color32 = Color32::from_rgb(18, 18, 21);
const INSET: Color32 = Color32::from_rgb(12, 12, 15);
const CONTROL: Color32 = Color32::from_rgb(28, 28, 33);
const CONTROL_HOVER: Color32 = Color32::from_rgb(38, 38, 44);
const SELECTED: Color32 = Color32::from_rgb(36, 36, 42);
const DANGER_BG: Color32 = Color32::from_rgb(48, 26, 28);
const LINE: Color32 = Color32::from_rgb(42, 42, 48);
const TEXT: Color32 = Color32::from_rgb(236, 236, 240);
const MUTED: Color32 = Color32::from_rgb(146, 146, 156);
/// 界面用的中性强调色（选中、边框、状态点）。
const GREEN: Color32 = Color32::from_rgb(210, 213, 220);
/// 品牌绿：只保留在方块图标、封面占位和主按钮上，其余界面仍是黑色主题。
const BLOCK_GREEN: Color32 = Color32::from_rgb(184, 230, 132);
const BLOCK_GREEN_LIGHT: Color32 = Color32::from_rgb(201, 241, 158);
const BLOCK_GREEN_MID: Color32 = Color32::from_rgb(106, 154, 96);
const BLOCK_GREEN_DARK: Color32 = Color32::from_rgb(62, 112, 77);
const BLOCK_GREEN_EDGE: Color32 = Color32::from_rgb(105, 156, 112);
const RED: Color32 = Color32::from_rgb(238, 122, 118);

const COLORS: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    View,
    Place,
    Remove,
    Region,
    Creature,
}

impl Tool {
    const ALL: [Tool; 5] = [
        Tool::Place,
        Tool::Remove,
        Tool::View,
        Tool::Region,
        Tool::Creature,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::View => "浏览",
            Self::Place => "放置方块",
            Self::Remove => "删除方块",
            Self::Region => "区域",
            Self::Creature => "放置生物",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::View => "只查看地图；左键点生物或方块可以选中它并在操作栏查看，不改方块。",
            Self::Place => "左键在方块表面放置选中的方块或项目方块。",
            Self::Remove => "左键删除指向的方块。",
            Self::Region => "点两个方块设置区域的角点，用来定义进入 / 离开事件。",
            Self::Creature => "左键把选中的生物放到方块表面，作为剧情 NPC 的生成点。",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::View => "1",
            Self::Place => "2",
            Self::Remove => "3",
            Self::Region => "4",
            Self::Creature => "5",
        }
    }
}

/// 把门类方块（`*_door`）的状态拆成下半和上半；不是门返回 None。
fn door_halves(state: &str) -> Option<(String, String)> {
    let name = state.split('[').next()?;
    if !name.ends_with("_door") {
        return None;
    }
    let rest = state
        .split_once('[')
        .map(|(_, rest)| rest.trim_end_matches(']'))
        .unwrap_or("");
    let mut props: Vec<(String, String)> = rest
        .split(',')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    if props.is_empty() {
        props = vec![
            ("facing".into(), "north".into()),
            ("hinge".into(), "left".into()),
            ("open".into(), "false".into()),
            ("powered".into(), "false".into()),
        ];
    }
    let join = |half: &str| {
        let mut items: Vec<String> = props
            .iter()
            .filter(|(key, _)| key != "half")
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        items.push(format!("half={half}"));
        format!("{name}[{}]", items.join(","))
    };
    Some((join("lower"), join("upper")))
}

/// 放置方块；门类方块自动放成两格高的整门（下半 + 上半）。
fn place_block(editor: &mut Editor, adjacent: Pos, brush: &str) -> bool {
    let upper = [adjacent[0], adjacent[1] + 1, adjacent[2]];
    if editor.doc.meta.decorations.iter().any(|decoration| {
        decoration.face.is_some()
            && (decoration.position == adjacent
                || (minecraft::block_name(brush).ends_with("_door")
                    && decoration.position == upper))
    }) {
        editor.status = ("该位置有墙面装饰，请先移除装饰".into(), true);
        return false;
    }
    if let Some((lower, upper)) = door_halves(brush) {
        if !editor.doc.world.set(adjacent, &lower) {
            return false;
        }
        editor
            .doc
            .world
            .set([adjacent[0], adjacent[1] + 1, adjacent[2]], &upper);
        if let Some(preset) = editor.brush_preset {
            editor.bind_block(adjacent, Some(preset));
        }
        return true;
    }
    if editor.doc.world.set(adjacent, brush) {
        if let Some(preset) = editor.brush_preset {
            editor.bind_block(adjacent, Some(preset));
        }
        true
    } else {
        false
    }
}

/// 生物的大致包围盒尺寸（宽 / 高，单位方块），用于浏览工具点选。
fn creature_bounds(entry: &Entry) -> (f32, f32) {
    if entry.creature.kind == CreatureKind::Humanoid {
        return (0.6, 1.9);
    }
    let model = entry.creature.model.as_str();
    let key = model.rsplit(':').next().unwrap_or(model);
    match key {
        "enderman" => (0.6, 2.9),
        "iron_golem" => (1.4, 2.7),
        "snow_golem" => (0.7, 2.0),
        "horse" => (1.4, 1.7),
        "cow" => (0.9, 1.5),
        "sheep" | "goat" => (0.9, 1.3),
        "pig" => (0.9, 1.0),
        "panda" => (1.3, 1.3),
        "polar_bear" => (1.4, 1.4),
        "spider" => (1.4, 0.9),
        "creeper" => (0.6, 1.7),
        "chicken" => (0.4, 0.7),
        "rabbit" => (0.4, 0.5),
        "bat" => (0.5, 0.9),
        "bee" => (0.7, 0.6),
        "squid" => (0.8, 0.8),
        "dolphin" => (0.9, 0.6),
        "wolf" => (0.6, 0.9),
        "cat" | "fox" => (0.6, 0.7),
        _ => (0.8, 1.4),
    }
}

/// 浏览工具左键：找鼠标射线命中的最近生物。
fn pick_creature(editor: &Editor, rect: Rect, cursor: egui::Pos2) -> Option<(Uuid, String)> {
    let mut best: Option<(f32, Uuid, String)> = None;
    for entry in editor
        .doc
        .meta
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Creature)
    {
        let Some(spawn) = entry.creature.spawn else {
            continue;
        };
        let (width, height) = creature_bounds(entry);
        let half = width * 0.5 + 0.15;
        let min = [
            spawn[0] as f32 - half,
            spawn[1] as f32 - 0.1,
            spawn[2] as f32 - half,
        ];
        let max = [
            spawn[0] as f32 + half,
            spawn[1] as f32 + height + 0.15,
            spawn[2] as f32 + half,
        ];
        if let Some(distance) = editor.camera.pick_box(rect, cursor, min, max) {
            if best
                .as_ref()
                .map_or(true, |(closest, _, _)| distance < *closest)
            {
                best = Some((distance, entry.id, entry.name.clone()));
            }
        }
    }
    best.map(|(_, id, name)| (id, name))
}

/// 浏览工具左键点方块：有事件绑定就选中绑定，否则选中对应的项目方块，都没有就提示。
fn select_block(editor: &mut Editor, block: Pos, atlas: &Atlas) {
    let name = atlas.block_name(editor.doc.world.block(block));
    if decorations::is_sign(editor.doc.world.block(block)) {
        decorations::begin_sign(editor, block);
        return;
    }
    editor.selection = None;
    editor.binding_selection = None;
    editor.block_selection = Some(block);
    editor.block_identifier_draft = None;
    editor.pending_creature = None;
    editor.pending_humanoid = None;
    editor.status = (format!("已选择方块「{name}」"), false);
}

struct Editor {
    doc: Document,
    history: history::History,
    navigation: navigation::Navigation,
    logic_trace: logic_trace::Trace,
    camera: Camera,
    tool: Tool,
    brush: String,
    stroke: std::collections::HashSet<Pos>,
    selection: Option<Uuid>,
    hover: Option<Pos>,
    pending_cover: Cover,
    geometry: Option<(u64, [i32; 3], Arc<Vec<Vertex>>)>,
    destination: Pos,
    open_animation: Option<animation::Target>,
    item_window: Option<Uuid>,
    model_window: Option<Uuid>,
    model_focus_preset: Option<Uuid>,
    logic_window: Option<Uuid>,
    context_block: Option<Pos>,
    context_target: Option<Pos>,
    context_pos: Option<egui::Pos2>,
    binding_selection: Option<Pos>,
    block_selection: Option<Pos>,
    block_identifier_draft: Option<String>,
    frame_brush: bool,
    painting_brush: bool,
    decoration_selection: Option<Uuid>,
    sign_draft: Option<project::Decoration>,
    sign_lines: [String; 4],
    brush_preset: Option<Uuid>,
    texture_color: Color32,
    tree: TreeState,
    story: StoryState,
    palette: DrawerState,
    /// 人形皮肤图集（GPU 纹理用），皮肤变化时重建。
    skin_atlas: Arc<crate::terrain::SkinAtlas>,
    skin_hash: u64,
    /// 抽屉里点了原版生物但还没放置：等第一次放到地图上时再新建，避免“选一下就多出一个生物”。
    pending_creature: Option<(String, String)>,
    pending_humanoid: Option<&'static str>,
    dialog: Option<ProjectDialog>,
    status: (String, bool),
    region_a: Option<Pos>,
    open_story: bool,
    model_session: model_editor::Session,
}

impl Editor {
    fn new(doc: Document) -> Self {
        let destination = doc.world.focus;
        let skin_hash = crate::terrain::SkinAtlas::hash(&doc.meta.entries);
        let skin_atlas = Arc::new(crate::terrain::SkinAtlas::from_entries(&doc.meta.entries));
        Self {
            doc,
            history: history::History::default(),
            navigation: navigation::Navigation::default(),
            logic_trace: logic_trace::Trace::default(),
            camera: Camera::at(destination),
            tool: Tool::Place,
            brush: minecraft::default_block_state("minecraft:oak_planks"),
            stroke: Default::default(),
            selection: None,
            hover: None,
            pending_cover: Cover::Keep,
            geometry: None,
            destination,
            open_animation: None,
            item_window: None,
            model_window: None,
            model_focus_preset: None,
            logic_window: None,
            context_block: None,
            context_target: None,
            context_pos: None,
            binding_selection: None,
            block_selection: None,
            block_identifier_draft: None,
            frame_brush: false,
            painting_brush: false,
            decoration_selection: None,
            sign_draft: None,
            sign_lines: Default::default(),
            brush_preset: None,
            texture_color: Color32::from_rgb(95, 157, 67),
            tree: TreeState::default(),
            story: StoryState::default(),
            palette: DrawerState::default(),
            skin_atlas,
            skin_hash,
            pending_creature: None,
            pending_humanoid: None,
            dialog: None,
            status: ("就绪".into(), false),
            region_a: None,
            open_story: false,
            model_session: Default::default(),
        }
    }

    fn dirty(&self) -> bool {
        self.doc.dirty || !self.doc.world.edits.is_empty()
    }

    fn save(&mut self, store: &Store, atlas: &Atlas) -> Result<()> {
        // 绑定的方块状态以世界里的实际方块为准：放置后换过方块也不会让事件检测错位。
        let world = &self.doc.world;
        self.doc.meta.bindings.retain(|binding| {
            !world.in_area(binding.position) || !minecraft::is_air(world.block(binding.position))
        });
        for binding in &mut self.doc.meta.bindings {
            if self.doc.world.in_area(binding.position) {
                binding.block = self.doc.world.block(binding.position).to_owned();
            }
        }
        for entry in &self.doc.meta.entries {
            if entry.kind == Kind::Block {
                ensure!(
                    valid_block(atlas, &entry.identifier),
                    "“{}”不是有效的 1.19.4 方块",
                    entry.identifier
                );
            }
        }
        store.save(&mut self.doc, &self.pending_cover)?;
        let history = self.history_saved();
        self.pending_cover = Cover::Keep;
        history?;
        Ok(())
    }

    fn move_to(&mut self, [x, y, z]: Pos) -> Result<()> {
        self.doc.world.load_area(x, z)?;
        self.camera = Camera::at([x, y, z]);
        Ok(())
    }

    fn bind_block(&mut self, position: Pos, preset: Option<Uuid>) -> &mut BlockBinding {
        let bindings = &mut self.doc.meta.bindings;
        let index = bindings
            .iter()
            .position(|binding| binding.position == position);
        self.doc.dirty = true;
        match index {
            Some(index) => {
                if preset.is_some() {
                    bindings[index].preset = preset;
                }
                &mut bindings[index]
            }
            None => {
                bindings.push(BlockBinding {
                    id: Uuid::new_v4(),
                    position,
                    block: self.doc.world.block(position).to_owned(),
                    preset,
                    script: String::new(),
                    events: Vec::new(),
                });
                bindings.last_mut().unwrap()
            }
        }
    }

    fn remove_block(&mut self, position: Pos) -> bool {
        let removed = self.doc.world.block(position).to_owned();
        if !self.doc.world.set(position, AIR) {
            return false;
        }
        // 门是两格高的：拆掉其中一半时，把另一半也拆掉。
        if removed.contains("_door") {
            let (other, half) = if removed.contains("half=upper") {
                (
                    [position[0], position[1].saturating_sub(1), position[2]],
                    "half=lower",
                )
            } else {
                ([position[0], position[1] + 1, position[2]], "half=upper")
            };
            let name = removed.split('[').next().unwrap_or(&removed);
            let neighbor = self.doc.world.block(other).to_owned();
            if neighbor.starts_with(name) && neighbor.contains(half) {
                self.doc.world.set(other, AIR);
                self.doc
                    .meta
                    .bindings
                    .retain(|binding| binding.position != other);
                self.doc
                    .meta
                    .decorations
                    .retain(|decoration| decoration.support() != other);
            }
        }
        self.doc
            .meta
            .bindings
            .retain(|binding| binding.position != position);
        self.doc
            .meta
            .decorations
            .retain(|decoration| decoration.support() != position);
        if self.binding_selection == Some(position) {
            self.binding_selection = None;
        }
        true
    }

    /// 区域工具：第一次点击选起点，第二次点击把范围写进选中的区域文件。
    fn region_click(&mut self, block: Pos) -> String {
        let Some(first) = self.region_a else {
            self.region_a = Some(block);
            return "已选区域角点 1，再点一个方块完成范围".into();
        };
        let min = std::array::from_fn(|axis| first[axis].min(block[axis]));
        let max = std::array::from_fn(|axis| first[axis].max(block[axis]));
        self.region_a = None;
        let id = match self.selection.and_then(|id| self.doc.meta.entry(id)) {
            Some(entry) if entry.kind == Kind::Region => entry.id,
            _ => {
                let name = format!("区域 {}", self.doc.meta.regions().count() + 1);
                let mut entry = Entry::new(Kind::Region, name.clone(), "");
                entry.path = unique_entry_path(
                    &self.doc.meta,
                    &format!(
                        "{}/{}",
                        Kind::Region.folder(),
                        project::sanitize_segment(&name)
                    ),
                );
                entry.region = RegionConfig::default();
                let id = entry.id;
                self.doc.meta.entries.push(entry);
                self.selection = Some(id);
                id
            }
        };
        if let Some(entry) = self.doc.meta.entry_mut(id) {
            entry.region.min = min;
            entry.region.max = max;
        }
        self.doc.dirty = true;
        format!(
            "区域范围：{} × {} × {} 方块",
            max[0] - min[0] + 1,
            max[1] - min[1] + 1,
            max[2] - min[2] + 1
        )
    }

    /// 生物工具：把选中的生物放到方块表面，作为剧情 NPC 的生成点。
    fn place_creature(&mut self, block: Pos) -> String {
        if !self.doc.world.in_area(block) {
            return "目标超出当前区块窗口".into();
        }
        if let Some(preset) = self.pending_humanoid.take() {
            let name = if preset == "alex" { "Alex" } else { "Steve" };
            let mut entry = Entry::new(Kind::Creature, name, "minecraft:armor_stand");
            entry.creature.kind = CreatureKind::Humanoid;
            entry.creature.model = entry.identifier.clone();
            entry.creature.skin = SkinConfig {
                preset: preset.into(),
                slim: project::skin_is_slim(preset),
                pixels: project::default_skin(preset),
            };
            entry.path = unique_entry_path(&self.doc.meta, &entry.path);
            self.selection = Some(entry.id);
            self.doc.meta.entries.push(entry);
        }
        // 抽屉里点了还没放置的原版生物：第一次放到地图上时才新建。
        if self.selection.is_none() {
            if let Some((model, name)) = self.pending_creature.take() {
                let (id, created) = select_or_create_creature(&mut self.doc.meta, &model, &name);
                if created {
                    self.doc.dirty = true;
                }
                self.selection = Some(id);
            }
        }
        let Some(id) = self.selection else {
            // 没选生物时直接把抽屉打开并切到「生物」页签，比只留一句提示更直观。
            self.palette.open = true;
            self.palette.tab = palette::PaletteTab::Creatures;
            return "先在右侧抽屉的「生物」页签里选一个生物，或右键文件树新建生物".into();
        };
        let Some(entry) = self.doc.meta.entry_mut(id) else {
            return "选中的文件已不存在".into();
        };
        if entry.kind != Kind::Creature {
            return "只有生物文件可以放置".into();
        }
        entry.creature.spawn = Some(block);
        self.doc.dirty = true;
        format!(
            "{} 已放置到  {} {} {}",
            project::plain(&entry.name),
            block[0],
            block[1],
            block[2]
        )
    }

    /// 超平坦世界跟随镜头平移，地形随时生成，看起来一望无际。
    fn follow_camera(&mut self) {
        if !self.doc.world.is_flat() {
            return;
        }
        let target = self.camera.target;
        if target.x.abs() < 64. && target.z.abs() < 64. {
            return;
        }
        let shift = glam::IVec3::new(
            ((target.x / 32.).trunc() as i32) * 32,
            0,
            ((target.z / 32.).trunc() as i32) * 32,
        );
        if shift == glam::IVec3::ZERO {
            return;
        }
        let origin = self.camera.origin + shift;
        if let Err(error) = self.doc.world.load_area(origin.x, origin.z) {
            self.status = (format!("无法加载地图预览：{error:#}"), true);
            return;
        }
        self.camera.origin = origin;
        self.camera.target -= shift.as_vec3();
    }
}

/// 主窗口（仪表盘）的对话框。
enum GlobalDialog {
    Create(DetailsForm),
    Import,
    Remove(Meta),
    Settings(settings::Page),
    Quit,
}

/// 项目窗口自己的对话框。
enum ProjectDialog {
    Settings(DetailsForm),
    Close,
    Creature(CreatureForm),
    Story,
}

/// 项目窗口的视口 ID，用于聚焦 / 关闭指定窗口。
fn viewport_of(id: Uuid) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("voxel-atlas project", id))
}

struct CreatureForm {
    name: String,
    folder: String,
    kind: CreatureKind,
    preset: String,
    pixels: Vec<[u8; 4]>,
    slim: bool,
    model: String,
    error: Option<String>,
}

impl Default for CreatureForm {
    fn default() -> Self {
        Self {
            name: "新生物".into(),
            folder: Kind::Creature.folder().into(),
            kind: CreatureKind::Humanoid,
            preset: "steve".into(),
            pixels: project::preset_skin("steve").unwrap_or_default(),
            slim: false,
            model: "minecraft:pig".into(),
            error: None,
        }
    }
}

#[derive(Default)]
struct DetailsForm {
    fields: Details,
    cover: Option<Cover>,
    image: Option<egui::TextureHandle>,
    error: Option<String>,
}

pub struct App {
    store: Store,
    projects: Vec<Meta>,
    covers: HashMap<Uuid, Option<egui::TextureHandle>>,
    tabs: Vec<Editor>,
    dialog: Option<GlobalDialog>,
    pending_close: Option<Uuid>,
    last_active: Option<Uuid>,
    atlas: Arc<Atlas>,
    atlas_image: egui::TextureHandle,
    entities: Arc<crate::terrain::EntityAtlas>,
    entities_image: egui::TextureHandle,
    settings: settings::Preferences,
    client_jar: Option<std::path::PathBuf>,
    jar_rx: Option<settings::ClientReceiver>,
    client_download: Option<terrain::client::DownloadProgress>,
    client_error: Option<String>,
    settings_error: Option<String>,
    next_autosave: std::time::Instant,
    /// 后台准备试玩（下载 1.19.4 运行文件并启动游戏）的事件。
    play_rx: Option<(Uuid, std::sync::mpsc::Receiver<PlayEvent>)>,
    play_client_download: Option<terrain::client::DownloadProgress>,
    query: String,
    status: (String, bool),
    may_quit: bool,
    wgpu: Option<egui_wgpu::RenderState>,
}

/// 试玩准备线程发回主线程的消息。
enum PlayEvent {
    Progress(String),
    Client(terrain::client::ClientProgress),
    Done(Result<crate::game::Launch, String>, bool),
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, store: Store) -> Self {
        style(&cc.egui_ctx);
        let (settings, settings_error) = settings::Preferences::initialize();
        let atlas = Arc::new(Atlas::fallback());
        let atlas_image = atlas.ui_image(&cc.egui_ctx);
        let entities = Arc::new(crate::terrain::EntityAtlas::empty());
        let entities_image = entities.ui_image(&cc.egui_ctx);
        let mut app = Self {
            store,
            projects: Vec::new(),
            covers: HashMap::new(),
            tabs: Vec::new(),
            dialog: None,
            pending_close: None,
            last_active: None,
            atlas,
            atlas_image,
            entities,
            entities_image,
            settings,
            client_jar: None,
            jar_rx: None,
            client_download: None,
            client_error: None,
            settings_error,
            next_autosave: std::time::Instant::now() + settings::AUTOSAVE_INTERVAL,
            play_rx: None,
            play_client_download: None,
            query: String::new(),
            status: ("就绪".into(), false),
            may_quit: false,
            wgpu: cc.wgpu_render_state.clone(),
        };
        app.refresh();
        if let Some(path) = app.settings.materials.clone() {
            if let Err(error) = app.load_materials(&cc.egui_ctx, Some(&path)) {
                app.settings_error = Some(format!("{error:#}"));
            }
        }
        if let Some(path) = terrain::client::discover_installed_client() {
            app.client_jar = Some(path);
            let custom = app.settings.materials.clone();
            if let Err(error) = app.load_materials(&cc.egui_ctx, custom.as_deref()) {
                app.client_error = Some(format!("无法载入 1.19.4 客户端材质：{error:#}"));
                app.client_jar = None;
            }
        }
        app.start_client(&cc.egui_ctx);
        // 调试入口：设置 VOXEL_ATLAS_OPEN=名称片段，启动后直接打开对应项目窗口。
        if let Ok(target) = std::env::var("VOXEL_ATLAS_OPEN") {
            let target = target.to_lowercase();
            let found = app
                .projects
                .iter()
                .find(|meta| {
                    project::plain(&meta.details.name)
                        .to_lowercase()
                        .contains(&target)
                })
                .cloned();
            if let Some(meta) = found {
                app.open(&cc.egui_ctx, meta);
            }
        }
        // 调试入口：VOXEL_ATLAS_STORY=1 时直接打开剧情编辑器。
        if std::env::var_os("VOXEL_ATLAS_STORY").is_some() {
            if let Some(tab) = app.tabs.first_mut() {
                tab.dialog = Some(ProjectDialog::Story);
            }
        }
        app
    }

    fn message(&mut self, result: Result<()>, success: &str) {
        self.status = match result {
            Ok(()) => (success.into(), false),
            Err(error) => (format!("{error:#}"), true),
        };
    }

    fn replace_atlases(&mut self, ctx: &Context, atlas: Atlas, entities: terrain::EntityAtlas) {
        self.atlas = Arc::new(atlas);
        self.atlas_image = self.atlas.ui_image(ctx);
        self.entities = Arc::new(entities);
        self.entities_image = self.entities.ui_image(ctx);
        for tab in &mut self.tabs {
            tab.geometry = None;
        }
    }

    fn refresh(&mut self) {
        match self.store.list() {
            Ok(maps) => self.projects = maps,
            Err(error) => self.message(Err(error), ""),
        }
    }

    /// 每个项目都在独立的操作系统窗口里打开，像代码编辑器一样。
    fn open(&mut self, ctx: &Context, meta: Meta) {
        let id = meta.id;
        if self.tabs.iter().any(|tab| tab.doc.meta.id == id) {
            self.focus_window(ctx, id);
            return;
        }
        match self.store.open(meta) {
            Ok(doc) => {
                let mut editor = Editor::new(doc);
                editor.init_history(&self.store.world(id));
                self.tabs.push(editor);
                self.last_active = Some(id);
                self.message(Ok(()), "地图已打开");
                self.focus_window(ctx, id);
            }
            Err(error) => self.message(Err(error), ""),
        }
    }

    fn focus_window(&self, ctx: &Context, id: Uuid) {
        ctx.send_viewport_cmd_to(viewport_of(id), egui::ViewportCommand::Focus);
    }

    fn tab(&self, id: Uuid) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.doc.meta.id == id)
    }

    fn save(&mut self, id: Uuid) -> bool {
        let Some(index) = self.tab(id) else {
            return false;
        };
        let result = self.tabs[index].save(&self.store, &self.atlas);
        let success = result.is_ok();
        let report = match &result {
            Ok(()) => ("地图已保存".to_owned(), false),
            Err(error) => (format!("{error:#}"), true),
        };
        if success {
            self.covers.remove(&id);
            self.refresh();
        }
        self.status.clone_from(&report);
        self.tabs[index].status = report;
        success
    }

    fn close(&mut self, id: Uuid) {
        if let Some(index) = self.tab(id) {
            self.tabs.remove(index);
            if self.last_active == Some(id) {
                self.last_active = self.tabs.last().map(|tab| tab.doc.meta.id);
            }
        }
    }

    fn window_title(&self, tab: &Editor) -> String {
        format!(
            "{} — Voxel Atlas",
            project::plain(&tab.doc.meta.details.name)
        )
    }

    fn open_settings(&mut self, ctx: &Context, id: Uuid) {
        let Some(index) = self.tab(id) else {
            return;
        };
        let fields = self.tabs[index].doc.meta.details.clone();
        let image = match &self.tabs[index].pending_cover {
            Cover::Keep => self.cover(ctx, id),
            Cover::Replace(bytes) => cover_texture(ctx, bytes),
            Cover::Remove => None,
        };
        self.tabs[index].dialog = Some(ProjectDialog::Settings(DetailsForm {
            fields,
            image,
            ..DetailsForm::default()
        }));
    }

    fn request_close(&mut self, id: Uuid) {
        if let Some(index) = self.tab(id).filter(|index| self.tabs[*index].dirty()) {
            self.tabs[index].dialog = Some(ProjectDialog::Close);
        } else {
            self.pending_close = Some(id);
        }
    }

    /// 从头开始试玩：先保存，再把一份全新的世界副本交给原版客户端。
    fn playtest(&mut self, id: Uuid, trace: bool) {
        if self.play_rx.is_some() || self.tab(id).is_none() {
            return;
        }
        if self.tab(id).is_some_and(|index| self.tabs[index].dirty()) && !self.save(id) {
            return;
        }
        let Some(index) = self.tab(id) else {
            return;
        };
        let meta = self.tabs[index].doc.meta.clone();
        let store = self.store.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let progress = |message: &str| {
                let _ = sender.send(PlayEvent::Progress(message.to_owned()));
            };
            let client_progress = |progress| {
                let _ = sender.send(PlayEvent::Client(progress));
            };
            let result = crate::game::play(&store, &meta, trace, &progress, &client_progress)
                .map_err(|error| format!("{error:#}"));
            let _ = sender.send(PlayEvent::Done(result, trace));
        });
        self.play_rx = Some((id, receiver));
        let report = (
            "正在准备 Minecraft 1.19.4 运行环境（首次运行会自动下载）…".into(),
            false,
        );
        self.status.clone_from(&report);
        self.tabs[index].status = report;
    }

    fn cover(&mut self, ctx: &Context, id: Uuid) -> Option<egui::TextureHandle> {
        self.covers
            .entry(id)
            .or_insert_with(|| {
                let bytes = std::fs::read(self.store.world(id).join("icon.png")).ok()?;
                cover_texture(ctx, &bytes)
            })
            .clone()
    }

    /// 主窗口（项目库）的自绘标题栏：菜单、标题、窗口按钮都注册在窗口上。
    fn root_title_bar(&mut self, ctx: &Context) {
        let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        let mut action = None;
        let controls_area = 132.0;
        egui::TopBottomPanel::top("root titlebar")
            .exact_height(32.)
            .frame(Frame::new().fill(TITLEBAR))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let mut drag_left = rect.left() + 8.;
                ui.horizontal_centered(|ui| {
                    ui.add_space(6.);
                    let (logo, _) = ui.allocate_exact_size(vec2(18., 18.), egui::Sense::hover());
                    block_mark(ui.painter(), logo.center(), 14., true);
                    ui.add_space(5.);
                    ui.label(RichText::new("VOXEL ATLAS").size(11.5).strong().color(TEXT));
                    ui.add_space(8.);
                    let visuals = &mut ui.style_mut().visuals;
                    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(42, 42, 48);
                    visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 42, 48);
                    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(52, 52, 60);
                    visuals.widgets.active.bg_fill = Color32::from_rgb(52, 52, 60);
                    visuals.widgets.active.bg_stroke = Stroke::NONE;
                    ui.spacing_mut().item_spacing.x = 1.;
                    ui.menu_button(RichText::new("文件").size(12.5).color(MUTED), |ui| {
                        if ui.button("新建地图…").clicked() {
                            action = Some("new");
                            ui.close_menu();
                        }
                        if ui.button("导入地图…").clicked() {
                            action = Some("import");
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("退出").clicked() {
                            action = Some("quit");
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(RichText::new("材质").size(12.5).color(MUTED), |ui| {
                        ui.set_max_width(320.);
                        if ui.button("选择自定义材质…").clicked() {
                            action = Some("atlas");
                            ui.close_menu();
                        }
                        if self.settings.materials.is_some() && ui.button("恢复默认材质").clicked()
                        {
                            action = Some("default_atlas");
                            ui.close_menu();
                        }
                        ui.separator();
                        self.material_source(ui);
                    });
                    if ui
                        .button(RichText::new("设置").size(12.5).color(MUTED))
                        .clicked()
                    {
                        action = Some("settings");
                    }
                    drag_left = ui.cursor().left() + 8.;
                });
                let controls = Rect::from_min_size(
                    pos2(rect.right() - controls_area, rect.top()),
                    vec2(controls_area, rect.height()),
                );
                window_controls(ui, ctx, "root", controls, maximized);
                let drag = Rect::from_min_max(
                    pos2(drag_left, rect.top()),
                    pos2(controls.left() - 6., rect.bottom()),
                );
                title_drag(ui, ctx, "root", drag, maximized, "项目库");
                ui.painter()
                    .hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, LINE));
            });
        match action {
            Some("new") => self.dialog = Some(GlobalDialog::Create(DetailsForm::default())),
            Some("import") => self.dialog = Some(GlobalDialog::Import),
            Some("atlas") => self.change_atlas(ctx),
            Some("default_atlas") => self.set_materials(ctx, None),
            Some("settings") => self.dialog = Some(GlobalDialog::Settings(settings::Page::About)),
            Some("quit") => {
                if self.tabs.iter().any(Editor::dirty) {
                    self.dialog = Some(GlobalDialog::Quit);
                } else {
                    self.may_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            _ => {}
        }
    }

    fn footer(&self, ctx: &Context) {
        egui::TopBottomPanel::bottom("status")
            .exact_height(30.)
            .frame(Frame::new().fill(HEADER))
            .show(ctx, |ui| {
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().top(),
                    Stroke::new(1_f32, LINE),
                );
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 0))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label(
                                RichText::new("●")
                                    .color(if self.status.1 { RED } else { GREEN })
                                    .size(9.),
                            );
                            let width = (ui.available_width() - 320.).max(125.);
                            ui.add_sized(
                                [width, 22.],
                                egui::Label::new(
                                    RichText::new(&self.status.0)
                                        .size(12.)
                                        .color(if self.status.1 { RED } else { MUTED }),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&self.status.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("Minecraft Java 1.19.4")
                                        .size(12.)
                                        .color(MUTED),
                                );
                            });
                        });
                    });
            });
    }

    fn dashboard(&mut self, ctx: &Context, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .id_salt("dashboard")
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin::symmetric(38, 31))
                    .show(ui, |ui| {
                        let content_width = ui.available_width().min(1230.);
                        ui.horizontal(|ui| {
                            ui.add_space(((ui.available_width() - content_width) * 0.5).max(0.));
                            ui.vertical(|ui| {
                                ui.set_width(content_width);
                                let width = ui.available_width();
                                let (hero, _) =
                                    ui.allocate_exact_size(vec2(width, 232.), egui::Sense::hover());
                                let paint = ui.painter_at(hero);
                                paint.rect_filled(hero, 15., Color32::from_rgb(16, 16, 19));
                                hero_art(&paint, hero);
                                paint.rect_stroke(
                                    hero,
                                    15.,
                                    Stroke::new(1_f32, Color32::from_rgb(42, 42, 48)),
                                    StrokeKind::Inside,
                                );

                                let left = hero.left() + 31.;
                                paint.text(
                                    pos2(left, hero.top() + 27.),
                                    Align2::LEFT_TOP,
                                    "MINECRAFT  JAVA EDITION",
                                    FontId::monospace(11.),
                                    BLOCK_GREEN,
                                );
                                paint.text(
                                    pos2(left, hero.top() + 53.),
                                    Align2::LEFT_TOP,
                                    "地图工作台",
                                    FontId::proportional(39.),
                                    TEXT,
                                );
                                paint.text(
                                    pos2(left, hero.top() + 111.),
                                    Align2::LEFT_TOP,
                                    "创建、导入并编辑你的 Minecraft 世界。",
                                    FontId::proportional(15.),
                                    MUTED,
                                );

                                let button_top = hero.top() + 157.;
                                let create = hero_action(
                                    ui,
                                    &paint,
                                    "create map",
                                    Rect::from_min_size(pos2(left, button_top), vec2(125., 36.)),
                                    "+  创建地图",
                                    true,
                                );
                                if create.clicked() {
                                    self.dialog =
                                        Some(GlobalDialog::Create(DetailsForm::default()));
                                }
                                let import = hero_action(
                                    ui,
                                    &paint,
                                    "import map",
                                    Rect::from_min_size(
                                        pos2(left + 137., button_top),
                                        vec2(125., 36.),
                                    ),
                                    "↓  导入地图",
                                    false,
                                );
                                if import.clicked() {
                                    self.dialog = Some(GlobalDialog::Import);
                                }

                                ui.add_space(35.);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("我的地图").size(24.).strong().color(TEXT),
                                    );
                                    ui.add_space(5.);
                                    ui.label(
                                        RichText::new(format!("{} 个项目", self.projects.len()))
                                            .color(MUTED)
                                            .size(13.),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.add_sized(
                                            [238., 36.],
                                            egui::TextEdit::singleline(&mut self.query)
                                                .frame(true)
                                                .background_color(INSET)
                                                .text_color(TEXT)
                                                .hint_text(
                                                    RichText::new("搜索地图名称或作者")
                                                        .color(MUTED),
                                                )
                                                .margin(Margin::symmetric(11, 8)),
                                        );
                                    });
                                });
                                ui.add_space(14.);
                                let query = self.query.trim().to_lowercase();
                                let maps: Vec<_> = self
                                    .projects
                                    .iter()
                                    .filter(|meta| {
                                        project::plain(&meta.details.name)
                                            .to_lowercase()
                                            .contains(&query)
                                            || project::plain(&meta.details.author)
                                                .to_lowercase()
                                                .contains(&query)
                                    })
                                    .cloned()
                                    .collect();
                                if maps.is_empty() {
                                    let (rect, _) = ui.allocate_exact_size(
                                        vec2(width, 154.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect(
                                        rect,
                                        12.,
                                        INSET,
                                        Stroke::new(1_f32, LINE),
                                        StrokeKind::Inside,
                                    );
                                    block_mark(
                                        ui.painter(),
                                        rect.center() - vec2(0., 20.),
                                        27.,
                                        false,
                                    );
                                    ui.painter().text(
                                        rect.center() + vec2(0., 15.),
                                        Align2::CENTER_CENTER,
                                        if query.is_empty() {
                                            "还没有地图"
                                        } else {
                                            "未找到匹配的地图"
                                        },
                                        FontId::proportional(16.),
                                        TEXT,
                                    );
                                    if query.is_empty() {
                                        ui.painter().text(
                                            rect.center() + vec2(0., 41.),
                                            Align2::CENTER_CENTER,
                                            "创建超平坦世界，或导入一个 1.19.4 存档。",
                                            FontId::proportional(12.),
                                            MUTED,
                                        );
                                    }
                                }
                                for meta in maps {
                                    let cover = self.cover(ctx, meta.id);
                                    self.map_row(ctx, ui, &meta, cover.as_ref());
                                    ui.add_space(8.);
                                }
                            });
                        });
                    });
            });
    }

    fn map_row(
        &mut self,
        ctx: &Context,
        ui: &mut Ui,
        meta: &Meta,
        cover: Option<&egui::TextureHandle>,
    ) {
        let width = ui.available_width();
        let (row, _) = ui.allocate_exact_size(vec2(width, 100.), egui::Sense::hover());
        let body = Rect::from_min_max(row.min, pos2(row.right() - 225., row.bottom()));
        let open = ui
            .interact(body, ui.id().with(meta.id), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let paint = ui.painter_at(row);
        paint.rect(
            row,
            10.,
            if open.hovered() {
                Color32::from_rgb(38, 38, 44)
            } else {
                PANEL
            },
            Stroke::new(1_f32, LINE),
            StrokeKind::Inside,
        );
        let thumbnail = Rect::from_min_size(row.min + vec2(13., 12.), vec2(76., 76.));
        paint_cover(&paint, thumbnail, cover);
        let text_area = Rect::from_min_max(
            pos2(thumbnail.right() + 19., row.top() + 17.),
            pos2(body.right() - 7., row.bottom() - 5.),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(text_area), |ui| {
            ui.set_width(text_area.width());
            ui.horizontal(|ui| {
                styled_label(ui, &meta.details.name, 20., TEXT);
                if self.tab(meta.id).is_some() {
                    ui.add_space(8.);
                    ui.label(RichText::new("● 窗口已打开").size(11.).color(GREEN));
                }
            });
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("创建于").size(12.).color(MUTED));
                ui.label(
                    RichText::new(date_label(meta.created))
                        .monospace()
                        .size(12.)
                        .color(MUTED),
                );
                ui.add_space(10.);
                ui.label(RichText::new("作者").size(12.).color(MUTED));
                let author = if meta.details.author.trim().is_empty() {
                    "未填写"
                } else {
                    &meta.details.author
                };
                styled_label(ui, author, 12., MUTED);
            });
        });
        let actions = Rect::from_min_max(
            pos2(body.right(), row.top()),
            row.right_bottom() - vec2(14., 0.),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(actions)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                if action(ui, "删除", RED, false, 63.).clicked() {
                    self.dialog = Some(GlobalDialog::Remove(meta.clone()));
                }
                ui.add_space(6.);
                if action(ui, "导出 ZIP", TEXT, false, 95.).clicked() {
                    if self.tab(meta.id).is_some_and(|i| self.tabs[i].dirty())
                        && !self.save(meta.id)
                    {
                        return;
                    }
                    let latest = self
                        .projects
                        .iter()
                        .find(|item| item.id == meta.id)
                        .unwrap_or(meta);
                    if let Some(target) = rfd::FileDialog::new()
                        .add_filter("Minecraft 地图 ZIP", &["zip"])
                        .set_file_name(format!("{}.zip", project::filename(&latest.details.name)))
                        .save_file()
                    {
                        let result = self.store.export(latest, &target);
                        self.message(result, &format!("已导出至 {}", target.display()));
                    }
                }
            },
        );
        if open.clicked() {
            self.open(ctx, meta.clone());
        }
    }

    /// 每个打开的项目各占一个操作系统窗口，像代码编辑器一样。
    fn draw_project_windows(&mut self, ctx: &Context) {
        let windows: Vec<(usize, Uuid, String)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| (index, tab.doc.meta.id, self.window_title(tab)))
            .collect();
        for (index, id, name) in windows {
            let builder = egui::ViewportBuilder::default()
                .with_title(name.clone())
                // 窗口自带深色标题栏，尺寸控制在高 DPI 的笔记本屏幕内也能放下。
                .with_inner_size([1100., 740.])
                .with_position(egui::pos2(
                    48. + 26. * index as f32,
                    48. + 26. * index as f32,
                ))
                .with_min_inner_size([880., 560.])
                // 自绘 VS Code 风格的深色标题栏，所以不要系统边框。
                .with_decorations(false);
            let _ = ctx.show_viewport_immediate(viewport_of(id), builder, |ctx, _class| {
                self.project_window(ctx, index);
            });
            self.draw_item_window(ctx, index, id);
            self.draw_model_window(ctx, index, id);
            self.draw_logic_window(ctx, index, id);
            self.draw_animation_window(ctx, index, id);
        }
        if let Some(id) = self.pending_close.take() {
            self.close(id);
        }
    }

    fn project_window(&mut self, ctx: &Context, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let id = self.tabs[index].doc.meta.id;
        let history = self.tabs[index].begin_history(ctx);
        if ctx.input(|input| input.viewport().close_requested()) {
            if self.tabs[index].dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.tabs[index].dialog = Some(ProjectDialog::Close);
            } else {
                self.pending_close = Some(id);
            }
        }
        if self.tabs[index].dialog.is_none() {
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
                self.save(id);
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
                self.request_close(id);
            }
            if !ctx.wants_keyboard_input() {
                let tool = ctx.input(|input| {
                    [
                        (egui::Key::Num1, Tool::View),
                        (egui::Key::Num2, Tool::Place),
                        (egui::Key::Num3, Tool::Remove),
                        (egui::Key::Num4, Tool::Region),
                        (egui::Key::Num5, Tool::Creature),
                    ]
                    .into_iter()
                    .find(|(key, _)| input.key_pressed(*key))
                    .map(|(_, tool)| tool)
                });
                if let Some(tool) = tool {
                    self.tabs[index].tool = tool;
                    self.tabs[index].region_a = None;
                }
            }
        }
        self.project_title_bar(ctx, index);
        self.project_status_bar(ctx, index);
        self.project_body(ctx, index);
        if let Some(request) = self.tabs[index].tree.creature_request.take() {
            self.tabs[index].dialog = Some(ProjectDialog::Creature(CreatureForm {
                folder: request,
                ..CreatureForm::default()
            }));
        }
        let editor = &mut self.tabs[index];
        if let Some(dialogue) = editor.tree.story_request.take() {
            editor.story.focus_dialogue(&editor.doc.meta, dialogue);
            editor.dialog = Some(ProjectDialog::Story);
        }
        self.show_project_dialog(ctx, index);
        self.tabs[index].end_history(ctx, history);
        if let Some(progress) = self.play_client_download {
            if self
                .play_rx
                .as_ref()
                .is_some_and(|(id, _)| *id == self.tabs[index].doc.meta.id)
            {
                settings::download_dialog(ctx, progress);
            }
        }
        resize_at_edge_press(ctx);
    }

    /// VS Code 风格的自绘标题栏：菜单、标题、窗口按钮都在标题栏里。
    fn project_title_bar(&mut self, ctx: &Context, index: usize) {
        let id = self.tabs[index].doc.meta.id;
        let title = self.window_title(&self.tabs[index]);
        let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        let mut action = None;
        let menu_area = 112.0;
        let controls_area = 132.0;
        egui::TopBottomPanel::top(egui::Id::new(("project titlebar", id)))
            .exact_height(32.)
            .frame(Frame::new().fill(TITLEBAR))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                // 左侧菜单：项目 / 游戏
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            rect.min + vec2(6., 0.),
                            vec2(menu_area, rect.height()),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        let visuals = &mut ui.style_mut().visuals;
                        visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
                        visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(42, 42, 48);
                        visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 42, 48);
                        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(52, 52, 60);
                        visuals.widgets.active.bg_fill = Color32::from_rgb(52, 52, 60);
                        visuals.widgets.active.bg_stroke = Stroke::NONE;
                        ui.spacing_mut().item_spacing.x = 1.;
                        ui.menu_button(RichText::new("项目").size(12.5).color(MUTED), |ui| {
                            self.tabs[index].history_menu(ui);
                            if self.tabs[index].back_button(ui) {
                                ui.close_menu();
                            }
                            ui.separator();
                            for (label, item) in [
                                ("保存", "save"),
                                ("关闭窗口", "close"),
                                ("保存并关闭", "save_close"),
                                ("地图设置…", "settings"),
                                ("导出 ZIP…", "export"),
                            ] {
                                if ui.button(label).clicked() {
                                    action = Some(item);
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button("新建生物…").clicked() {
                                action = Some("creature");
                                ui.close_menu();
                            }
                            if ui.button("剧情编辑器…").clicked() {
                                action = Some("story");
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.menu_button("定位区块", |ui| {
                                let editor = &mut self.tabs[index];
                                ui.label(RichText::new("前往世界坐标").strong());
                                for (axis, value) in
                                    ["X", "Y", "Z"].into_iter().zip(&mut editor.destination)
                                {
                                    let (min, max) = if axis == "Y" {
                                        (minecraft::MIN_Y, minecraft::MAX_Y)
                                    } else {
                                        (-29_999_984, 29_999_984)
                                    };
                                    ui.add(
                                        egui::DragValue::new(value)
                                            .prefix(format!("{axis}  "))
                                            .range(min..=max),
                                    );
                                }
                                if ui.button("前往").clicked() {
                                    let destination = editor.destination;
                                    let result = editor.move_to(destination);
                                    editor.status = match result {
                                        Ok(()) => ("已加载目标区域".into(), false),
                                        Err(error) => (format!("{error:#}"), true),
                                    };
                                    ui.close_menu();
                                }
                                if ui.button("回到出生点").clicked() {
                                    let destination = editor.doc.world.focus;
                                    editor.destination = destination;
                                    let result = editor.move_to(destination);
                                    editor.status = match result {
                                        Ok(()) => ("已定位出生点".into(), false),
                                        Err(error) => (format!("{error:#}"), true),
                                    };
                                    ui.close_menu();
                                }
                            });
                        });
                        ui.menu_button(RichText::new("游戏").size(12.5).color(MUTED), |ui| {
                            if ui.button("启动游戏试玩（从头开始）").clicked() {
                                action = Some("play");
                                ui.close_menu();
                            }
                            if ui.button("启动试玩并记录逻辑").clicked() {
                                action = Some("play_trace");
                                ui.close_menu();
                            }
                            ui.label(
                                RichText::new("每次复制一份全新的世界副本")
                                    .size(10.)
                                    .color(MUTED),
                            );
                        });
                    },
                );

                // 右侧窗口按钮：最小化 / 最大化或还原 / 关闭
                let controls = Rect::from_min_size(
                    pos2(rect.right() - controls_area, rect.top()),
                    vec2(controls_area, rect.height()),
                );
                window_controls(ui, ctx, "project", controls, maximized);

                // 中间：拖动移动窗口，双击最大化，标题居中显示
                let drag = Rect::from_min_max(
                    pos2(rect.left() + menu_area + 6., rect.top()),
                    pos2(controls.left() - 6., rect.bottom()),
                );
                title_drag(ui, ctx, "project", drag, maximized, &title);
                ui.painter()
                    .hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, LINE));
            });
        match action {
            Some("save") => {
                self.save(id);
            }
            Some("close") => self.request_close(id),
            Some("save_close") => {
                if self.save(id) {
                    self.pending_close = Some(id);
                }
            }
            Some("settings") => self.open_settings(ctx, id),
            Some("export") => self.export(id),
            Some("play") => self.playtest(id, false),
            Some("play_trace") => self.playtest(id, true),
            Some("creature") => {
                self.tabs[index].dialog = Some(ProjectDialog::Creature(CreatureForm::default()));
            }
            Some("story") => {
                self.tabs[index].dialog = Some(ProjectDialog::Story);
            }
            _ => {}
        }
    }

    fn project_body(&mut self, ctx: &Context, index: usize) {
        let id = self.tabs[index].doc.meta.id;
        let atlas = self.atlas.clone();
        let image = self.atlas_image.clone();
        let entities = self.entities.clone();
        let entities_image = self.entities_image.clone();
        egui::SidePanel::right(egui::Id::new(("project inspector", id)))
            .default_width(312.)
            .width_range(240.0..=560.0)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, LINE))
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let editor = &mut self.tabs[index];
                    inspector(ui, editor, &atlas, &image, &entities, &entities_image);
                });
            });
        egui::TopBottomPanel::bottom(egui::Id::new(("project files", id)))
            .default_height(268.)
            .min_height(176.)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, LINE))
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                let editor = &mut self.tabs[index];
                let before = editor.selection;
                if file_tree(
                    ui,
                    &mut editor.doc.meta,
                    &mut editor.tree,
                    &mut editor.selection,
                ) {
                    editor.doc.dirty = true;
                }
                if let Some(id) = editor.tree.animation_request.take() {
                    editor.open_animation = Some(animation::Target::File(id));
                }
                if editor.selection != before {
                    editor.binding_selection = None;
                    editor.block_selection = None;
                    editor.pending_humanoid = None;
                    if let Some(entry) = editor.selection.and_then(|id| editor.doc.meta.entry(id)) {
                        if entry.kind == Kind::Item
                            && !entry
                                .item
                                .as_ref()
                                .is_some_and(|item| item.vanilla.is_some())
                        {
                            editor.item_window = Some(entry.id);
                        }
                        if entry.kind == Kind::Script {
                            editor.logic_window = Some(entry.id);
                        }
                    }
                }
            });
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG))
            .show(ctx, |ui| {
                let editor = &mut self.tabs[index];
                // 皮肤变化时重建人形图集。
                let hash = crate::terrain::SkinAtlas::hash(&editor.doc.meta.entries);
                if hash != editor.skin_hash {
                    editor.skin_atlas = Arc::new(crate::terrain::SkinAtlas::from_entries(
                        &editor.doc.meta.entries,
                    ));
                    editor.skin_hash = hash;
                }
                let skins = editor.skin_atlas.clone();
                viewport(ui, editor, &atlas, &skins, &entities, image.id());
                // 抽屉贴着右侧操作栏的左边缘。
                let rect = ui.max_rect();
                if let Some(pick) = drawer(
                    ui,
                    rect,
                    &mut editor.palette,
                    &atlas,
                    &entities,
                    &editor.doc.meta,
                ) {
                    editor.block_selection = None;
                    editor.binding_selection = None;
                    editor.decoration_selection = None;
                    editor.frame_brush = false;
                    editor.painting_brush = false;
                    editor.pending_humanoid = None;
                    match pick {
                        Pick::Block { state, project } => {
                            let name = project
                                .and_then(|id| editor.doc.meta.entry(id))
                                .map_or_else(
                                    || atlas.block_name(&state),
                                    |entry| project::plain(&entry.name),
                                );
                            editor.status = (format!("已选择方块「{name}」"), false);
                            editor.brush = state;
                            editor.brush_preset = project;
                            editor.pending_creature = None;
                            editor.decoration_selection = None;
                            editor.tool = Tool::Place;
                        }
                        Pick::Painting => {
                            editor.painting_brush = true;
                            editor.selection = None;
                            editor.pending_creature = None;
                            editor.tool = Tool::Place;
                            editor.status = ("点击墙面放置画作".into(), false);
                        }
                        Pick::ItemFrame => {
                            editor.frame_brush = true;
                            editor.selection = None;
                            editor.binding_selection = None;
                            editor.pending_creature = None;
                            editor.tool = Tool::Place;
                            editor.status = ("点击方块表面放置物品展示框".into(), false);
                        }
                        Pick::Humanoid(preset) => {
                            editor.selection = None;
                            editor.binding_selection = None;
                            editor.pending_creature = None;
                            editor.pending_humanoid = Some(preset);
                            editor.tool = Tool::Creature;
                            editor.status = (
                                format!(
                                    "点击地图放置 {}",
                                    if preset == "alex" { "Alex" } else { "Steve" }
                                ),
                                false,
                            );
                        }
                        Pick::Creature(creature) => {
                            editor.selection = Some(creature);
                            editor.pending_creature = None;
                            editor.binding_selection = None;
                            editor.tool = Tool::Creature;
                            if let Some(entry) = editor.doc.meta.entry(creature) {
                                editor.status = (
                                    format!(
                                        "已选择生物「{}」，在视口里点方块放置",
                                        project::plain(&entry.name)
                                    ),
                                    false,
                                );
                            }
                        }
                        // 原版生物：选中已有的同模型项目生物，没有就新建一个。
                        Pick::VanillaCreature { model, name } => {
                            let existing = editor
                                .doc
                                .meta
                                .entries
                                .iter()
                                .find(|entry| {
                                    entry.kind == Kind::Creature
                                        && (entry.identifier == model
                                            || entry.creature.model == model)
                                })
                                .map(|entry| entry.id);
                            match existing {
                                Some(id) => {
                                    editor.selection = Some(id);
                                    editor.pending_creature = None;
                                    editor.binding_selection = None;
                                    editor.tool = Tool::Creature;
                                    editor.status = (
                                        format!("已选择生物「{name}」，在视口里点方块放置"),
                                        false,
                                    );
                                }
                                None => {
                                    // 先不新建，等第一次放到地图上再创建，避免“选一下就多出一个生物”。
                                    editor.pending_creature = Some((model, name.clone()));
                                    editor.selection = None;
                                    editor.binding_selection = None;
                                    editor.tool = Tool::Creature;
                                    editor.status = (
                                        format!(
                                            "点视口里的方块放置「{name}」，第一次放置会自动新建"
                                        ),
                                        false,
                                    );
                                }
                            }
                        }
                    }
                }
            });
        if self.tabs[index].open_story {
            self.tabs[index].open_story = false;
            self.tabs[index].dialog = Some(ProjectDialog::Story);
        }
    }

    fn project_status_bar(&mut self, ctx: &Context, index: usize) {
        let id = self.tabs[index].doc.meta.id;
        egui::TopBottomPanel::bottom(egui::Id::new(("project status", id)))
            .exact_height(26.)
            .frame(Frame::new().fill(HEADER))
            .show(ctx, |ui| {
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().top(),
                    Stroke::new(1_f32, LINE),
                );
                Frame::new()
                    .inner_margin(Margin::symmetric(12, 0))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            let editor = &mut self.tabs[index];
                            let error = editor.status.1;
                            ui.label(RichText::new("●").size(8.).color(if error {
                                RED
                            } else {
                                GREEN
                            }));
                            let width = (ui.available_width() - 250.).max(80.);
                            ui.add_sized(
                                [width, 20.],
                                egui::Label::new(
                                    RichText::new(&editor.status.0).size(11.).color(if error {
                                        RED
                                    } else {
                                        MUTED
                                    }),
                                )
                                .truncate(),
                            )
                            .on_hover_text(editor.status.0.clone());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if editor.dirty() {
                                    ui.label(RichText::new("● 未保存").size(10.5).color(MUTED));
                                }
                                if let Some(pos) = editor.hover {
                                    ui.label(
                                        RichText::new(format!(
                                            "X {}   Y {}   Z {}",
                                            pos[0], pos[1], pos[2]
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(GREEN),
                                    );
                                }
                            });
                        });
                    });
            });
    }

    fn show_global_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut keep = true;
        let modal = if matches!(dialog, GlobalDialog::Settings(_)) {
            let id = egui::Id::new("application settings");
            egui::Modal::new(id).area(egui::Modal::default_area(id).default_size(vec2(600., 420.)))
        } else {
            egui::Modal::new(egui::Id::new("global dialog"))
        };
        let response = modal
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, LINE))
                    .corner_radius(13.)
                    .inner_margin(Margin::same(22)),
            )
            .show(ctx, |ui| {
                ui.set_width(495.);
                match &mut dialog {
                    GlobalDialog::Create(form) => {
                        heading(ui, "创建地图", 24.);
                        if let Some(submit) = details_form(ui, form, "创建并打开") {
                            if submit {
                                let cover = form.cover.as_ref().unwrap_or(&Cover::Keep);
                                match self.store.create(form.fields.clone(), cover) {
                                    Ok(meta) => {
                                        self.refresh();
                                        self.open(ctx, meta);
                                        self.message(Ok(()), "已创建 1.19.4 超平坦世界");
                                        keep = false;
                                    }
                                    Err(error) => form.error = Some(format!("{error:#}")),
                                }
                            } else {
                                keep = false;
                            }
                        }
                    }
                    GlobalDialog::Import => {
                        heading(ui, "导入 Minecraft 地图", 24.);
                        ui.label(
                            RichText::new(
                                "从 Minecraft Java 1.19.4 的世界文件夹或 ZIP 创建项目副本。",
                            )
                            .color(MUTED),
                        );
                        ui.add_space(14.);
                        let mut picked = None;
                        ui.horizontal(|ui| {
                            if action(ui, "选择 ZIP 或 level.dat", GREEN, true, 168.).clicked() {
                                picked = rfd::FileDialog::new()
                                    .add_filter("Minecraft 世界", &["zip", "dat"])
                                    .pick_file();
                            }
                            if action(ui, "选择世界文件夹", TEXT, false, 137.).clicked() {
                                picked = rfd::FileDialog::new().pick_folder();
                            }
                        });
                        ui.add_space(9.);
                        if ui.button("取消").clicked() {
                            keep = false;
                        }
                        if let Some(path) = picked {
                            match self.store.import(&path) {
                                Ok(meta) => {
                                    self.refresh();
                                    self.open(ctx, meta);
                                    self.message(Ok(()), "地图已导入");
                                }
                                Err(error) => self.message(Err(error), ""),
                            }
                            keep = false;
                        }
                    }
                    GlobalDialog::Remove(meta) => {
                        heading(ui, "删除本地项目", 24.);
                        styled_label(ui, &meta.details.name, 17., TEXT);
                        ui.label(RichText::new("项目会移到 projects/.trash。").color(MUTED));
                        ui.add_space(15.);
                        ui.horizontal(|ui| {
                            if action(ui, "删除项目", RED, false, 100.).clicked() {
                                let result = self.store.remove(meta.id);
                                if result.is_ok() {
                                    self.close(meta.id);
                                    self.covers.remove(&meta.id);
                                    self.refresh();
                                }
                                self.message(result, "项目已移到回收目录");
                                keep = false;
                            }
                            if action(ui, "取消", TEXT, false, 83.).clicked() {
                                keep = false;
                            }
                        });
                    }
                    GlobalDialog::Settings(page) => {
                        keep = self.settings_dialog(ui, ctx, page);
                    }
                    GlobalDialog::Quit => {
                        heading(ui, "有未保存的项目", 24.);
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            let save = action(ui, "保存全部并退出", GREEN, true, 137.).clicked();
                            let discard = action(ui, "放弃更改并退出", RED, false, 123.).clicked();
                            let dirty: Vec<_> = self
                                .tabs
                                .iter()
                                .filter(|tab| tab.dirty())
                                .map(|tab| tab.doc.meta.id)
                                .collect();
                            if discard || (save && dirty.into_iter().all(|id| self.save(id))) {
                                self.may_quit = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                keep = false;
                            }
                            if action(ui, "取消", TEXT, false, 75.).clicked() {
                                keep = false;
                            }
                        });
                    }
                }
            });
        if keep && !response.should_close() {
            self.dialog = Some(dialog);
        }
    }

    fn show_project_dialog(&mut self, ctx: &Context, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let Some(mut dialog) = self.tabs[index].dialog.take() else {
            return;
        };
        let id = self.tabs[index].doc.meta.id;
        let mut keep = true;
        let response = egui::Modal::new(egui::Id::new(("project dialog", id)))
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, LINE))
                    .corner_radius(13.)
                    .inner_margin(Margin::same(22)),
            )
            .show(ctx, |ui| {
                let width = match &dialog {
                    ProjectDialog::Story => {
                        (ctx.screen_rect().width() - 140.).clamp(800., 1220.)
                    }
                    ProjectDialog::Creature(_) => 560.,
                    _ => 495.,
                };
                ui.set_width(width);
                match &mut dialog {
                    ProjectDialog::Settings(form) => {
                        heading(ui, "地图设置", 24.);
                        if let Some(submit) = details_form(ui, form, "应用设置") {
                            if submit {
                                if project::plain(&form.fields.name).trim().is_empty() {
                                    form.error = Some("请填写地图名称".into());
                                } else {
                                    let editor = &mut self.tabs[index];
                                    editor.doc.meta.details = form.fields.clone();
                                    if let Some(cover) = form.cover.take() {
                                        editor.pending_cover = cover;
                                    }
                                    editor.doc.dirty = true;
                                    editor.status = ("设置已应用，请保存项目".into(), false);
                                    keep = false;
                                }
                            } else {
                                keep = false;
                            }
                        }
                    }
                    ProjectDialog::Close => {
                        heading(ui, "项目有未保存的更改", 24.);
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            if action(ui, "保存并关闭", GREEN, true, 110.).clicked() && self.save(id)
                            {
                                self.pending_close = Some(id);
                                keep = false;
                            }
                            if action(ui, "放弃更改", RED, false, 100.).clicked() {
                                self.pending_close = Some(id);
                                keep = false;
                            }
                            if action(ui, "取消", TEXT, false, 82.).clicked() {
                                keep = false;
                            }
                        });
                    }
                    ProjectDialog::Creature(form) => {
                        heading(ui, "新建生物", 23.);
                        ui.label(
                            RichText::new(
                                "人形生物会导入玩家皮肤并生成 NPC 身体；动物生物使用原版实体模型。",
                            )
                            .color(MUTED)
                            .size(12.),
                        );
                        ui.add_space(10.);
                        ui.label(RichText::new("生物名称").size(13.).strong().color(TEXT));
                        ui.add(
                            egui::TextEdit::singleline(&mut form.name)
                                .char_limit(64)
                                .desired_width(f32::INFINITY)
                                .background_color(INSET)
                                .text_color(TEXT)
                                .margin(Margin::symmetric(11, 8)),
                        );
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 10.) * 0.5;
                            if choice_card(
                                ui,
                                "人形生物",
                                "导入 Steve / Alex 或自己的皮肤",
                                form.kind == CreatureKind::Humanoid,
                                width,
                            )
                            .clicked()
                            {
                                form.kind = CreatureKind::Humanoid;
                            }
                            ui.add_space(10.);
                            if choice_card(
                                ui,
                                "动物生物",
                                "使用原版实体模型，例如猪或村民",
                                form.kind == CreatureKind::Animal,
                                width,
                            )
                            .clicked()
                            {
                                form.kind = CreatureKind::Animal;
                            }
                        });
                        ui.add_space(12.);
                        match form.kind {
                            CreatureKind::Humanoid => {
                                ui.label(RichText::new("玩家皮肤").size(13.).strong().color(TEXT));
                                ui.horizontal(|ui| {
                                    for (name, label) in [("steve", "Steve"), ("alex", "Alex")] {
                                        let active = form.preset == name;
                                        if ui.selectable_label(active, label).clicked() {
                                            form.preset = name.into();
                                            form.pixels = project::default_skin(name);
                                            form.slim = project::skin_is_slim(name);
                                        }
                                    }
                                    if ui.button("导入皮肤 PNG").clicked() {
                                        if let Some(path) = rfd::FileDialog::new()
                                            .add_filter("Minecraft 皮肤", &["png"])
                                            .set_title("选择 64 × 64 玩家皮肤")
                                            .pick_file()
                                        {
                                            let result = std::fs::read(&path)
                                                .map_err(anyhow::Error::from)
                                                .and_then(|bytes| {
                                                    project::skin_pixels_from_png(&bytes)
                                                });
                                            match result {
                                                Ok(pixels) => {
                                                    form.pixels = pixels;
                                                    form.preset = "custom".into();
                                                    form.error = None;
                                                }
                                                Err(error) => {
                                                    form.error =
                                                        Some(format!("无法读取皮肤：{error:#}"))
                                                }
                                            }
                                        }
                                    }
                                });
                                ui.add_space(6.);
                                ui.horizontal(|ui| {
                                    skin_preview(ui, &form.pixels, 2.);
                                    ui.add_space(8.);
                                    ui.vertical(|ui| {
                                        ui.checkbox(
                                            &mut form.slim,
                                            RichText::new("纤细手臂（Alex 模型）").size(12.),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "{} 个像素点",
                                                form.pixels.len()
                                            ))
                                            .size(11.)
                                            .color(MUTED),
                                        );
                                        ui.label(
                                            RichText::new(
                                                "皮肤会写入 resources.zip，并用方块模型 + item_display 显示人形。",
                                            )
                                            .size(10.5)
                                            .color(MUTED),
                                        );
                                    });
                                });
                            }
                            CreatureKind::Animal => {
                                ui.label(
                                    RichText::new("原版实体模型").size(13.).strong().color(TEXT),
                                );
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut form.model)
                                            .desired_width(210.)
                                            .background_color(INSET)
                                            .text_color(TEXT),
                                    );
                                    ui.menu_button("常用", |ui| {
                                        for (name, id) in [
                                            ("猪", "minecraft:pig"),
                                            ("牛", "minecraft:cow"),
                                            ("村民", "minecraft:villager"),
                                            ("僵尸", "minecraft:zombie"),
                                            ("狼", "minecraft:wolf"),
                                            ("猫", "minecraft:cat"),
                                            ("蜜蜂", "minecraft:bee"),
                                            ("铁傀儡", "minecraft:iron_golem"),
                                        ] {
                                            if ui.button(name).clicked() {
                                                form.model = id.into();
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                });
                            }
                        }
                        if let Some(error) = &form.error {
                            ui.add_space(6.);
                            ui.label(RichText::new(error).color(RED));
                        }
                        ui.add_space(12.);
                        let mut submit = false;
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action(ui, "创建生物", GREEN, true, 110.).clicked() {
                                submit = true;
                            }
                            if action(ui, "取消", TEXT, false, 78.).clicked() {
                                keep = false;
                            }
                        });
                        if submit {
                            let name = project::plain(&form.name).trim().to_owned();
                            if name.is_empty() {
                                form.error = Some("请填写生物名称".into());
                            } else {
                                let identifier = match form.kind {
                                    CreatureKind::Humanoid => "minecraft:armor_stand".to_owned(),
                                    CreatureKind::Animal => form.model.clone(),
                                };
                                let mut entry = Entry::new(Kind::Creature, name.clone(), identifier);
                                entry.path = unique_entry_path(
                                    &self.tabs[index].doc.meta,
                                    &project::join_path(
                                        &form.folder,
                                        &project::sanitize_segment(&name),
                                    ),
                                );
                                entry.creature.kind = form.kind;
                                match form.kind {
                                    CreatureKind::Humanoid => {
                                        entry.creature.model = "minecraft:armor_stand".into();
                                        entry.creature.skin = SkinConfig {
                                            preset: form.preset.clone(),
                                            slim: form.slim,
                                            pixels: form.pixels.clone(),
                                        };
                                    }
                                    CreatureKind::Animal => {
                                        entry.creature.model = form.model.clone();
                                        entry.identifier = form.model.clone();
                                    }
                                }
                                let entry_id = entry.id;
                                let editor = &mut self.tabs[index];
                                editor.doc.meta.entries.push(entry);
                                editor.doc.dirty = true;
                                editor.selection = Some(entry_id);
                                // 创建完成后直接进入原生模型工作室，后续模型和动画在同一个工作流里完成。
                                editor.model_window = Some(entry_id);
                                editor.binding_selection = None;
                                editor.tool = Tool::Creature;
                                keep = false;
                            }
                        }
                    }
                    ProjectDialog::Story => {
                        heading(ui, "剧情编辑器", 23.);
                        ui.label(
                            RichText::new(
                                "每个内容是一个剧情节点：绑定触发生物、前提条件、内容树、物品、命令和后续任务；拖动卡片整理，把 out 拖到另一个内容的 in 上连线。",
                            )
                            .color(MUTED)
                            .size(12.),
                        );
                        ui.add_space(5.);
                        ui.separator();
                        let height = (ctx.screen_rect().height() - 230.).clamp(320., 860.);
                        let editor = &mut self.tabs[index];
                        let back = editor.back_button(ui);
                        let reference = editor.story.selected.and_then(|id| navigation::references(ui, &editor.doc.meta, id));
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                if story_editor(ui, &mut editor.doc.meta, &mut editor.story) {
                                    editor.doc.dirty = true;
                                }
                            },
                        );
                        if let Some(target) = reference {
                            editor.jump(ctx, navigation::Location::Story(editor.story.selected), target);
                            keep = false;
                        }
                        if let Some(preset) = editor.story.open_preset.take() {
                            if let Some(target) = navigation::preset(&editor.doc.meta, preset) {
                                editor.jump(ctx, navigation::Location::Story(editor.story.selected), target);
                                keep = false;
                            }
                        }
                        if back || action(ui, "完成", TEXT, false, 84.).clicked() {
                            keep = false;
                        }
                    }
                }
            });
        if keep && !response.should_close() {
            self.tabs[index].dialog = Some(dialog);
        }
    }

    fn export(&mut self, id: Uuid) {
        let Some(index) = self.tab(id) else {
            return;
        };
        if self.tabs[index].dirty() && !self.save(id) {
            return;
        }
        let Some(meta) = self.projects.iter().find(|item| item.id == id).cloned() else {
            return;
        };
        if let Some(target) = rfd::FileDialog::new()
            .add_filter("Minecraft 地图 ZIP", &["zip"])
            .set_file_name(format!("{}.zip", project::filename(&meta.details.name)))
            .save_file()
        {
            let result = self.store.export(&meta, &target);
            let report = match result {
                Ok(()) => (format!("已导出至 {}", target.display()), false),
                Err(error) => (format!("{error:#}"), true),
            };
            self.status.clone_from(&report);
            self.tabs[index].status = report;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        resize_at_edge_press(ctx);
        self.poll_client(ctx);
        self.autosave(ctx);
        if self.play_rx.is_some() {
            let mut finished = false;
            if let Some((id, receiver)) = &self.play_rx {
                loop {
                    let event = match receiver.try_recv() {
                        Ok(event) => event,
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            PlayEvent::Done(Err("试玩准备任务已中断".into()), false)
                        }
                    };
                    match event {
                        PlayEvent::Progress(message) => {
                            let report = (message, false);
                            if let Some(index) = self.tab(*id) {
                                self.tabs[index].status = report.clone();
                            }
                            self.status = report;
                        }
                        PlayEvent::Client(progress) => {
                            self.play_client_download = settings::download_status(progress);
                            ctx.request_repaint_of(viewport_of(*id));
                        }
                        PlayEvent::Done(result, trace) => {
                            finished = true;
                            if let (true, Ok(launch), Some(index)) = (trace, &result, self.tab(*id))
                            {
                                self.tabs[index]
                                    .logic_trace
                                    .attach(launch.directory.join("logs/latest.log"));
                            }
                            let report = match result {
                                Ok(launch) => (
                                    format!(
                                        "已启动游戏，本次试玩的独立存档：{}",
                                        launch.world.display()
                                    ),
                                    false,
                                ),
                                Err(error) => (error, true),
                            };
                            if let Some(index) = self.tab(*id) {
                                self.tabs[index].status = report.clone();
                            }
                            self.status = report;
                            self.play_client_download = None;
                            ctx.request_repaint_of(viewport_of(*id));
                            break;
                        }
                    }
                }
            }
            if finished {
                self.play_rx = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        if ctx.input(|input| input.viewport().close_requested())
            && !self.may_quit
            && self.tabs.iter().any(Editor::dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(GlobalDialog::Quit);
        }
        self.root_title_bar(ctx);
        self.footer(ctx);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG))
            .show(ctx, |ui| self.dashboard(ctx, ui));
        self.show_global_dialog(ctx);
        if let Some(progress) = self.client_download.or_else(|| {
            self.play_rx
                .as_ref()
                .filter(|(id, _)| self.tab(*id).is_none())?;
            self.play_client_download
        }) {
            settings::download_dialog(ctx, progress);
        }
        self.draw_project_windows(ctx);
    }
}

fn style(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let font_dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .map(|dir| dir.join("Fonts"));
    let system_font = [
        font_dir.as_ref().map(|dir| dir.join("msyh.ttc")),
        Some("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into()),
        Some("/System/Library/Fonts/PingFang.ttc".into()),
    ]
    .into_iter()
    .flatten()
    .find_map(|font| std::fs::read(font).ok());
    if let Some(font) = system_font {
        let name = "system-cjk".to_owned();
        fonts
            .font_data
            .insert(name.clone(), Arc::new(egui::FontData::from_owned(font)));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = INSET;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, LINE);
    style.visuals.widgets.inactive.bg_fill = INSET;
    style.visuals.widgets.inactive.weak_bg_fill = INSET;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, LINE);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 38, 44);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(38, 38, 44);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, GREEN);
    style.visuals.widgets.active.bg_fill = SELECTED;
    style.visuals.widgets.active.weak_bg_fill = SELECTED;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1_f32, GREEN);
    style.visuals.widgets.open.bg_fill = PANEL;
    style.visuals.widgets.open.weak_bg_fill = CONTROL;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1_f32, LINE);
    style.visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(7);
    style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(7);
    style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(7);
    style.visuals.widgets.active.corner_radius = egui::CornerRadius::same(7);
    style.visuals.widgets.open.corner_radius = egui::CornerRadius::same(7);
    style.visuals.selection.bg_fill = widgets::ACCENT_SOFT;
    style.visuals.selection.stroke = Stroke::new(1_f32, widgets::ACCENT_LINE);
    style.spacing.item_spacing = vec2(8., 6.);
    ctx.set_style(style);
}

fn action(ui: &mut Ui, text: &str, color: Color32, primary: bool, width: f32) -> egui::Response {
    let fill = if primary {
        BLOCK_GREEN
    } else if color == RED {
        DANGER_BG
    } else {
        CONTROL
    };
    let foreground = if primary {
        Color32::from_rgb(20, 32, 18)
    } else {
        color
    };
    let button = egui::Button::new(RichText::new(text).size(14.).color(foreground).strong())
        .min_size(vec2(width, 35.))
        .corner_radius(7.)
        .fill(fill)
        .stroke(Stroke::new(1_f32, if primary { BLOCK_GREEN } else { LINE }));
    ui.add(button)
}

fn hero_action(
    ui: &mut Ui,
    painter: &egui::Painter,
    id: &str,
    rect: Rect,
    label: &str,
    primary: bool,
) -> egui::Response {
    let response = ui.interact(
        rect,
        ui.id().with(("hero action", id)),
        egui::Sense::click(),
    );
    let fill = if primary {
        if response.hovered() {
            BLOCK_GREEN_LIGHT
        } else {
            BLOCK_GREEN
        }
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        CONTROL
    };
    let text = if primary {
        Color32::from_rgb(20, 32, 18)
    } else {
        TEXT
    };
    painter.rect(
        rect,
        7.,
        fill,
        Stroke::new(1_f32, if primary { fill } else { LINE }),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(14.),
        text,
    );
    response
}

fn heading(ui: &mut Ui, title: &str, size: f32) {
    ui.label(RichText::new(title).size(size).strong().color(TEXT));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowButton {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// 自绘的窗口按钮图形，避免字体里没有对应符号。
fn draw_window_button(
    paint: &egui::Painter,
    center: egui::Pos2,
    button: WindowButton,
    color: Color32,
) {
    let stroke = Stroke::new(1.1_f32, color);
    match button {
        WindowButton::Minimize => {
            paint.line_segment([center + vec2(-5., 0.5), center + vec2(5., 0.5)], stroke);
        }
        WindowButton::Maximize => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(10., 10.)),
                0.,
                stroke,
                StrokeKind::Inside,
            );
        }
        WindowButton::Restore => {
            paint.rect_stroke(
                Rect::from_min_size(center + vec2(-4., -2.5), vec2(8., 8.)),
                0.,
                stroke,
                StrokeKind::Inside,
            );
            paint.line_segment([center + vec2(1., -5.), center + vec2(5., -5.)], stroke);
            paint.line_segment([center + vec2(5., -5.), center + vec2(5., -1.)], stroke);
        }
        WindowButton::Close => {
            paint.line_segment([center + vec2(-4.5, -4.5), center + vec2(4.5, 4.5)], stroke);
            paint.line_segment([center + vec2(-4.5, 4.5), center + vec2(4.5, -4.5)], stroke);
        }
    }
}

/// 无边框窗口的边缘缩放：不占用任何控件，只在按下鼠标时判断是否贴着窗口边缘。
fn resize_at_edge_press(ctx: &Context) {
    if !ctx.input(|input| input.pointer.primary_pressed()) {
        return;
    }
    let Some(pos) = ctx.input(|input| input.pointer.latest_pos()) else {
        return;
    };
    let screen = ctx.screen_rect();
    const EDGE: f32 = 5.;
    const CORNER: f32 = 14.;
    let direction = if pos.y >= screen.bottom() - EDGE {
        if pos.x <= screen.left() + CORNER {
            Some(egui::viewport::ResizeDirection::SouthWest)
        } else if pos.x >= screen.right() - CORNER {
            Some(egui::viewport::ResizeDirection::SouthEast)
        } else {
            Some(egui::viewport::ResizeDirection::South)
        }
    } else if pos.y >= screen.top() + 34. {
        if pos.x <= screen.left() + EDGE {
            Some(egui::viewport::ResizeDirection::West)
        } else if pos.x >= screen.right() - EDGE {
            Some(egui::viewport::ResizeDirection::East)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(direction) = direction {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
    }
}

fn window_controls(ui: &mut Ui, ctx: &Context, salt: &str, controls: Rect, maximized: bool) {
    let buttons = [
        (WindowButton::Minimize, 0),
        (
            if maximized {
                WindowButton::Restore
            } else {
                WindowButton::Maximize
            },
            1,
        ),
        (WindowButton::Close, 2),
    ];
    for (button, slot) in buttons {
        let area = Rect::from_min_size(
            controls.min + vec2(slot as f32 * 44., 0.),
            vec2(44., controls.height()),
        );
        let response = ui
            .interact(
                area,
                ui.id().with(("window button", salt, slot)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            ui.painter().rect_filled(
                area,
                0.,
                if button == WindowButton::Close {
                    Color32::from_rgb(196, 62, 58)
                } else {
                    Color32::from_rgb(46, 46, 52)
                },
            );
        }
        draw_window_button(
            ui.painter(),
            area.center(),
            button,
            if button == WindowButton::Close && response.hovered() {
                Color32::WHITE
            } else {
                TEXT
            },
        );
        if response.clicked() {
            match button {
                WindowButton::Minimize => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true))
                }
                WindowButton::Maximize => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true))
                }
                WindowButton::Restore => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false))
                }
                WindowButton::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }
}

/// 标题栏中间区域：拖动移动窗口，双击最大化，并居中显示标题。
fn title_drag(ui: &mut Ui, ctx: &Context, salt: &str, drag: Rect, maximized: bool, title: &str) {
    let response = ui.interact(
        drag,
        ui.id().with(("title drag", salt)),
        egui::Sense::click_and_drag(),
    );
    if response.dragged() {
        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
    ui.painter().text(
        drag.center(),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(12.),
        MUTED,
    );
}

fn choice_card(ui: &mut Ui, title: &str, hint: &str, active: bool, width: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 62.), egui::Sense::click());
    let fill = if active {
        SELECTED
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        CONTROL
    };
    let stroke = Stroke::new(1.2_f32, if active { GREEN } else { LINE });
    let paint = ui.painter_at(rect);
    paint.rect(rect, 8., fill, stroke, StrokeKind::Inside);
    paint.text(
        rect.left_top() + vec2(12., 11.),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(14.),
        if active { GREEN } else { TEXT },
    );
    paint.text(
        rect.left_top() + vec2(12., 33.),
        Align2::LEFT_TOP,
        hint,
        FontId::proportional(10.5),
        MUTED,
    );
    if active {
        paint.circle_filled(rect.right_top() + vec2(-12., 12.), 3.4, GREEN);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn skin_preview(ui: &mut Ui, pixels: &[[u8; 4]], scale: f32) {
    let size = 64. * scale;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let paint = ui.painter_at(rect);
    paint.rect(
        rect,
        4.,
        Color32::from_rgb(10, 10, 12),
        Stroke::new(1_f32, LINE),
        StrokeKind::Inside,
    );
    if pixels.len() != 64 * 64 {
        return;
    }
    for y in 0..64 {
        for x in 0..64 {
            let pixel = pixels[y * 64 + x];
            if pixel[3] == 0 {
                continue;
            }
            paint.rect_filled(
                Rect::from_min_size(
                    rect.min + vec2(x as f32 * scale, y as f32 * scale),
                    vec2(scale, scale),
                ),
                0.,
                Color32::from_rgba_unmultiplied(pixel[0], pixel[1], pixel[2], pixel[3]),
            );
        }
    }
}

fn cover_texture(ctx: &Context, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(ctx.load_texture(
        "world cover",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    ))
}

fn paint_cover(paint: &egui::Painter, rect: Rect, cover: Option<&egui::TextureHandle>) {
    if let Some(cover) = cover {
        paint.image(
            cover.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        // 没有自定义封面的存档：保留彩色方块图标。
        paint.rect_filled(rect, 8., Color32::from_rgb(37, 56, 42));
        block_mark(paint, rect.center(), rect.width() * 0.51, true);
    }
}

fn styled_label(ui: &mut Ui, content: &str, size: f32, default: Color32) {
    let mut job = egui::text::LayoutJob::default();
    for (text, style) in project::segments(content) {
        let color = style.color.map_or(default, |index| {
            let rgb = COLORS[index];
            Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        });
        job.append(
            &text,
            0.,
            egui::TextFormat {
                font_id: FontId::proportional(size),
                color,
                italics: style.italic,
                extra_letter_spacing: if style.bold { 0.45 } else { 0.0 },
                underline: if style.underlined {
                    Stroke::new(1_f32, color)
                } else {
                    Stroke::NONE
                },
                strikethrough: if style.strikethrough {
                    Stroke::new(1_f32, color)
                } else {
                    Stroke::NONE
                },
                ..Default::default()
            },
        );
    }
    ui.add(egui::Label::new(job).truncate());
}

fn date_label(ms: i64) -> String {
    let Ok(date) = time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000)) else {
        return "—".into();
    };
    let local = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    date.to_offset(local)
        .format(time::macros::format_description!(
            "[year]-[month]-[day]  [hour]:[minute]"
        ))
        .unwrap_or_default()
}

fn details_form(ui: &mut Ui, form: &mut DetailsForm, submit: &str) -> Option<bool> {
    ui.add_space(10.);
    form_label(ui, "地图名称");
    ui.add(
        egui::TextEdit::singleline(&mut form.fields.name)
            .char_limit(96)
            .desired_width(f32::INFINITY)
            .frame(true)
            .background_color(INSET)
            .text_color(TEXT)
            .hint_text(RichText::new("输入地图名称").color(MUTED))
            .margin(Margin::symmetric(11, 8)),
    );
    ui.add_space(7.);
    form_label(ui, "地图描述");
    ui.add(
        egui::TextEdit::multiline(&mut form.fields.description)
            .char_limit(1500)
            .desired_width(f32::INFINITY)
            .desired_rows(3)
            .frame(true)
            .background_color(INSET)
            .text_color(TEXT)
            .hint_text(RichText::new("说明玩法、背景或制作信息").color(MUTED))
            .margin(Margin::symmetric(11, 9)),
    );
    ui.add_space(7.);
    form_label(ui, "地图作者");
    ui.add(
        egui::TextEdit::singleline(&mut form.fields.author)
            .char_limit(96)
            .desired_width(f32::INFINITY)
            .frame(true)
            .background_color(INSET)
            .text_color(TEXT)
            .hint_text(RichText::new("输入作者名称").color(MUTED))
            .margin(Margin::symmetric(11, 8)),
    );
    ui.add_space(5.);
    ui.label(
        RichText::new("名称支持原版颜色代码，例如 &a绿色 或 &6金色")
            .size(12.)
            .color(MUTED),
    );
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(6.)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("名称预览").size(12.).color(MUTED));
                if project::plain(&form.fields.name).trim().is_empty() {
                    ui.label(RichText::new("地图名称").size(14.).color(MUTED));
                } else {
                    styled_label(ui, &form.fields.name, 15., TEXT);
                }
            });
        });
    ui.add_space(9.);
    ui.horizontal(|ui| {
        ui.label(RichText::new("游戏版本").strong().color(TEXT));
        egui::ComboBox::from_id_salt("minecraft version")
            .selected_text(RichText::new("Java 1.19.4").color(TEXT))
            .width(140.)
            .show_ui(ui, |ui| {
                ui.selectable_label(true, "Java 1.19.4")
                    .on_hover_text("当前支持的版本");
            });
    });
    ui.add_space(4.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(68., 68.), egui::Sense::hover());
        paint_cover(ui.painter(), rect, form.image.as_ref());
        ui.vertical(|ui| {
            ui.label(RichText::new("地图封面").strong().color(TEXT));
            ui.add_space(4.);
            ui.horizontal(|ui| {
                if ui.button("选择图片").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("图片文件", &["png", "jpg", "jpeg", "webp"])
                        .pick_file()
                    {
                        match project::load_cover(&path) {
                            Ok(bytes) => {
                                form.image = cover_texture(ui.ctx(), &bytes);
                                form.cover = Some(Cover::Replace(bytes));
                                form.error = None;
                            }
                            Err(error) => form.error = Some(format!("{error:#}")),
                        }
                    }
                }
                if form.image.is_some() && ui.button("移除封面").clicked() {
                    form.image = None;
                    form.cover = Some(Cover::Remove);
                }
            });
        });
    });
    if let Some(error) = &form.error {
        ui.label(RichText::new(error).color(RED));
    }
    ui.add_space(10.);
    let mut result = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if action(ui, submit, GREEN, true, 110.).clicked() {
            result = Some(true);
        }
        if action(ui, "取消", TEXT, false, 78.).clicked() {
            result = Some(false);
        }
    });
    result
}

fn form_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.).strong().color(TEXT));
}

fn valid_block(atlas: &Atlas, id: &str) -> bool {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    !minecraft::is_air(name) && project::valid_identifier(id) && atlas.blocks.contains(name)
}

/// 抽屉里点了原版生物：选中同模型的项目生物，没有就新建一个。
/// 返回（条目 id，是否新建）。
fn select_or_create_creature(meta: &mut Meta, model: &str, name: &str) -> (Uuid, bool) {
    if let Some(id) = meta
        .entries
        .iter()
        .find(|entry| {
            entry.kind == Kind::Creature
                && (entry.identifier == model || entry.creature.model == model)
        })
        .map(|entry| entry.id)
    {
        return (id, false);
    }
    let mut entry = Entry::new(Kind::Creature, name.to_owned(), model.to_owned());
    entry.creature.kind = CreatureKind::Animal;
    entry.creature.model = model.to_owned();
    entry.path = unique_entry_path(
        meta,
        &format!(
            "{}/{}",
            Kind::Creature.folder(),
            project::sanitize_segment(name)
        ),
    );
    let id = entry.id;
    meta.entries.push(entry);
    (id, true)
}

fn unique_entry_path(meta: &Meta, path: &str) -> String {
    let mut candidate = path.to_owned();
    let mut number = 2;
    while meta
        .entries
        .iter()
        .any(|entry| entry.path.eq_ignore_ascii_case(&candidate))
    {
        candidate = project::numbered_path(path, number);
        number += 1;
    }
    candidate
}

/// 视口左侧竖排工具条：图标 + 名称 + 快捷键。
fn tool_rail(rect: Rect, editor: &mut Editor, ui: &mut Ui) {
    egui::Area::new(ui.id().with("tool rail"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.left_top() + vec2(10., 11.))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(11)
                .inner_margin(Margin::same(5))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        for tool in Tool::ALL {
                            let active = editor.tool == tool;
                            if tool_button(ui, active, tool).clicked() {
                                editor.tool = tool;
                                editor.region_a = None;
                            }
                        }
                    });
                });
        });
}

fn tool_button(ui: &mut Ui, active: bool, tool: Tool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(52., 55.), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if active {
        SELECTED
    } else if hovered {
        CONTROL_HOVER
    } else {
        CONTROL
    };
    let stroke = if active {
        Stroke::new(1.2_f32, GREEN)
    } else {
        Stroke::new(1_f32, LINE)
    };
    let tint = if active { GREEN } else { TEXT };
    let paint = ui.painter_at(rect);
    paint.rect(rect, 9., fill, stroke, StrokeKind::Inside);
    if active {
        paint.rect_filled(
            Rect::from_min_size(rect.min + vec2(3., 10.), vec2(2.4, rect.height() - 20.)),
            1.2,
            GREEN,
        );
    }
    tool_icon(&paint, rect.center_top() + vec2(0., 19.), tool, tint);
    paint.text(
        rect.center_bottom() - vec2(0., 8.5),
        Align2::CENTER_BOTTOM,
        tool.title(),
        FontId::proportional(9.5),
        if active { GREEN } else { MUTED },
    );
    response.on_hover_text(format!(
        "{}  ({})\n{}",
        tool.title(),
        tool.key(),
        tool.hint()
    ))
}

fn tool_icon(paint: &egui::Painter, center: egui::Pos2, tool: Tool, tint: Color32) {
    let stroke = Stroke::new(1.5_f32, tint);
    match tool {
        Tool::View => {
            paint.circle_stroke(center, 8., stroke);
            paint.circle_filled(center, 3.2, tint);
            paint.line_segment(
                [center + vec2(-11., -9.), center + vec2(-7.5, -6.5)],
                Stroke::new(1.2_f32, tint),
            );
        }
        // 放置方块图标保留品牌绿。
        Tool::Place => cube_glyph(paint, center, 21., BLOCK_GREEN),
        Tool::Remove => {
            paint.rect_filled(
                Rect::from_min_size(center + vec2(-8., -9.), vec2(16., 2.2)),
                1.,
                tint,
            );
            paint.rect_filled(
                Rect::from_center_size(center + vec2(0., -11.), vec2(7., 2.)),
                1.,
                tint,
            );
            paint.rect_stroke(
                Rect::from_min_size(center + vec2(-6.5, -6.), vec2(13., 14.)),
                2.5,
                stroke,
                StrokeKind::Inside,
            );
            for x in [-2.5, 0., 2.5] {
                paint.line_segment(
                    [center + vec2(x, -3.), center + vec2(x, 5.5)],
                    Stroke::new(1.1_f32, tint),
                );
            }
        }
        Tool::Region => {
            let r = Rect::from_center_size(center, vec2(19., 15.));
            let dash = |a: egui::Pos2, b: egui::Pos2| {
                for step in 0..4 {
                    let start = a + (b - a) * (step as f32 / 4.);
                    let end = a + (b - a) * ((step as f32 + 0.55) / 4.);
                    paint.line_segment([start, end], Stroke::new(1.3_f32, tint));
                }
            };
            dash(r.left_top(), r.right_top());
            dash(r.right_top(), r.right_bottom());
            dash(r.right_bottom(), r.left_bottom());
            dash(r.left_bottom(), r.left_top());
            paint.circle_filled(r.left_top(), 2.2, tint);
            paint.circle_filled(r.right_bottom(), 2.2, tint);
        }
        Tool::Creature => {
            paint.circle_stroke(center + vec2(0., -7.), 4.2, stroke);
            paint.add(egui::Shape::convex_polygon(
                vec![
                    center + vec2(-6., 3.),
                    center + vec2(6., 3.),
                    center + vec2(4.5, 10.),
                    center + vec2(-4.5, 10.),
                ],
                tint,
                Stroke::NONE,
            ));
        }
    }
}

fn cube_glyph(paint: &egui::Painter, center: egui::Pos2, width: f32, tint: Color32) {
    let t = center + vec2(0., -width * 0.49);
    let l = center + vec2(-width * 0.50, -width * 0.23);
    let r = center + vec2(width * 0.50, -width * 0.23);
    let m = center + vec2(0., width * 0.05);
    let b = center + vec2(0., width * 0.56);
    let ll = center + vec2(-width * 0.50, width * 0.29);
    let rr = center + vec2(width * 0.50, width * 0.29);
    for (points, color) in [
        (vec![t, l, m, r], tint),
        (vec![l, ll, b, m], BLOCK_GREEN_MID),
        (vec![m, b, rr, r], BLOCK_GREEN_DARK),
    ] {
        paint.add(egui::Shape::convex_polygon(
            points,
            color,
            Stroke::new(0.6_f32, BLOCK_GREEN_EDGE),
        ));
    }
}

fn viewport(
    ui: &mut Ui,
    editor: &mut Editor,
    atlas: &Arc<Atlas>,
    skins: &Arc<crate::terrain::SkinAtlas>,
    entities: &Arc<crate::terrain::EntityAtlas>,
    atlas_image: egui::TextureId,
) {
    let rect = ui.max_rect().shrink(11.);
    let response = ui.interact(
        rect,
        ui.id().with("terrain view"),
        egui::Sense::click_and_drag(),
    );
    let paint = ui.painter_at(rect);
    paint.rect_filled(rect, 7., Color32::from_rgb(12, 12, 15));
    let spacing = 24.;
    let grid = Stroke::new(1_f32, Color32::from_rgb(26, 26, 31));
    for i in 1..(rect.width() / spacing) as i32 {
        paint.vline(rect.left() + i as f32 * spacing, rect.y_range(), grid);
    }
    for i in 1..(rect.height() / spacing) as i32 {
        paint.hline(rect.x_range(), rect.top() + i as f32 * spacing, grid);
    }
    if response.dragged_by(egui::PointerButton::Secondary) {
        let delta = response.drag_delta();
        editor.camera.yaw -= delta.x * 0.011;
        editor.camera.pitch = (editor.camera.pitch + delta.y * 0.010).clamp(-0.20, 1.47);
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        let limit = if editor.doc.world.is_flat() {
            4096.
        } else {
            32.
        };
        editor.camera.pan(response.drag_delta(), limit);
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        editor.camera.distance = (editor.camera.distance * (-scroll * 0.003).exp()).clamp(3., 150.);
    }
    let hit = response
        .hover_pos()
        .and_then(|cursor| editor.camera.hit(&editor.doc.world, rect, cursor));
    editor.hover = hit.map(|(block, _)| block);
    if response.secondary_clicked() {
        editor.context_block = hit.map(|(block, _)| block);
        editor.context_target = hit.map(|(_, adjacent)| adjacent);
        editor.context_pos = response.interact_pointer_pos();
    }
    if !ui.input(|input| input.pointer.primary_down()) {
        editor.stroke.clear();
    }
    let paint_drag = matches!(editor.tool, Tool::Place | Tool::Remove)
        && !editor.painting_brush
        && !editor.frame_brush
        && response.dragged_by(egui::PointerButton::Primary);
    let paint_hit = paint_drag
        && hit.is_some_and(|(block, adjacent)| {
            if editor.tool == Tool::Place && editor.stroke.contains(&block) {
                return false;
            }
            editor.stroke.insert(if editor.tool == Tool::Place {
                adjacent
            } else {
                block
            })
        });
    if (response.clicked_by(egui::PointerButton::Primary) || paint_hit)
        && editor.context_block.is_none()
    {
        editor.decoration_selection = None;
        editor.sign_draft = None;
        editor.block_selection = None;
        if editor.tool == Tool::View {
            // 浏览：左键点生物或方块即可选中，右侧操作栏显示它的设置。
            let cursor = response.interact_pointer_pos().unwrap_or(rect.center());
            if let Some((id, name)) = pick_creature(editor, rect, cursor) {
                editor.selection = Some(id);
                editor.binding_selection = None;
                editor.pending_creature = None;
                editor.status = (format!("已选择生物「{name}」"), false);
            } else if let Some((block, adjacent)) = hit {
                if !decorations::select_on_face(editor, block, adjacent, rect, cursor) {
                    select_block(editor, block, atlas);
                }
            }
        } else if let Some((block, adjacent)) = hit {
            let changed = match editor.tool {
                Tool::View => false,
                Tool::Place if editor.painting_brush => {
                    if let Err(error) = decorations::place_painting(editor, block, adjacent) {
                        editor.status = (error.to_string(), true);
                    }
                    false
                }
                Tool::Place if editor.frame_brush => {
                    if let Err(error) = decorations::place_frame(editor, block, adjacent) {
                        editor.status = (error.to_string(), true);
                    }
                    false
                }
                Tool::Place => {
                    let brush = editor
                        .brush_preset
                        .and_then(|id| {
                            editor
                                .doc
                                .meta
                                .entries
                                .iter()
                                .find(|entry| entry.id == id && entry.kind == Kind::Block)
                        })
                        .map_or_else(
                            || minecraft::default_block_state(&editor.brush),
                            Entry::placement_block,
                        );
                    place_block(editor, adjacent, &brush)
                }
                Tool::Remove => editor.remove_block(block),
                Tool::Region => {
                    let message = editor.region_click(block);
                    editor.status = (message, false);
                    false
                }
                Tool::Creature => {
                    let message = editor.place_creature(adjacent);
                    editor.status = (message, false);
                    false
                }
            };
            if changed {
                let [x, y, z] = if editor.tool == Tool::Place {
                    adjacent
                } else {
                    block
                };
                editor.status = if editor.tool == Tool::Place {
                    let label = atlas.block_name(editor.doc.world.block(adjacent));
                    (format!("已放置「{label}」  {x}  {y}  {z}"), false)
                } else {
                    (format!("{}  {x}  {y}  {z}", editor.tool.title()), false)
                };
            } else if editor.tool == Tool::Place && !editor.doc.world.in_area(adjacent) {
                editor.status = ("目标超出当前区块窗口或世界高度".into(), true);
            }
        }
    }
    editor.follow_camera();
    let revision = editor.doc.world.revision;
    let origin = editor.camera.origin.to_array();
    if editor
        .geometry
        .as_ref()
        .is_none_or(|(current, stored, _)| *current != revision || *stored != origin)
    {
        editor.geometry = Some((
            revision,
            origin,
            terrain::mesh(&editor.doc.world, editor.camera.origin, atlas),
        ));
    }
    let (_, _, mesh) = editor.geometry.as_ref().unwrap();
    // 生物用 3D 长方体模型渲染：动物贴图来自实体图集，人形贴图来自皮肤图集。
    let viewer = Some(editor.camera.eye());
    let animals = Arc::new(terrain::animal_mesh(
        &editor.doc.meta.entries,
        entities,
        editor.camera.origin,
        viewer,
    ));
    let humans = Arc::new(terrain::humanoid_mesh(
        &editor.doc.meta.entries,
        skins,
        editor.camera.origin,
        viewer,
    ));
    paint.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        terrain::Viewport {
            matrix: editor.camera.matrix(rect.size()),
            mesh: mesh.clone(),
            atlas: atlas.clone(),
            animals,
            entities: entities.clone(),
            humans,
            skins: skins.clone(),
        },
    ));
    decorations::paint(
        editor,
        rect,
        &paint,
        atlas.item_frame_icon().map(|uv| (atlas_image, uv)),
        atlas,
    );
    // 区域范围与生物生成点。
    let selected_region = editor
        .selection
        .and_then(|id| editor.doc.meta.entry(id))
        .filter(|entry| entry.kind == Kind::Region)
        .map(|entry| {
            let (min, max) = entry.region.bounds();
            (entry.id, min, max)
        });
    if editor.tool == Tool::Region || selected_region.is_some() {
        for entry in editor.doc.meta.regions() {
            let (min, max) = entry.region.bounds();
            let active = selected_region.is_some_and(|(id, _, _)| id == entry.id);
            editor.camera.region_outline(
                rect,
                min,
                max,
                if active {
                    Color32::from_rgb(210, 213, 220)
                } else {
                    Color32::from_rgb(90, 92, 100)
                },
                &paint,
            );
        }
    }
    for entry in editor
        .doc
        .meta
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Creature)
    {
        let Some(spawn) = entry.creature.spawn else {
            continue;
        };
        let foot = [
            spawn[0] as f32 + 0.5,
            spawn[1] as f32,
            spawn[2] as f32 + 0.5,
        ];
        // 选中的生物：用包围盒高亮描边（有 3D 模型时也画）。
        if editor.selection == Some(entry.id) {
            let (width, height) = creature_bounds(entry);
            let half = width * 0.5 + 0.15;
            editor.camera.outline_box(
                rect,
                [
                    spawn[0] as f32 - half,
                    spawn[1] as f32 - 0.05,
                    spawn[2] as f32 - half,
                ],
                [
                    spawn[0] as f32 + half,
                    spawn[1] as f32 + height + 0.15,
                    spawn[2] as f32 + half,
                ],
                BLOCK_GREEN,
                &paint,
            );
        }
        // 有 3D 模型的生物由 GPU 绘制，只有没贴图时才画一个标记。
        let modeled = match entry.creature.kind {
            CreatureKind::Humanoid => skins.tile(entry.id).is_some(),
            CreatureKind::Animal => entities.tile(&entry.creature.model).is_some(),
        };
        if modeled {
            continue;
        }
        let top = [foot[0], foot[1] + 1.9, foot[2]];
        if let (Some(a), Some(b)) = (
            editor.camera.project(rect, foot),
            editor.camera.project(rect, top),
        ) {
            let tint = Color32::from_rgb(190, 192, 200);
            paint.line_segment([a, b], Stroke::new(1.4_f32, tint));
            paint.circle_filled(b, 3.4, tint);
        }
    }
    // 选中的事件绑定方块：在视口里描边高亮。
    if let Some(position) = editor.binding_selection {
        editor.camera.outline(rect, position, BLOCK_GREEN, &paint);
    }
    if let Some((block, adjacent)) = hit {
        match editor.tool {
            Tool::View => {}
            Tool::Region => {
                if let Some(first) = editor.region_a {
                    let min = std::array::from_fn(|axis| first[axis].min(block[axis]));
                    let max = std::array::from_fn(|axis| first[axis].max(block[axis]));
                    editor.camera.region_outline(rect, min, max, GREEN, &paint);
                }
            }
            Tool::Creature => {
                editor
                    .camera
                    .outline(rect, adjacent, Color32::from_rgb(190, 192, 200), &paint)
            }
            Tool::Remove => editor.camera.outline(rect, block, RED, &paint),
            _ => {
                let target = if editor.tool == Tool::Place {
                    adjacent
                } else {
                    block
                };
                editor.camera.outline(rect, target, GREEN, &paint);
            }
        }
    }
    paint.rect_stroke(rect, 7., Stroke::new(1_f32, LINE), StrokeKind::Inside);
    let chip = Rect::from_min_size(rect.min + vec2(86., 12.), vec2(130., 26.));
    paint.rect_filled(chip, 5., Color32::from_rgb(20, 20, 24));
    paint.text(
        chip.center(),
        Align2::CENTER_CENTER,
        "主世界   /   3D 视口",
        FontId::proportional(12.),
        TEXT,
    );
    let tips = "右键菜单 / 拖动旋转  ·  中键平移  ·  滚轮缩放";
    let pos = rect.left_bottom() + vec2(15., -12.);
    paint.rect_filled(
        Rect::from_min_max(pos + vec2(-2., -24.), pos + vec2(282., 1.)),
        5.,
        Color32::from_rgb(20, 20, 24),
    );
    paint.text(
        pos + vec2(6., -4.),
        Align2::LEFT_BOTTOM,
        tips,
        FontId::proportional(12.),
        MUTED,
    );

    tool_rail(rect, editor, ui);

    if let (Some(block), Some(pos)) = (editor.context_block, editor.context_pos) {
        let mut close = false;
        let popup = egui::Area::new(ui.id().with("block context"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos.min(rect.right_bottom() - vec2(170., 95.)))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(150.);
                    let state = editor.doc.world.block(block).to_owned();
                    let usage = project::block_use(&state);
                    let events = project::available_events(&state);
                    ui.label(atlas.block_name(&state));
                    if decorations::menu(ui, editor, block, editor.context_target) {
                        close = true;
                        return;
                    }
                    if ui
                        .button(format!("编辑{}事件与代码", usage.label()))
                        .clicked()
                    {
                        editor.bind_block(block, None);
                        editor.binding_selection = Some(block);
                        editor.selection = None;
                        close = true;
                    }
                    ui.menu_button("+  添加事件", |ui| {
                        for kind in events {
                            if ui
                                .button(kind.label_for(usage))
                                .on_hover_text(kind.hint_for(usage))
                                .clicked()
                            {
                                let binding = editor.bind_block(block, None).id;
                                editor.binding_selection = Some(block);
                                editor.selection = None;
                                if let Some((graph, node)) =
                                    editor.doc.meta.add_block_event(binding, kind)
                                {
                                    editor.doc.dirty = true;
                                    editor.jump(
                                        ui.ctx(),
                                        navigation::Location::Map,
                                        navigation::Location::Logic(graph, Some(node)),
                                    );
                                }
                                close = true;
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button(RichText::new("删除方块").color(RED)).clicked() {
                        if editor.remove_block(block) {
                            editor.status = (
                                format!("已删除方块 {}  {}  {}", block[0], block[1], block[2]),
                                false,
                            );
                        }
                        close = true;
                    }
                });
            });
        if close
            || ui.input(|input| {
                input.key_pressed(egui::Key::Escape)
                    || (input.pointer.primary_clicked()
                        && input
                            .pointer
                            .interact_pos()
                            .is_some_and(|pos| !popup.response.rect.contains(pos)))
            })
        {
            editor.context_block = None;
            editor.context_target = None;
            editor.context_pos = None;
        }
    }
}

fn block_mark(painter: &egui::Painter, center: egui::Pos2, width: f32, filled: bool) {
    let t = center + vec2(0., -width * 0.49);
    let l = center + vec2(-width * 0.50, -width * 0.23);
    let r = center + vec2(width * 0.50, -width * 0.23);
    let m = center + vec2(0., width * 0.05);
    let b = center + vec2(0., width * 0.56);
    let ll = center + vec2(-width * 0.50, width * 0.29);
    let rr = center + vec2(width * 0.50, width * 0.29);
    let polygons = [
        ([t, l, m, r], BLOCK_GREEN),
        ([l, ll, b, m], BLOCK_GREEN_MID),
        ([m, b, rr, r], BLOCK_GREEN_DARK),
    ];
    for (polygon, color) in polygons {
        painter.add(egui::Shape::convex_polygon(
            polygon.to_vec(),
            if filled { color } else { Color32::TRANSPARENT },
            if filled {
                Stroke::NONE
            } else {
                Stroke::new(1_f32, BLOCK_GREEN_EDGE)
            },
        ));
    }
}

fn hero_art(painter: &egui::Painter, rect: Rect) {
    let anchor = pos2(rect.right() - rect.width() * 0.23, rect.top() + 105.);
    let project = |x: f32, z: f32, h: f32| anchor + vec2((x - z) * 18., (x + z) * 8.9 - h * 16.);
    let grid = Stroke::new(1_f32, Color32::from_rgb(43, 66, 48));
    for i in -7..=7 {
        let k = i as f32;
        painter.line_segment([project(-7., k, -1.), project(7., k, -1.)], grid);
        painter.line_segment([project(k, -7., -1.), project(k, 7., -1.)], grid);
    }
    let shape = |points: [egui::Pos2; 4], fill| {
        painter.add(egui::Shape::convex_polygon(
            points.to_vec(),
            fill,
            Stroke::new(0.85_f32, Color32::from_rgb(45, 65, 38)),
        ));
    };
    for z in -3_i32..=3 {
        for x in -4_i32..=4 {
            if x.abs() + z.abs() > 6 {
                continue;
            }
            let height = if (x + 1).abs() + (z + 1).abs() < 3 {
                3.
            } else if x.abs() + z.abs() < 5 {
                2.
            } else {
                1.
            };
            let shade = ((x * 17 + z * 37).rem_euclid(27)) as u8;
            let x = x as f32;
            let z = z as f32;
            let top = [
                project(x, z, height),
                project(x + 1., z, height),
                project(x + 1., z + 1., height),
                project(x, z + 1., height),
            ];
            shape(
                [
                    top[1],
                    top[2],
                    project(x + 1., z + 1., -1.),
                    project(x + 1., z, -1.),
                ],
                Color32::from_rgb(70 + shade / 3, 81 + shade / 3, 46),
            );
            shape(
                [
                    top[3],
                    top[2],
                    project(x + 1., z + 1., -1.),
                    project(x, z + 1., -1.),
                ],
                Color32::from_rgb(92 + shade / 3, 103 + shade / 3, 55),
            );
            let grass = if x > 1. && z < 0. {
                Color32::from_rgb(75 + shade / 2, 120 + shade, 129 + shade / 2)
            } else {
                Color32::from_rgb(111 + shade, 150 + shade, 78 + shade / 2)
            };
            shape(top, grass);
        }
    }
    for (x, z) in [(-3.0, -1.7), (0.4, 1.7), (2.8, 0.6)] {
        let center = project(x, z, 3.25);
        painter.rect_filled(
            Rect::from_center_size(center + vec2(0., 10.), vec2(5., 15.)),
            1.,
            Color32::from_rgb(96, 78, 47),
        );
        block_mark(painter, center, 18., true);
    }
    painter.text(
        pos2(rect.right() - 21., rect.bottom() - 17.),
        Align2::RIGHT_BOTTOM,
        "JAVA  /  1.19.4",
        FontId::monospace(11.),
        BLOCK_GREEN,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{
        Action, BlockEvent, BlockEventKind, DialogueLine, DialogueOption, RegionConfig, SkinConfig,
    };

    #[test]
    fn save_validation_accepts_namespaced_vanilla_blocks() {
        let atlas = Atlas::fallback();
        assert!(valid_block(&atlas, "minecraft:stone"));
        assert!(valid_block(&atlas, "minecraft:oak_hanging_sign"));
        assert!(!valid_block(&atlas, "minecraft:air"));
        assert!(!valid_block(&atlas, "minecraft:cherry_planks"));
    }

    #[test]
    fn doors_are_placed_as_two_halves() {
        let (lower, upper) = door_halves("minecraft:oak_door").expect("是门");
        assert!(lower.starts_with("minecraft:oak_door["), "{lower}");
        assert!(lower.contains("half=lower"), "{lower}");
        assert!(upper.contains("half=upper"), "{upper}");
        assert!(lower.contains("facing=north"), "{lower}");
        let (lower, upper) = door_halves(
            "minecraft:spruce_door[facing=east,half=upper,hinge=right,open=true,powered=true]",
        )
        .expect("是门");
        assert!(
            lower.contains("facing=east") && lower.contains("half=lower"),
            "{lower}"
        );
        assert!(
            upper.contains("hinge=right") && upper.contains("open=true"),
            "{upper}"
        );
        assert!(door_halves("minecraft:oak_planks").is_none());
        assert!(door_halves("minecraft:oak_trapdoor").is_none());
    }

    #[test]
    fn placing_a_door_writes_both_halves_and_removes_them_together() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "门测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut editor = Editor::new(store.open(meta).expect("打开项目"));
        let pos = [
            editor.doc.world.focus[0],
            editor.doc.world.focus[1] + 2,
            editor.doc.world.focus[2],
        ];
        assert!(place_block(&mut editor, pos, "minecraft:oak_door"));
        let lower = editor.doc.world.block(pos).to_owned();
        let upper = editor
            .doc
            .world
            .block([pos[0], pos[1] + 1, pos[2]])
            .to_owned();
        assert!(lower.contains("half=lower"), "{lower}");
        assert!(upper.contains("half=upper"), "{upper}");
        assert!(editor.remove_block(pos));
        assert_eq!(editor.doc.world.block(pos), AIR);
        assert_eq!(editor.doc.world.block([pos[0], pos[1] + 1, pos[2]]), AIR);
    }

    #[test]
    fn view_tool_picks_creature_under_cursor() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "点选测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut editor = Editor::new(store.open(meta).expect("打开项目"));
        let focus = editor.doc.world.focus;
        let mut entry = Entry::new(Kind::Creature, "小猪", "minecraft:pig");
        entry.creature.kind = CreatureKind::Animal;
        entry.creature.model = "minecraft:pig".into();
        entry.creature.spawn = Some(focus);
        editor.doc.meta.entries.push(entry.clone());
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 360.));
        let (id, name) = pick_creature(&editor, rect, rect.center()).expect("应该点中生物");
        assert_eq!(id, entry.id);
        assert_eq!(name, "小猪");
        // 画面边上没有生物。
        assert!(pick_creature(&editor, rect, rect.min).is_none());
    }

    #[test]
    fn view_tool_selects_each_placed_block_without_opening_events() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "方块选择测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut editor = Editor::new(store.open(meta).expect("打开项目"));
        let focus = editor.doc.world.focus;
        // 项目方块（橡木木板）和它上面的绑定。
        let mut planks = Entry::new(Kind::Block, "木板", "minecraft:oak_planks");
        planks.block.state.clear();
        let planks_id = planks.id;
        editor.doc.meta.entries.push(planks);
        let bound = [focus[0] + 3, focus[1] + 1, focus[2]];
        assert!(editor.doc.world.set(bound, "minecraft:oak_planks"));
        editor.doc.meta.bindings.push(BlockBinding {
            id: Uuid::new_v4(),
            position: bound,
            block: "minecraft:oak_planks".into(),
            preset: Some(planks_id),
            script: String::new(),
            events: Vec::new(),
        });
        // 只有项目方块、没有绑定：选中项目方块本身。
        let plain = [focus[0] + 4, focus[1] + 1, focus[2]];
        assert!(editor.doc.world.set(plain, "minecraft:oak_planks"));
        // 有绑定的方块：选中绑定。
        editor.binding_selection = None;
        editor.selection = None;
        let atlas = Atlas::fallback();
        select_block(&mut editor, bound, &atlas);
        assert_eq!(editor.block_selection, Some(bound));
        assert!(editor.binding_selection.is_none());
        assert!(editor.selection.is_none());
        // 没有绑定的项目方块：选中方块类型。
        editor.binding_selection = None;
        editor.selection = None;
        select_block(&mut editor, plain, &atlas);
        assert!(editor.binding_selection.is_none());
        assert_eq!(editor.block_selection, Some(plain));
        assert!(editor.selection.is_none());
        // 普通方块：只提示，不创建绑定。
        let stone = [focus[0] + 5, focus[1] + 1, focus[2]];
        assert!(editor.doc.world.set(stone, "minecraft:stone"));
        editor.binding_selection = None;
        editor.selection = None;
        select_block(&mut editor, stone, &atlas);
        assert!(editor.binding_selection.is_none());
        assert!(editor.selection.is_none());
        assert_eq!(editor.block_selection, Some(stone));
        assert!(editor.status.0.contains("已选择方块「石头」"));
        assert_eq!(editor.doc.meta.bindings.len(), 1);
    }

    #[test]
    fn vanilla_creature_click_selects_or_creates_once() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let mut meta = store
            .create(
                Details {
                    name: "生物选择测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");

        let (pig, created) = select_or_create_creature(&mut meta, "minecraft:pig", "猪");
        assert!(created);
        assert_eq!(
            meta.entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            1
        );
        let entry = meta.entry(pig).expect("新生物");
        assert!(entry.kind == Kind::Creature);
        assert!(entry.creature.kind == CreatureKind::Animal);
        assert_eq!(entry.creature.model, "minecraft:pig");
        assert_eq!(entry.identifier, "minecraft:pig");
        assert!(entry.path.starts_with("生物/"), "路径：{}", entry.path);

        // 再点同一个生物：复用已有条目，不重复新建。
        let (again, created) = select_or_create_creature(&mut meta, "minecraft:pig", "猪");
        assert_eq!(again, pig);
        assert!(!created);
        assert_eq!(
            meta.entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            1
        );

        // 不同生物各自建一条。
        let (cow, created) = select_or_create_creature(&mut meta, "minecraft:cow", "牛");
        assert!(created);
        assert_ne!(cow, pig);
        assert_eq!(
            meta.entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            2
        );
    }

    #[test]
    fn pending_creature_is_created_only_when_placed() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "放置测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let doc = store.open(meta).expect("打开项目");
        let focus = doc.world.focus;
        let mut editor = Editor::new(doc);

        // 抽屉里点原版生物：只挂起，不新建。
        editor.pending_creature = Some(("minecraft:pig".into(), "猪".into()));
        assert_eq!(
            editor
                .doc
                .meta
                .entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            0
        );

        // 第一次放到地图上才新建。
        let block = [focus[0], focus[1] + 1, focus[2]];
        editor.place_creature(block);
        assert_eq!(
            editor
                .doc
                .meta
                .entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            1
        );
        let id = editor.selection.expect("选中新建的生物");
        let entry = editor.doc.meta.entry(id).expect("生物");
        assert_eq!(entry.creature.spawn, Some(block));

        // 再放一次只移动生成点，不会再多出一条生物。
        editor.place_creature([focus[0] + 1, focus[1] + 1, focus[2]]);
        assert_eq!(
            editor
                .doc
                .meta
                .entries
                .iter()
                .filter(|entry| entry.kind == Kind::Creature)
                .count(),
            1
        );
        editor.selection = None;
        editor.pending_humanoid = Some("alex");
        editor.place_creature(block);
        let alex = editor.doc.meta.entry(editor.selection.unwrap()).unwrap();
        assert_eq!(alex.name, "Alex");
        assert!(alex.creature.kind == CreatureKind::Humanoid);
        assert!(alex.creature.skin.slim);
        assert!(editor.doc.meta.entry(id).unwrap().creature.kind == CreatureKind::Animal);
    }

    #[test]
    fn humanoid_uses_skin_atlas_and_box_mesh() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "人形网格测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut doc = store.open(meta).expect("打开项目");
        let mut humanoid = Entry::new(Kind::Creature, "向导", "minecraft:armor_stand");
        humanoid.creature.kind = CreatureKind::Humanoid;
        humanoid.creature.skin = SkinConfig {
            preset: "steve".into(),
            slim: false,
            pixels: project::preset_skin("steve").expect("皮肤"),
        };
        humanoid.creature.spawn = Some(doc.world.focus);
        doc.meta.entries.push(humanoid);

        let skins = crate::terrain::SkinAtlas::from_entries(&doc.meta.entries);
        assert!(!skins.is_empty(), "人形皮肤应该进入图集");
        let mesh = crate::terrain::humanoid_mesh(
            &doc.meta.entries,
            &skins,
            glam::IVec3::from_array(doc.world.focus),
            None,
        );
        // 玩家模型：头（带帽子层）+ 身体 + 双臂 + 双腿；帽子层没有顶面。
        assert_eq!(mesh.len(), 6 * 6 * 6 + 5 * 6);
        for vertex in &mesh {
            let [x, y, z] = vertex.position;
            assert!(
                x.abs() <= 1.0 && (0.0..=2.0).contains(&y) && z.abs() <= 1.0,
                "顶点越界：{x} {y} {z}"
            );
        }
    }

    /// 手动生成一个带人形生物的演示项目：`VOXEL_ATLAS_SEED_DIR=... cargo test seed_demo -- --ignored`
    #[test]
    #[ignore = "手动生成演示项目"]
    fn seed_demo_project() {
        let dir = std::env::var_os("VOXEL_ATLAS_SEED_DIR").expect("需要 VOXEL_ATLAS_SEED_DIR");
        let store = Store::new(dir.into()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "生物演示".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut doc = store.open(meta.clone()).expect("打开项目");
        let focus = doc.world.focus;
        let ground = [focus[0], focus[1] + 1, focus[2]];
        let mut humanoid = Entry::new(Kind::Creature, "向导", "minecraft:armor_stand");
        humanoid.creature.kind = CreatureKind::Humanoid;
        humanoid.creature.skin = SkinConfig {
            preset: "steve".into(),
            slim: false,
            pixels: project::preset_skin("steve").expect("皮肤"),
        };
        humanoid.creature.spawn = Some(ground);
        doc.meta.entries.push(humanoid);
        let mobs = [
            ("猪", "minecraft:pig"),
            ("牛", "minecraft:cow"),
            ("羊", "minecraft:sheep"),
            ("鸡", "minecraft:chicken"),
            ("村民", "minecraft:villager"),
            ("僵尸", "minecraft:zombie"),
            ("骷髅", "minecraft:skeleton"),
            ("蜘蛛", "minecraft:spider"),
            ("苦力怕", "minecraft:creeper"),
            ("末影人", "minecraft:enderman"),
            ("狼", "minecraft:wolf"),
            ("猫", "minecraft:cat"),
            ("马", "minecraft:horse"),
            ("兔", "minecraft:rabbit"),
            ("狐狸", "minecraft:fox"),
            ("山羊", "minecraft:goat"),
            ("熊猫", "minecraft:panda"),
            ("北极熊", "minecraft:polar_bear"),
            ("海豚", "minecraft:dolphin"),
            ("鱿鱼", "minecraft:squid"),
            ("蝙蝠", "minecraft:bat"),
            ("蜜蜂", "minecraft:bee"),
            ("铁傀儡", "minecraft:iron_golem"),
            ("雪傀儡", "minecraft:snow_golem"),
        ];
        for (index, (name, model)) in mobs.iter().enumerate() {
            let col = (index % 6) as i32;
            let row = (index / 6) as i32;
            let mut entry = Entry::new(Kind::Creature, *name, *model);
            entry.creature.kind = CreatureKind::Animal;
            entry.creature.model = (*model).into();
            entry.creature.look_at_player = true;
            entry.creature.spawn = Some([
                ground[0] + (col - 3) * 2,
                ground[1],
                ground[2] + (row - 1) * 2,
            ]);
            doc.meta.entries.push(entry);
        }
        // 一个剧情内容示例。
        let mut story = project::StoryNode {
            name: "开场".into(),
            actor: Some(doc.meta.entries[0].id),
            position: [60., 80.],
            ..project::StoryNode::default()
        };
        story.fields.push(project::StoryField {
            text: "欢迎来到这个世界。".into(),
            color: "gold".into(),
            bold: true,
            spacing: 10.,
            ..project::StoryField::default()
        });
        story.fields.push(project::StoryField {
            text: "我是这里的向导。".into(),
            ..project::StoryField::default()
        });
        let mut option = project::StoryField {
            kind: project::FieldKind::Option,
            text: "接受任务".into(),
            ..project::StoryField::default()
        };
        option.option_commands.push("say accepted".into());
        option.children.push(project::StoryField {
            text: "去收集三个面包。".into(),
            ..project::StoryField::default()
        });
        story.fields.push(option);
        let mut leave = project::StoryField {
            kind: project::FieldKind::Option,
            text: "再想想".into(),
            ..project::StoryField::default()
        };
        leave.children.push(project::StoryField {
            text: "好的，需要时再来找我。".into(),
            ..project::StoryField::default()
        });
        story.fields.push(leave);
        story.goal = Some(project::StoryGoal {
            kind: project::GoalKind::Item,
            target: "minecraft:bread".into(),
            count: 3,
            message: "面包收集完成".into(),
        });
        doc.meta.stories.push(story);
        // 门测试：两格高的橡木门。
        let door = [ground[0] + 7, ground[1], ground[2]];
        doc.world.set(
            door,
            "minecraft:oak_door[half=lower,facing=north,hinge=left,open=false]",
        );
        doc.world.set(
            [door[0], door[1] + 1, door[2]],
            "minecraft:oak_door[half=upper,facing=north,hinge=left,open=false]",
        );
        store.save(&mut doc, &Cover::Keep).expect("保存");
        println!("PROJECT_ID={}", meta.id);
    }

    /// 在无窗口的 egui 上下文里把每个面板都画一遍，确保没有布局 panic。
    #[test]
    fn every_panel_renders_headless() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "界面测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let mut doc = store.open(meta).expect("打开项目");

        let mut block = Entry::new(Kind::Block, "按钮", "minecraft:oak_button");
        block.block.state.insert("powered".into(), "false".into());
        let block_id = block.id;
        let mut dialogue = Entry::new(Kind::Dialogue, "对话", "");
        dialogue.dialogue.speaker = "向导".into();
        dialogue.dialogue.lines = vec![DialogueLine {
            annotations: Vec::new(),
            text: "&a你好".into(),
            options: vec![DialogueOption {
                label: "继续".into(),
                next: None,
                actions: vec![Action::message()],
            }],
        }];
        let dialogue_id = dialogue.id;
        let mut humanoid = Entry::new(Kind::Creature, "向导", "minecraft:armor_stand");
        humanoid.creature.kind = CreatureKind::Humanoid;
        humanoid.creature.skin = SkinConfig {
            preset: "steve".into(),
            slim: false,
            pixels: project::preset_skin("steve").unwrap(),
        };
        humanoid.creature.spawn = Some([0, 65, 0]);
        humanoid.creature.dialogue = Some(dialogue_id);
        let mut region = Entry::new(Kind::Region, "区域", "");
        region.region = RegionConfig::default();
        let mut text = Entry::new(Kind::Text, "数据", "");
        text.identifier = "functions/x.mcfunction".into();
        let mut script = Entry::new(Kind::Script, "脚本", "");
        script.script = "say hi".into();
        let mut animation = Entry::new(Kind::Animation, "动画", "");
        animation.animation.actors.push(humanoid.id);

        let humanoid_id = humanoid.id;
        doc.meta
            .entries
            .extend([block, dialogue, humanoid, region, text, script, animation]);
        // 剧情内容：文字 + 选项 + 子内容 + 后续任务，覆盖新编辑器的绘制分支。
        let mut story = project::StoryNode {
            name: "开场".into(),
            actor: Some(humanoid_id),
            ..project::StoryNode::default()
        };
        story.fields.push(project::StoryField {
            text: "欢迎来到这个世界".into(),
            color: "gold".into(),
            bold: true,
            spacing: 10.,
            ..project::StoryField::default()
        });
        let mut option = project::StoryField {
            kind: project::FieldKind::Option,
            text: "接受任务".into(),
            ..project::StoryField::default()
        };
        option.children.push(project::StoryField {
            text: "去收集三个面包".into(),
            ..project::StoryField::default()
        });
        option.out = Some(story.id);
        story.fields.push(option);
        story.goal = Some(project::StoryGoal {
            kind: project::GoalKind::Item,
            target: "minecraft:bread".into(),
            count: 3,
            message: "面包收集完成".into(),
        });
        doc.meta.stories.push(story);
        doc.meta.bindings.push(BlockBinding {
            id: Uuid::new_v4(),
            position: [0, 65, 0],
            block: "minecraft:oak_button[powered=false]".into(),
            preset: Some(block_id),
            script: String::new(),
            events: [
                BlockEventKind::Click,
                BlockEventKind::Press,
                BlockEventKind::Release,
                BlockEventKind::Break,
            ]
            .iter()
            .map(|kind| BlockEvent {
                kind: *kind,
                actions: vec![Action::message()],
                script: String::new(),
            })
            .collect(),
        });
        doc.meta.normalize();

        let ctx = egui::Context::default();
        style(&ctx);
        let atlas = Arc::new(Atlas::fallback());
        let texture = atlas.ui_image(&ctx);
        let entities = crate::terrain::EntityAtlas::empty();
        let entities_image = entities.ui_image(&ctx);
        let mut editor = Editor::new(doc);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1400., 900.))),
            ..Default::default()
        };

        for index in 0..editor.doc.meta.entries.len() {
            editor.selection = Some(editor.doc.meta.entries[index].id);
            editor.binding_selection = None;
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        inspector(
                            ui,
                            &mut editor,
                            &atlas,
                            &texture,
                            &entities,
                            &entities_image,
                        );
                    });
                });
            });
        }

        // 方块事件面板
        let position = [0, 65, 0];
        editor.selection = None;
        editor.binding_selection = Some(position);
        let _ = ctx.run(input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    inspector(
                        ui,
                        &mut editor,
                        &atlas,
                        &texture,
                        &entities,
                        &entities_image,
                    );
                });
            });
        });

        // 文件树（含重命名与新建文件夹输入栏）
        let mut tree = TreeState::default();
        let mut selection = editor.doc.meta.entries.first().map(|entry| entry.id);
        let _ = ctx.run(input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                file_tree(ui, &mut editor.doc.meta, &mut tree, &mut selection);
            });
        });
        tree.rename = selection.map(|id| file_tree::Edit::File(id, "改个名字".into()));
        tree.new_folder = Some("新文件夹".into());
        let _ = ctx.run(input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                file_tree(ui, &mut editor.doc.meta, &mut tree, &mut selection);
            });
        });

        // 剧情编辑器画布
        let node = editor.doc.meta.stories.first_mut().unwrap();
        let focused_node = node.id;
        let creature = node.actor.unwrap();
        node.position = [1720., 940.];
        let mut story = StoryState::default();
        story.search = "筛选其他内容".into();
        story.focus_creature(&editor.doc.meta, creature);
        assert_eq!(story.selected, Some(focused_node));
        assert!(story.search.is_empty());
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui_with_layout(vec2(1080., 700.), Layout::top_down(Align::Min), |ui| {
                    story_editor(ui, &mut editor.doc.meta, &mut story);
                });
            });
        });
        assert!(story.canvas_offset.x < -1400.);
        assert!(story.canvas_offset.y < -500.);
        assert_eq!(editor.doc.meta.stories[0].position, [1720., 940.]);
        let unbound = Entry::new(Kind::Creature, "新 NPC", "minecraft:villager");
        story.focus_creature(&editor.doc.meta, unbound.id);
        assert_eq!(story.actor_without_node, Some(unbound.id));
        assert_eq!(story.selected, None);
    }

    /// 项目窗口（工具栏、侧栏、抽屉、状态栏、对话框）整体渲染一遍。
    #[test]
    fn project_window_renders_headless() {
        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let meta = store
            .create(
                Details {
                    name: "窗口测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        let doc = store.open(meta).expect("打开项目");
        let ctx = egui::Context::default();
        style(&ctx);
        let atlas = Arc::new(Atlas::fallback());
        let atlas_image = atlas.ui_image(&ctx);
        let mut app = App {
            store,
            projects: Vec::new(),
            covers: HashMap::new(),
            tabs: vec![Editor::new(doc)],
            dialog: None,
            pending_close: None,
            last_active: None,
            atlas,
            atlas_image,
            entities: Arc::new(crate::terrain::EntityAtlas::empty()),
            entities_image: ctx.load_texture(
                "empty entity atlas",
                egui::ColorImage::new([1, 1], Color32::TRANSPARENT),
                egui::TextureOptions::NEAREST,
            ),
            settings: settings::Preferences::default(),
            client_jar: None,
            jar_rx: None,
            client_download: None,
            client_error: None,
            settings_error: None,
            next_autosave: std::time::Instant::now() + settings::AUTOSAVE_INTERVAL,
            play_rx: None,
            play_client_download: None,
            query: String::new(),
            status: ("就绪".into(), false),
            may_quit: false,
            wgpu: None,
        };
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1280., 840.))),
            ..Default::default()
        };
        // 仪表盘（含首页插画、封面占位和主按钮）画一遍。
        app.projects = app.store.list().expect("项目列表");
        let _ = ctx.run(input.clone(), |ctx| {
            app.root_title_bar(ctx);
            app.footer(ctx);
            egui::CentralPanel::default().show(ctx, |ui| app.dashboard(ctx, ui));
        });
        for page in [settings::Page::About, settings::Page::Editor] {
            app.dialog = Some(GlobalDialog::Settings(page));
            for _ in 0..3 {
                let _ = ctx.run(input.clone(), |ctx| app.show_global_dialog(ctx));
            }
            assert!(matches!(app.dialog, Some(GlobalDialog::Settings(_))));
            let bounds = ctx
                .memory(|memory| memory.area_rect(egui::Id::new("application settings")))
                .expect("设置弹窗在主视口里");
            assert!((495. ..=650.).contains(&bounds.width()), "{bounds:?}");
            assert!((325. ..=470.).contains(&bounds.height()), "{bounds:?}");
            assert!(
                bounds.center().distance(pos2(640., 420.)) < 4.,
                "{bounds:?}"
            );
        }
        app.dialog = None;
        let _ = ctx.run(input.clone(), |ctx| {
            let download = settings::download_dialog(
                ctx,
                terrain::client::DownloadProgress {
                    source: "BMCLAPI",
                    received: 10_000_000,
                    total: 23_476_620,
                },
            );
            assert!((400. ..=600.).contains(&download.width()), "{download:?}");
        });
        app.tabs[0].doc.dirty = true;
        app.next_autosave = std::time::Instant::now();
        let _ = ctx.run(input.clone(), |ctx| app.autosave(ctx));
        assert!(!app.tabs[0].dirty());
        assert_eq!(app.tabs[0].status.0, "地图已自动保存");

        // 和运行时一样：项目界面画在一个独立的视口里。
        fn frame(ctx: &Context, app: &mut App) {
            let viewport = viewport_of(app.tabs[0].doc.meta.id);
            let builder = egui::ViewportBuilder::default()
                .with_title("窗口测试")
                .with_inner_size([1180., 820.]);
            let _ = ctx.show_viewport_immediate(viewport, builder, |ctx, _class| {
                app.project_window(ctx, 0);
            });
        }
        let _ = ctx.run(input.clone(), |ctx| frame(ctx, &mut app));

        app.tabs[0].dialog = Some(ProjectDialog::Story);
        let _ = ctx.run(input.clone(), |ctx| frame(ctx, &mut app));

        app.tabs[0].dialog = Some(ProjectDialog::Creature(CreatureForm::default()));
        let _ = ctx.run(input.clone(), |ctx| frame(ctx, &mut app));

        app.tabs[0].dialog = Some(ProjectDialog::Close);
        let _ = ctx.run(input, |ctx| frame(ctx, &mut app));
    }
}
