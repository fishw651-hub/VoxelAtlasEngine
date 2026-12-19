//! 视口右侧的「方块 / 生物」抽屉。
//!
//! 一个面板同时管两件事：挑画笔用的方块，和挑剧情 NPC 用的生物。上面是页签、搜索和分类，
//! 下面是三列卡片。点卡片只返回 [`Pick`]，真正放到地图上由调用方完成，所以这里不需要
//! 借用 [`Editor`] 的可变部分，也不会有 `unwrap`。

use super::*;
use crate::project::{plain, CreatureKind, CreatureRole, Entry, Kind, Meta};
use crate::terrain::Atlas;

/// 展开时的抽屉宽度。
const OPEN: f32 = 300.;
/// 收起时只剩一条贴着操作栏的窄把手。
const CLOSED: f32 = 18.;
/// 卡片尺寸与列数。
const CARD_W: f32 = 88.;
const CARD_H: f32 = 91.;
const COLS: usize = 3;
const GAP_X: f32 = 6.;
const GAP_Y: f32 = 6.;
/// 收起按钮的宽度。
const SHRINK: f32 = 24.;
/// 底部提示行占掉的高度。
const HINT: f32 = 15.;

/// 方块分类：真去筛方块；生物页签借用其中三档表示友好 / 中立 / 敌对，
/// 因为抽屉状态只需要一个筛选字段。
const BLOCK_CHIPS: [(&str, Category); 6] = [
    ("全部", Category::All),
    ("建筑", Category::Building),
    ("自然", Category::Nature),
    ("装饰", Category::Decoration),
    ("红石", Category::Redstone),
    ("项目", Category::Project),
];

/// 生物页签的筛选条；友好 / 中立 / 敌对分别复用建筑 / 自然 / 装饰三档。
const CREATURE_CHIPS: [(&str, Category); 5] = [
    ("全部", Category::All),
    ("项目", Category::Project),
    ("友好", Category::Building),
    ("中立", Category::Nature),
    ("敌对", Category::Decoration),
];

/// 原版生物参考表：中文名 + 实体 ID。
const MOBS: [(&str, &str); 24] = [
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
    ("兔子", "minecraft:rabbit"),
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

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum PaletteTab {
    #[default]
    Blocks,
    Creatures,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Category {
    #[default]
    All,
    Building,
    Nature,
    Decoration,
    Redstone,
    Project,
}

#[derive(Clone)]
pub(super) struct DrawerState {
    pub open: bool,
    pub tab: PaletteTab,
    pub search: String,
    pub category: Category,
}

impl Default for DrawerState {
    fn default() -> Self {
        // 打开项目时就把抽屉展开，选方块 / 生物是编辑地图的主要入口。
        Self {
            open: true,
            tab: PaletteTab::Blocks,
            search: String::new(),
            category: Category::All,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Block {
        state: String,
        project: Option<Uuid>,
    },
    ItemFrame,
    Painting,
    Creature(Uuid),
    Humanoid(&'static str),
    /// 点原版生物：选中（必要时新建）对应的项目生物。
    VanillaCreature {
        model: String,
        name: String,
    },
}

/// 在地图编辑视口右侧画一个可收缩的「方块 / 生物」抽屉。
/// `rect` 是视口矩形；返回用户点选的条目。
pub(super) fn drawer(
    ui: &mut Ui,
    rect: Rect,
    state: &mut DrawerState,
    atlas: &Atlas,
    entities: &crate::terrain::EntityAtlas,
    meta: &Meta,
) -> Option<Pick> {
    if !state.open {
        return closed_handle(ui, rect, state);
    }
    // 抽屉贴在右侧操作栏的左边缘；视口很窄时自动收窄。
    let width = OPEN.min((rect.width() - 24.).max(200.));
    let height = (rect.height() - 20.)
        .clamp(240., 640.)
        .min((rect.height() - 2.).max(120.));
    let inner_width = (width - 16.).max(48.);
    let inner_height = (height - 16.).max(64.);
    let left = rect.right() - width;
    let selection_id = ui.id().with("palette selection");
    let mut pick = None;
    egui::Area::new(ui.id().with("palette drawer"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(left, rect.top() + 8.))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(9)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(inner_width);
                    ui.set_max_height(inner_height);
                    ui.set_min_height(inner_height);
                    pick = body(ui, state, atlas, entities, meta, selection_id);
                });
        });
    pick
}

/// 收起状态：贴着操作栏的一条窄把手，只有箭头，不显示文字。
fn closed_handle(ui: &mut Ui, rect: Rect, state: &mut DrawerState) -> Option<Pick> {
    let tab = Rect::from_min_size(
        pos2(rect.right() - CLOSED, rect.top() + 40.),
        vec2(CLOSED, 96.),
    );
    let response = ui
        .interact(tab, ui.id().with("palette handle"), egui::Sense::click())
        .on_hover_text("展开方块 / 生物抽屉")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let paint = ui.painter();
    paint.rect(
        tab,
        egui::CornerRadius {
            nw: 7,
            sw: 7,
            ne: 0,
            se: 0,
        },
        if hovered { CONTROL_HOVER } else { CONTROL },
        Stroke::new(1_f32, LINE),
        StrokeKind::Inside,
    );
    let center = tab.center();
    paint.add(egui::Shape::convex_polygon(
        vec![
            pos2(center.x + 2.5, center.y - 5.),
            pos2(center.x + 2.5, center.y + 5.),
            pos2(center.x - 2.5, center.y),
        ],
        if hovered { TEXT } else { MUTED },
        Stroke::NONE,
    ));
    if response.clicked() {
        state.open = true;
    }
    None
}

/// 抽屉展开后的内容：页签、搜索、分类、卡片列表、底部提示。
fn body(
    ui: &mut Ui,
    state: &mut DrawerState,
    atlas: &Atlas,
    entities: &crate::terrain::EntityAtlas,
    meta: &Meta,
    selection_id: egui::Id,
) -> Option<Pick> {
    header(ui, state);
    ui.add_space(6.);
    ui.add(
        egui::TextEdit::singleline(&mut state.search)
            .frame(true)
            .background_color(INSET)
            .text_color(TEXT)
            .margin(Margin::symmetric(7, 4))
            .hint_text(if state.tab == PaletteTab::Blocks {
                "搜索方块中文名"
            } else {
                "搜索名称或 ID"
            })
            .desired_width(f32::INFINITY),
    );
    ui.add_space(6.);
    chips(ui, state);
    ui.add_space(4.);

    let list_height = (ui.available_height() - HINT).max(80.);
    let selected = read_selection(ui.ctx(), selection_id);
    let cards = match state.tab {
        PaletteTab::Blocks => block_cards(atlas, meta, state),
        PaletteTab::Creatures => creature_cards(meta, state),
    };
    let mut pick = None;
    if cards.is_empty() {
        empty(ui);
    } else if let Some(index) = grid(
        ui,
        &cards,
        selected.as_deref(),
        atlas,
        entities,
        list_height,
    ) {
        let card = &cards[index];
        if let Some(value) = card.pick.clone() {
            write_selection(ui.ctx(), selection_id, card.key.clone());
            pick = Some(value);
        }
    }
    let rest = ui.available_height() - HINT;
    if rest > 0. {
        ui.add_space(rest);
    }
    ui.label(
        RichText::new("点卡片选择 · 点原版生物会新建项目生物 · 左键点地图放置")
            .size(10.)
            .color(MUTED),
    );
    pick
}

fn header(ui: &mut Ui, state: &mut DrawerState) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let room = (ui.available_width() - SHRINK - 4.).max(48.);
        let width = (room / 2.).max(40.);
        if segment(ui, "方块", state.tab == PaletteTab::Blocks, width).clicked() {
            switch(state, PaletteTab::Blocks);
        }
        if segment(ui, "生物", state.tab == PaletteTab::Creatures, width).clicked() {
            switch(state, PaletteTab::Creatures);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if segment(ui, "›", false, SHRINK)
                .on_hover_text("收起抽屉")
                .clicked()
            {
                state.open = false;
            }
        });
    });
}

/// 换页签时把筛选退回「全部」，免得红石的分类带进生物列表。
fn switch(state: &mut DrawerState, tab: PaletteTab) {
    if state.tab != tab {
        state.tab = tab;
        state.category = Category::All;
    }
}

fn segment(ui: &mut Ui, text: &str, active: bool, width: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(20.), 24.), egui::Sense::click());
    let fill = if active {
        SELECTED
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        CONTROL
    };
    let stroke = Stroke::new(1_f32, if active { GREEN } else { LINE });
    let paint = ui.painter_at(rect);
    paint.rect(rect, 6., fill, stroke, StrokeKind::Inside);
    paint.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.5),
        if active { GREEN } else { MUTED },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn chips(ui: &mut Ui, state: &mut DrawerState) {
    let list: &[(&str, Category)] = match state.tab {
        PaletteTab::Blocks => &BLOCK_CHIPS,
        PaletteTab::Creatures => &CREATURE_CHIPS,
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4., 4.);
        for (label, category) in list.iter().copied() {
            if chip(ui, label, state.category == category).clicked() {
                state.category = category;
            }
        }
    });
}

fn chip(ui: &mut Ui, text: &str, active: bool) -> egui::Response {
    let width = text_width(ui.painter(), text, 10.5) + 16.;
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(30.), 20.), egui::Sense::click());
    let fill = if active {
        SELECTED
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        INSET
    };
    let stroke = Stroke::new(1_f32, if active { GREEN } else { LINE });
    let paint = ui.painter_at(rect);
    paint.rect(rect, 10., fill, stroke, StrokeKind::Inside);
    paint.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(10.5),
        if active { GREEN } else { MUTED },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 一张卡片要画的东西。`pick` 为空表示只能看不能点（原版生物）。
struct Card<'a> {
    /// 卡片唯一键，用来记住上次点选、画选中态。
    key: String,
    label: String,
    model: CardModel<'a>,
    badge: Option<&'static str>,
    pick: Option<Pick>,
    hint: String,
}

enum CardModel<'a> {
    Block(String),
    ProjectBlock(&'a Entry),
    ItemFrame,
    Painting,
    Animal(&'a str),
    Humanoid(&'a Entry),
    Preset(&'static str),
}

fn block_cards<'a>(atlas: &Atlas, meta: &'a Meta, state: &DrawerState) -> Vec<Card<'a>> {
    let query = state.search.trim().to_lowercase();
    let mut cards = Vec::new();
    for entry in meta
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Block)
    {
        let name = plain(&entry.name);
        let block_state = entry.block_state();
        if !query.is_empty()
            && !name.to_lowercase().contains(&query)
            && !block_state.to_lowercase().contains(&query)
            && !atlas
                .block_name(&entry.identifier)
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        if !block_matches(state.category, &block_state, true) {
            continue;
        }
        cards.push(block_entry_card(entry));
    }
    if matches!(state.category, Category::All | Category::Decoration)
        && ("物品展示框".contains(&query) || "minecraft:item_frame".contains(&query))
    {
        cards.push(Card {
            key: "block:item_frame".into(),
            label: "物品展示框".into(),
            model: CardModel::ItemFrame,
            badge: None,
            pick: Some(Pick::ItemFrame),
            hint: "物品展示框\n选中后点击方块表面放置".into(),
        });
    }
    for id in atlas.matching_blocks(state.search.trim()) {
        if !block_matches(state.category, &id, false) {
            continue;
        }
        let block = format!("minecraft:{id}");
        let block_state = crate::minecraft::default_block_state(&block);
        let name = atlas.block_name(&block);
        cards.push(Card {
            key: format!("block:{block_state}"),
            label: name.clone(),
            model: CardModel::Block(block_state.clone()),
            badge: None,
            pick: Some(Pick::Block {
                state: block_state,
                project: None,
            }),
            hint: format!("{name}\n{block}"),
        });
    }
    if matches!(
        state.category,
        Category::All | Category::Building | Category::Decoration
    ) && ("画作原版画".contains(&query) || "minecraft:painting".contains(&query))
    {
        cards.insert(
            0,
            Card {
                key: "block:painting".into(),
                label: "画作".into(),
                model: CardModel::Painting,
                badge: None,
                pick: Some(Pick::Painting),
                hint: "点击墙面放置画作".into(),
            },
        );
    }
    cards
}

/// 项目方块图标使用承载方块的实际状态。
fn block_entry_card(entry: &Entry) -> Card<'_> {
    let name = plain(&entry.name);
    let block_state = entry.block_state();
    Card {
        key: format!("block:{block_state}"),
        label: name.clone(),
        model: CardModel::ProjectBlock(entry),
        badge: Some("项目"),
        pick: Some(Pick::Block {
            state: block_state.clone(),
            project: Some(entry.id),
        }),
        hint: format!("{name}\n{block_state}\n项目方块"),
    }
}

fn creature_cards<'a>(meta: &'a Meta, state: &DrawerState) -> Vec<Card<'a>> {
    let query = state.search.trim().to_lowercase();
    let role = creature_role(state.category);
    let mut cards = Vec::new();
    for entry in meta
        .entries
        .iter()
        .filter(|entry| entry.kind == Kind::Creature)
    {
        let name = plain(&entry.name);
        if !query.is_empty()
            && !name.to_lowercase().contains(&query)
            && !entry.identifier.to_lowercase().contains(&query)
        {
            continue;
        }
        if role.is_some_and(|role| entry.creature.role != role) {
            continue;
        }
        cards.push(creature_entry_card(entry));
    }
    if state.category == Category::Project {
        return cards;
    }
    if role.is_none_or(|role| role == CreatureRole::Friendly) {
        for (preset, label, alias) in [("steve", "Steve", "史蒂夫"), ("alex", "Alex", "亚历克斯")]
        {
            if !preset.contains(&query) && !alias.contains(&query) && !"人形生物".contains(&query)
            {
                continue;
            }
            cards.push(Card {
                key: format!("humanoid:{preset}"),
                label: label.into(),
                model: CardModel::Preset(preset),
                badge: Some("人形生物"),
                pick: Some(Pick::Humanoid(preset)),
                hint: format!("{label} · {alias}\n点击地图放置"),
            });
        }
    }
    for (name, id) in MOBS {
        if role.is_some_and(|role| mob_role(id) != role) {
            continue;
        }
        if !query.is_empty() && !name.contains(&query) && !id.contains(&query) {
            continue;
        }
        cards.push(Card {
            key: format!("mob:{id}"),
            label: name.to_owned(),
            model: CardModel::Animal(id),
            badge: Some(mob_role(id).label()),
            pick: Some(Pick::VanillaCreature {
                model: id.to_owned(),
                name: name.to_owned(),
            }),
            hint: format!("{name}\n{id}\n点一下选中，第一次放到地图上时才新建项目生物"),
        });
    }
    cards
}

fn creature_entry_card(entry: &Entry) -> Card<'_> {
    let name = plain(&entry.name);
    let kind = entry.creature.kind.label();
    let model = match entry.creature.kind {
        CreatureKind::Humanoid => CardModel::Humanoid(entry),
        CreatureKind::Animal if entry.creature.model.is_empty() => {
            CardModel::Animal(&entry.identifier)
        }
        CreatureKind::Animal => CardModel::Animal(&entry.creature.model),
    };
    Card {
        key: format!("creature:{}", entry.id),
        label: name.clone(),
        model,
        badge: Some(kind),
        pick: Some(Pick::Creature(entry.id)),
        hint: format!("{name}\n{}\n{kind}", entry.identifier),
    }
}

/// 画卡片网格，返回被点中的下标。
fn grid(
    ui: &mut Ui,
    cards: &[Card<'_>],
    selected: Option<&str>,
    atlas: &Atlas,
    entities: &crate::terrain::EntityAtlas,
    height: f32,
) -> Option<usize> {
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt(ui.id().with("palette drawer list"))
        .auto_shrink([false, false])
        .max_height(height.max(64.))
        .show(ui, |ui| {
            let cols =
                (((ui.available_width() + GAP_X) / (CARD_W + GAP_X)) as usize).clamp(1, COLS);
            egui::Grid::new(ui.id().with("palette drawer grid"))
                .num_columns(cols)
                .spacing([GAP_X, GAP_Y])
                .show(ui, |ui| {
                    for (index, card) in cards.iter().enumerate() {
                        if card_cell(
                            ui,
                            card,
                            selected == Some(card.key.as_str()),
                            atlas,
                            entities,
                        )
                        .clicked()
                        {
                            clicked = Some(index);
                        }
                        if index % cols == cols - 1 {
                            ui.end_row();
                        }
                    }
                });
        });
    clicked
}

fn card_cell(
    ui: &mut Ui,
    card: &Card<'_>,
    selected: bool,
    atlas: &Atlas,
    entities: &crate::terrain::EntityAtlas,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(CARD_W, CARD_H), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let fill = if selected {
        SELECTED
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        INSET
    };
    let stroke = Stroke::new(1_f32, if selected { GREEN } else { LINE });
    let paint = ui.painter_at(rect);
    paint.rect(rect, 7., fill, stroke, StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + 32.), vec2(62., 62.));
    let ctx = ui.ctx();
    let model = match &card.model {
        CardModel::Block(state) => Some(atlas.block_thumbnail(ctx, state)),
        CardModel::ProjectBlock(entry) => {
            Some(super::block_preview::project_thumbnail(ctx, atlas, entry))
        }
        CardModel::ItemFrame => Some(atlas.frame_thumbnail(ctx)),
        CardModel::Painting => atlas.painting_image(ctx, "kebab"),
        CardModel::Animal(id) => entities.model_thumbnail(ctx, id),
        CardModel::Humanoid(entry) => super::block_preview::humanoid(ctx, entry),
        CardModel::Preset(preset) => super::block_preview::preset(ctx, preset),
    };
    if let Some(texture) = model {
        let bounds = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        paint.image(texture.id(), icon, bounds, Color32::WHITE);
    } else {
        paint.text(
            icon.center(),
            Align2::CENTER_CENTER,
            "◇",
            FontId::proportional(16.),
            MUTED,
        );
    }
    let label_width = rect.width() - 12.;
    paint.text(
        pos2(rect.center().x, rect.bottom() - 19.),
        Align2::CENTER_CENTER,
        elide(&paint, &card.label, 11.5, label_width),
        FontId::proportional(11.5),
        if selected { GREEN } else { TEXT },
    );
    let footer_y = rect.bottom() - 9.;
    if let Some(badge) = card.badge {
        paint.text(
            pos2(rect.center().x, footer_y + 2.),
            Align2::CENTER_CENTER,
            badge,
            FontId::proportional(9.),
            MUTED,
        );
    }
    let response = if card.pick.is_some() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(card.hint.clone())
}

fn empty(ui: &mut Ui) {
    let _ = Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(7.)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.label(
                RichText::new("没有匹配的方块 / 生物")
                    .size(11.)
                    .color(MUTED),
            );
        });
}

/// 记住上一次点选的卡片，用来画选中态（不进项目数据，也不用改公开结构）。
fn read_selection(ctx: &egui::Context, id: egui::Id) -> Option<String> {
    ctx.data(|data| data.get_temp::<Option<String>>(id))
        .flatten()
}

fn write_selection(ctx: &egui::Context, id: egui::Id, key: String) {
    ctx.data_mut(|data| data.insert_temp(id, Some(key)));
}

/// 分类只影响筛选，`All` 只作为筛选值出现，函数本身一定返回一个具体分类。
fn category_of(id: &str) -> Category {
    let base = id.split('[').next().unwrap_or(id).to_lowercase();
    let name = base.strip_prefix("minecraft:").unwrap_or(&base);
    // 关键词表：可交互的红石方块优先，免得 stone_button 掉进建筑分类。
    const REDSTONE: [&str; 19] = [
        "button",
        "pressure_plate",
        "lever",
        "piston",
        "observer",
        "repeater",
        "comparator",
        "redstone",
        "rail",
        "dispenser",
        "dropper",
        "hopper",
        "door",
        "trapdoor",
        "fence_gate",
        "target",
        "daylight_detector",
        "note_block",
        "tripwire",
    ];
    const DECORATION: [&str; 13] = [
        "glass",
        "wool",
        "carpet",
        "banner",
        "torch",
        "lantern",
        "flower_pot",
        "painting",
        "item_frame",
        "sign",
        "head",
        "skull",
        "candle",
    ];
    const BUILDING: [&str; 12] = [
        "planks",
        "log",
        "stairs",
        "slab",
        "wall",
        "brick",
        "stone",
        "concrete",
        "terracotta",
        "sandstone",
        "quartz",
        "cobblestone",
    ];
    const NATURE: [&str; 16] = [
        "grass", "dirt", "sand", "gravel", "leaves", "wood", "flower", "mushroom", "cactus",
        "vine", "water", "lava", "ice", "snow", "clay", "seaweed",
    ];
    let hit = |keys: &[&str]| keys.iter().any(|key| name.contains(key));
    if hit(&REDSTONE) {
        Category::Redstone
    } else if hit(&DECORATION) {
        Category::Decoration
    } else if hit(&BUILDING) {
        Category::Building
    } else if hit(&NATURE) {
        Category::Nature
    } else {
        Category::Decoration
    }
}

/// 项目方块永远先出现；`Project` 只看项目，其它分类按 ID 猜。
fn block_matches(category: Category, identifier: &str, project: bool) -> bool {
    match category {
        Category::All => true,
        Category::Project => project,
        category => category_of(identifier) == category,
    }
}

/// 生物筛选条的三档复用建筑 / 自然 / 装饰。
fn creature_role(category: Category) -> Option<CreatureRole> {
    match category {
        Category::Building => Some(CreatureRole::Friendly),
        Category::Nature => Some(CreatureRole::Neutral),
        Category::Decoration => Some(CreatureRole::Hostile),
        _ => None,
    }
}

fn mob_role(id: &str) -> CreatureRole {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    match id {
        "zombie" | "skeleton" | "spider" | "creeper" | "enderman" => CreatureRole::Hostile,
        "wolf" | "bee" | "polar_bear" | "goat" => CreatureRole::Neutral,
        _ => CreatureRole::Friendly,
    }
}

fn text_width(paint: &egui::Painter, text: &str, size: f32) -> f32 {
    paint
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), MUTED)
        .size()
        .x
}

/// 超出宽度就截成省略号，避免压到卡片右边的边距。
fn elide(paint: &egui::Painter, text: &str, size: f32, max: f32) -> String {
    if max <= 8. {
        return String::new();
    }
    let font = FontId::proportional(size);
    let width = |text: &str| {
        paint
            .layout_no_wrap(text.to_owned(), font.clone(), MUTED)
            .size()
            .x
    };
    if width(text) <= max {
        return text.to_owned();
    }
    let mut output = String::new();
    for character in text.chars() {
        output.push(character);
        if width(&format!("{output}…")) > max {
            output.pop();
            break;
        }
    }
    output.push('…');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_heuristics_follow_id_substrings() {
        assert!(category_of("minecraft:oak_planks") == Category::Building);
        assert!(category_of("minecraft:stone_bricks") == Category::Building);
        assert!(category_of("minecraft:grass_block") == Category::Nature);
        assert!(category_of("minecraft:white_wool") == Category::Decoration);
        assert!(category_of("minecraft:stone_button[powered=false]") == Category::Redstone);
        assert!(category_of("minecraft:armor_stand") == Category::Decoration);
    }

    #[test]
    fn project_filter_only_keeps_project_entries() {
        assert!(block_matches(Category::All, "minecraft:stone", false));
        assert!(block_matches(Category::Project, "minecraft:stone", true));
        assert!(!block_matches(Category::Project, "minecraft:stone", false));
        assert!(!block_matches(
            Category::Nature,
            "minecraft:stone_bricks",
            true
        ));
    }

    #[test]
    fn creature_roles_reuse_three_slots() {
        assert!(creature_role(Category::Building) == Some(CreatureRole::Friendly));
        assert!(creature_role(Category::All).is_none());
        assert!(mob_role("minecraft:creeper") == CreatureRole::Hostile);
        assert!(mob_role("minecraft:pig") == CreatureRole::Friendly);
        assert_eq!(MOBS.len(), 24);
    }

    /// 在无窗口的 egui 上下文里把抽屉画一遍，确保各种筛选 / 搜索 / 收起状态都不 panic。
    #[test]
    fn drawer_renders_headless() {
        use crate::project::{Cover, Details, Store};

        let dir = tempfile::tempdir().expect("临时目录");
        let store = Store::new(dir.path().to_path_buf()).expect("项目目录");
        let mut meta = store
            .create(
                Details {
                    name: "抽屉测试".into(),
                    ..Details::default()
                },
                &Cover::Keep,
            )
            .expect("创建项目");
        meta.entries
            .push(Entry::new(Kind::Block, "测试按钮", "minecraft:oak_button"));
        // 人形模型缩略图使用项目皮肤。
        let mut guide = Entry::new(Kind::Creature, "测试向导", "minecraft:armor_stand");
        guide.creature.kind = CreatureKind::Humanoid;
        guide.creature.skin = crate::project::SkinConfig {
            preset: "steve".into(),
            slim: false,
            pixels: crate::project::preset_skin("steve").expect("预设皮肤"),
        };
        meta.entries.push(guide);

        let atlas = Atlas::fallback();
        let ctx = egui::Context::default();
        let entities = crate::terrain::EntityAtlas::empty();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1400., 900.))),
            ..Default::default()
        };
        // 一个偏小的视口，顺便验证收窄时的宽度夹紧。
        let rect = Rect::from_min_size(pos2(320., 60.), vec2(220., 240.));
        let categories = [
            Category::All,
            Category::Project,
            Category::Building,
            Category::Nature,
            Category::Decoration,
            Category::Redstone,
        ];
        for open in [true, false] {
            for tab in [PaletteTab::Blocks, PaletteTab::Creatures] {
                for category in categories {
                    let mut state = DrawerState {
                        open,
                        tab,
                        search: String::new(),
                        category,
                    };
                    let _ = ctx.run(input.clone(), |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            drawer(ui, rect, &mut state, &atlas, &entities, &meta);
                        });
                    });
                }
            }
        }

        // 搜不到东西时只留空状态提示。
        let mut state = DrawerState {
            open: true,
            tab: PaletteTab::Creatures,
            search: "不存在的生物".into(),
            category: Category::All,
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                drawer(ui, rect, &mut state, &atlas, &entities, &meta);
            });
        });
        assert!(state.open, "没有点收起按钮时抽屉应保持展开");
    }
}
