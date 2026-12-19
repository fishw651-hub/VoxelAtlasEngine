use super::{actions::field, *};
use crate::project::{ItemConfig, ItemType, ITEM_TEXTURE_SIZE};
use glam::{Quat, Vec3};

pub(super) fn vanilla_panel(ui: &mut Ui, editor: &mut Editor, atlas: &Atlas, index: usize) {
    let graphs = super::logic_editor::graph_choices(&editor.doc.meta);
    let entry = &mut editor.doc.meta.entries[index];
    heading(ui, "原版物品", 17.);
    let mut changed = ui
        .add(field(&mut entry.name).desired_width(f32::INFINITY))
        .changed();
    let default_book_title = entry
        .item
        .as_ref()
        .and_then(|config| config.display_name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| project::plain(&entry.name));
    let config = entry.item.as_mut().unwrap();
    let item = config.vanilla.as_mut().unwrap();
    let key = ui.id().with(("item search", entry.id));
    let mut search = ui
        .ctx()
        .data_mut(|data| data.get_temp::<String>(key))
        .unwrap_or_default();
    let base = item.base.trim_start_matches("minecraft:").to_owned();
    let name = atlas.item_name(&base);
    let label = if name.is_empty() {
        item.base.clone()
    } else {
        format!("{name} · {base}")
    };
    egui::ComboBox::from_id_salt(key)
        .selected_text(label)
        .width(210.)
        .show_ui(ui, |ui| {
            ui.add(field(&mut search).hint_text("搜索物品名称或 ID"));
            egui::ScrollArea::vertical()
                .max_height(275.)
                .show(ui, |ui| {
                    let query = search.trim().to_lowercase();
                    for id in project::vanilla_items().filter(|id| {
                        id.contains(&query)
                            || atlas.item_name(id).contains(&query)
                            || format!("minecraft:{id}").contains(&query)
                    }) {
                        let name = atlas.item_name(id);
                        let label = if name.is_empty() {
                            id.to_owned()
                        } else {
                            format!("{name} · {id}")
                        };
                        if ui.selectable_label(id == base, label).clicked() {
                            item.base = format!("minecraft:{id}");
                            changed = true;
                            ui.close_menu();
                            break;
                        }
                    }
                });
        });
    ui.ctx().data_mut(|data| data.insert_temp(key, search));
    let previous_base = item.base.trim_start_matches("minecraft:").to_owned();
    ui.label("显示名称");
    let mut name = config.display_name.clone().unwrap_or_default();
    if ui
        .add(field(&mut name).hint_text("留空沿用原版名称"))
        .changed()
    {
        config.display_name = (!name.is_empty()).then_some(name);
        changed = true;
    }
    ui.label("描述");
    changed |= ui
        .add(
            egui::TextEdit::multiline(&mut item.lore)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        )
        .changed();
    let book_base = item.base.trim_start_matches("minecraft:");
    if book_base != previous_base && book_base == "written_book" && item.book.is_none() {
        item.book = Some(project::BookContent::new(default_book_title.clone()));
        changed = true;
    }
    if book_base == "writable_book" {
        ui.label(
            RichText::new("书与笔需要玩家签名后才有著作人；要预先设置书名和正文，请改为成书。")
                .size(11.)
                .color(MUTED),
        );
        if ui.button("改为成书并编辑内容").clicked() {
            item.base = "minecraft:written_book".into();
            item.book
                .get_or_insert_with(|| project::BookContent::new(default_book_title.clone()));
            changed = true;
        }
    } else if book_base == "written_book" {
        if item.book.is_some() {
            ui.separator();
            ui.label(RichText::new("书籍内容").size(13.).strong().color(TEXT));
            ui.label(
                RichText::new("书名和著作人与物品显示名称、描述分开保存。")
                    .size(11.)
                    .color(MUTED),
            );
            if let Some(book) = item.book.as_mut() {
                changed |= book_editor(ui, book);
            }
            if item.book.is_some()
                && ui
                    .button(RichText::new("移除成书内容").color(RED))
                    .clicked()
            {
                item.book = None;
                changed = true;
            }
        } else if ui.button("填写书籍内容").clicked() {
            item.book = Some(project::BookContent::new(default_book_title.clone()));
            changed = true;
        }
    } else if ui.button("添加书籍").clicked() {
        item.base = "minecraft:written_book".into();
        item.book = Some(project::BookContent::new(default_book_title.clone()));
        changed = true;
    }
    ui.separator();
    ui.label("附魔");
    let mut remove = None;
    for (row, enchant) in item.enchantments.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("enchantment", row))
                .selected_text(enchant.id.trim_start_matches("minecraft:"))
                .width(112.)
                .show_ui(ui, |ui| {
                    for id in ENCHANTMENTS.split_whitespace() {
                        let full = format!("minecraft:{id}");
                        changed |= ui.selectable_value(&mut enchant.id, full, id).changed();
                    }
                });
            changed |= ui
                .add(egui::DragValue::new(&mut enchant.level).range(1..=i16::MAX))
                .changed();
            if ui.small_button("×").on_hover_text("移除附魔").clicked() {
                remove = Some(row);
            }
        });
    }
    if let Some(row) = remove {
        item.enchantments.remove(row);
        changed = true;
    }
    if ui.button("+ 附魔").clicked() {
        item.enchantments.push(project::ItemEnchantment {
            id: "minecraft:unbreaking".into(),
            level: 1,
        });
        changed = true;
    }
    ui.label("NBT（SNBT）");
    changed |= ui
        .add(field(&mut item.nbt).hint_text("{Unbreakable:1b}"))
        .changed();
    ui.separator();
    ui.label("特殊用法");
    egui::ComboBox::from_id_salt("vanilla item usage")
        .selected_text(item.usage.label())
        .show_ui(ui, |ui| {
            for usage in project::VanillaUse::ALL {
                changed |= ui
                    .selectable_value(&mut item.usage, usage, usage.label())
                    .changed();
            }
        });
    changed |= super::logic_editor::resource_picker(ui, "物品逻辑图", &mut item.use_graph, &graphs);
    if let Some(graph) = item.use_graph {
        if ui.button("打开逻辑图").clicked() {
            editor.logic_window = Some(graph);
        }
    }
    if ui.button("复制获取命令").clicked() {
        ui.ctx()
            .copy_text(format!("/function voxel_atlas:items/{}/give", entry.id));
    }
    editor.doc.dirty |= changed;
}

fn book_editor(ui: &mut Ui, book: &mut project::BookContent) -> bool {
    let mut changed = false;
    ui.label(
        RichText::new(format!(
            "书名  {}/{}",
            book.title.chars().count(),
            project::BOOK_TITLE_MAX
        ))
        .size(11.5)
        .color(MUTED),
    );
    changed |= ui
        .add(field(&mut book.title).desired_width(f32::INFINITY))
        .changed();
    ui.label(
        RichText::new(format!(
            "著作人  {}/{}",
            book.author.chars().count(),
            project::BOOK_AUTHOR_MAX
        ))
        .size(11.5)
        .color(MUTED),
    );
    changed |= ui
        .add(field(&mut book.author).desired_width(f32::INFINITY))
        .changed();
    ui.add_space(4.);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!(
            "页面 {}/{}",
            book.pages.len(),
            project::BOOK_PAGES_MAX
        )));
        if book.pages.len() < project::BOOK_PAGES_MAX && ui.button("+ 添加一页").clicked() {
            book.pages.push(String::new());
            changed = true;
        }
    });
    let mut remove = None;
    let mut move_up = None;
    let mut move_down = None;
    let page_count = book.pages.len();
    for (index, page) in book.pages.iter_mut().enumerate() {
        Frame::new()
            .fill(INSET)
            .stroke(Stroke::new(1_f32, LINE))
            .corner_radius(5.)
            .inner_margin(Margin::symmetric(6, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "第 {} 页  {}/{}",
                            index + 1,
                            page.chars().count(),
                            project::BOOK_PAGE_MAX
                        ))
                        .size(11.)
                        .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(page_count > 1, egui::Button::new("删除").frame(false))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                        if ui
                            .add_enabled(
                                index + 1 < page_count,
                                egui::Button::new("↓").frame(false),
                            )
                            .on_hover_text("下移一页")
                            .clicked()
                        {
                            move_down = Some(index);
                        }
                        if ui
                            .add_enabled(index > 0, egui::Button::new("↑").frame(false))
                            .on_hover_text("上移一页")
                            .clicked()
                        {
                            move_up = Some(index);
                        }
                    });
                });
                changed |= ui
                    .add(
                        egui::TextEdit::multiline(page)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .hint_text("这一页的正文，可换行，也支持 &a、&l 等文字格式"),
                    )
                    .changed();
            });
        ui.add_space(3.);
    }
    if let Some(index) = remove {
        book.pages.remove(index);
        changed = true;
    } else if let Some(index) = move_up {
        if index > 0 {
            book.pages.swap(index, index - 1);
            changed = true;
        }
    } else if let Some(index) = move_down {
        if index + 1 < book.pages.len() {
            book.pages.swap(index, index + 1);
            changed = true;
        }
    }
    if let Err(error) = book.validate() {
        ui.colored_label(RED, format!("{error:#}"));
    }
    changed
}

const ENCHANTMENTS: &str =
    "aqua_affinity bane_of_arthropods binding_curse blast_protection channeling
depth_strider efficiency feather_falling fire_aspect fire_protection flame fortune frost_walker
impaling infinity knockback looting loyalty luck_of_the_sea lure mending multishot piercing
power projectile_protection protection punch quick_charge respiration riptide sharpness
silk_touch smite soul_speed sweeping swift_sneak thorns unbreaking vanishing_curse";

impl App {
    pub(super) fn draw_item_window(&mut self, ctx: &Context, index: usize, project_id: Uuid) {
        let Some(id) = self.tabs[index].item_window else {
            return;
        };
        let Some(entry) = self.tabs[index].doc.meta.entry(id) else {
            self.tabs[index].item_window = None;
            return;
        };
        let viewport = egui::ViewportId::from_hash_of((project_id, "item editor"));
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("物品编辑器 · {}", project::plain(&entry.name)))
            .with_inner_size([970., 760.])
            .with_min_inner_size([720., 560.]);
        ctx.show_viewport_immediate(viewport, builder, |ctx, class| {
            let key = egui::Id::new(("item paint", id));
            let view_only = ctx
                .data(|data| data.get_temp::<PaintState>(key))
                .is_some_and(|paint| paint.view_only_input(ctx));
            let history = self.tabs[index].begin_history_for(ctx, !view_only);
            let mut save =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
            let mut close = ctx.input(|input| input.viewport().close_requested())
                || ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::W));
            let mut draw = |ui: &mut Ui| {
                let editor = &mut self.tabs[index];
                let dirty = editor.doc.dirty;
                let graph_key = egui::Id::new(("item logic choices", id));
                let signature = super::logic_editor::graph_choices_signature(&editor.doc.meta);
                let graphs = ctx
                    .data(|data| {
                        data.get_temp::<(u64, std::sync::Arc<Vec<(Uuid, String)>>)>(graph_key)
                    })
                    .filter(|(cached, _)| *cached == signature)
                    .map(|(_, graphs)| graphs)
                    .unwrap_or_else(|| {
                        let fresh = std::sync::Arc::new(super::logic_editor::graph_choices(
                            &editor.doc.meta,
                        ));
                        ctx.data_mut(|data| {
                            data.insert_temp(graph_key, (signature, std::sync::Arc::clone(&fresh)));
                        });
                        fresh
                    });
                if let Some(entry) = editor.doc.meta.entry_mut(id) {
                    editor.doc.dirty |= view(
                        ui,
                        entry,
                        &mut save,
                        &mut close,
                        &editor.status,
                        &graphs,
                        &mut editor.logic_window,
                        &mut editor.model_window,
                        dirty,
                    );
                }
            };
            if class == egui::ViewportClass::Embedded {
                egui::Window::new("物品编辑器")
                    .id(egui::Id::new((project_id, id)))
                    .default_width(700.)
                    .default_height(600.)
                    .show(ctx, |ui| draw(ui));
            } else {
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG))
                    .show(ctx, draw);
            }
            self.tabs[index].end_history(ctx, history);
            if save {
                self.save(project_id);
            }
            if close {
                self.tabs[index].item_window = None;
            }
        });
    }
}

const PREVIEW_SCALE: f32 = 0.044;
const PREVIEW_MIN_ZOOM: f32 = 0.25;
const PREVIEW_MAX_ZOOM: f32 = 8.0;
const PREVIEW_MAX_PITCH: f32 = 85_f32.to_radians();
const PREVIEW_MAX_PAN: f32 = 1.0;

/// 物品预览的相机状态。位置以画布短边为单位，缩放以固定投影比例为基准，
/// 所以调整窗口大小或 DPI 不会让模型跳走。它只属于界面，不会写进项目。
#[derive(Clone, Copy, Debug, PartialEq)]
struct PreviewCamera {
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: egui::Vec2,
}

impl Default for PreviewCamera {
    fn default() -> Self {
        Self {
            yaw: 0.42,
            pitch: 0.31,
            zoom: 1.,
            pan: egui::Vec2::ZERO,
        }
    }
}

impl PreviewCamera {
    fn rotation(self) -> Quat {
        Quat::from_rotation_x(self.pitch) * Quat::from_rotation_y(self.yaw)
    }

    fn orbit(&mut self, delta: egui::Vec2) {
        self.yaw += delta.x * 0.012;
        self.pitch = (self.pitch + delta.y * 0.012).clamp(-PREVIEW_MAX_PITCH, PREVIEW_MAX_PITCH);
    }

    fn pan_by(&mut self, delta: egui::Vec2, rect: Rect) {
        let short = rect.width().min(rect.height());
        if short > 1. && delta.is_finite() {
            self.pan += delta / short;
            self.clamp_pan();
        }
    }

    fn clamp_pan(&mut self) {
        self.pan.x = self.pan.x.clamp(-PREVIEW_MAX_PAN, PREVIEW_MAX_PAN);
        self.pan.y = self.pan.y.clamp(-PREVIEW_MAX_PAN, PREVIEW_MAX_PAN);
    }

    /// 围绕指针缩放。保持缩放前指针下面的那一点仍停在指针下面，
    /// 而不是把整个画面拉向画布中心。
    fn zoom_by(&mut self, factor: f32, anchor: Option<egui::Pos2>, rect: Rect) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        let old = self.zoom;
        let next = (old * factor).clamp(PREVIEW_MIN_ZOOM, PREVIEW_MAX_ZOOM);
        if (next - old).abs() <= f32::EPSILON {
            return;
        }
        let short = rect.width().min(rect.height());
        if short <= 1. {
            self.zoom = next;
            return;
        }
        let center = rect.center();
        let anchor = anchor.unwrap_or(center);
        let d = (anchor - center) / short;
        self.pan = d - (d - self.pan) * (next / old);
        self.zoom = next;
        self.clamp_pan();
    }

    /// 保持当前朝向，把模型的投影轮廓放进画布并居中。
    fn fit(&mut self, geometry: &PreviewGeometry, rect: Rect) {
        let bounds = geometry.view_bounds(self.rotation());
        let short = rect.width().min(rect.height());
        let Some(bounds) = bounds.filter(|_| short > 1.) else {
            self.zoom = 1.;
            self.pan = egui::Vec2::ZERO;
            return;
        };
        let width = (bounds.max.x - bounds.min.x).max(0.001);
        let height = (bounds.max.y - bounds.min.y).max(0.001);
        let available = egui::vec2((rect.width() - 28.).max(1.), (rect.height() - 44.).max(1.));
        let wanted = (available.x / width).min(available.y / height);
        self.zoom = (wanted / (short * PREVIEW_SCALE)).clamp(PREVIEW_MIN_ZOOM, PREVIEW_MAX_ZOOM);
        let scale = short * PREVIEW_SCALE * self.zoom;
        self.pan = -egui::vec2(
            (bounds.min.x + bounds.max.x) * 0.5,
            (bounds.min.y + bounds.max.y) * 0.5,
        ) * scale
            / short;
        self.clamp_pan();
    }

    fn reset(&mut self, geometry: &PreviewGeometry, rect: Rect) {
        *self = Self::default();
        self.fit(geometry, rect);
    }

    fn scale(self, rect: Rect) -> f32 {
        rect.width().min(rect.height()).max(0.) * PREVIEW_SCALE * self.zoom
    }

    fn project(self, point: Vec3, rect: Rect) -> egui::Pos2 {
        let view = self.rotation() * point;
        rect.center()
            + self.pan * rect.width().min(rect.height())
            + vec2(view.x, view.y) * self.scale(rect)
    }
}

#[derive(Clone, Copy)]
struct PreviewFace {
    center: Vec3,
    normal: Vec3,
    corners: [Vec3; 4],
    color: Color32,
}

/// 贴图的可见面。像素没变时只投影这些顶点，不重新检查邻居或分配每个面的形状。
#[derive(Default)]
struct PreviewGeometry {
    faces: Vec<PreviewFace>,
}

impl PreviewGeometry {
    fn from_pixels(pixels: &[[u8; 4]]) -> Self {
        let count = ITEM_TEXTURE_SIZE as i32;
        if pixels.len() != (count * count) as usize {
            return Self::default();
        }
        let mut faces = Vec::new();
        let face_planes = [
            ([1, 0], [1., 0., 0.]),
            ([-1, 0], [-1., 0., 0.]),
            ([0, 1], [0., 1., 0.]),
            ([0, -1], [0., -1., 0.]),
            ([0, 0], [0., 0., 1.]),
            ([0, 0], [0., 0., -1.]),
        ];
        for (index, &[r, g, b, a]) in pixels.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let x = index as i32 % count;
            let y = index as i32 / count;
            let center = Vec3::new(
                x as f32 + 0.5 - count as f32 / 2.,
                y as f32 + 0.5 - count as f32 / 2.,
                0.,
            );
            for ([dx, dy], normal) in face_planes {
                if dx != 0 || dy != 0 {
                    let (nx, ny) = (x + dx, y + dy);
                    if (0..count).contains(&nx)
                        && (0..count).contains(&ny)
                        && pixels[(ny * count + nx) as usize][3] != 0
                    {
                        continue;
                    }
                }
                let normal = Vec3::from_array(normal);
                let tangent = if normal.x == 0. { Vec3::X } else { Vec3::Y };
                let binormal = normal.cross(tangent);
                let center = center + normal * 0.5;
                let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
                    .map(|(u, v)| center + u * tangent + v * binormal);
                let shade = if normal.z != 0. {
                    1.
                } else if normal.x != 0. {
                    0.8
                } else {
                    0.65
                };
                let tint = |value: u8| (f32::from(value) * shade) as u8;
                faces.push(PreviewFace {
                    center,
                    normal,
                    corners,
                    color: Color32::from_rgba_unmultiplied(tint(r), tint(g), tint(b), a),
                });
            }
        }
        Self { faces }
    }

    fn view_bounds(&self, rotation: Quat) -> Option<Rect> {
        let mut min = egui::vec2(f32::INFINITY, f32::INFINITY);
        let mut max = egui::vec2(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for face in &self.faces {
            for corner in face.corners {
                let point = rotation * corner;
                min.x = min.x.min(point.x);
                min.y = min.y.min(point.y);
                max.x = max.x.max(point.x);
                max.y = max.y.max(point.y);
            }
        }
        (min.x.is_finite() && max.x.is_finite())
            .then(|| Rect::from_min_max(min.to_pos2(), max.to_pos2()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WorkspaceTab {
    #[default]
    Texture,
    Preview,
}

#[derive(Clone)]
struct PaintState {
    color: Color32,
    erase: bool,
    last: Option<[i32; 2]>,
    camera: PreviewCamera,
    workspace: WorkspaceTab,
    preview: Option<std::sync::Arc<PreviewGeometry>>,
    preview_hash: Option<u64>,
    canvas_texture: Option<egui::TextureHandle>,
    canvas_hash: Option<u64>,
    preview_rect: Option<Rect>,
    preview_layer: Option<egui::LayerId>,
    preview_focused: bool,
    preview_gesture: bool,
}

impl Default for PaintState {
    fn default() -> Self {
        Self {
            color: Color32::from_rgb(109, 195, 155),
            erase: false,
            last: None,
            camera: PreviewCamera::default(),
            workspace: WorkspaceTab::default(),
            preview: None,
            preview_hash: None,
            canvas_texture: None,
            canvas_hash: None,
            preview_rect: None,
            preview_layer: None,
            preview_focused: false,
            preview_gesture: false,
        }
    }
}

fn pixel_hash(pixels: &[[u8; 4]]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in (pixels.len() as u64)
        .to_le_bytes()
        .into_iter()
        .chain(pixels.iter().flat_map(|pixel| *pixel))
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

impl PaintState {
    fn preview_geometry(&mut self, pixels: &[[u8; 4]]) -> std::sync::Arc<PreviewGeometry> {
        let hash = pixel_hash(pixels);
        if self.preview.is_none() || self.preview_hash != Some(hash) {
            self.preview = Some(std::sync::Arc::new(PreviewGeometry::from_pixels(pixels)));
            self.preview_hash = Some(hash);
        }
        std::sync::Arc::clone(self.preview.as_ref().expect("刚写入的预览几何"))
    }

    /// 历史事务在视图之前开启，因此这里只根据上一帧的预览范围判断这次输入
    /// 是否只是在操作相机。实际绘制和选择仍走正常的修改事务。
    fn view_only_input(&self, ctx: &Context) -> bool {
        let (pointer, scrolling, pointer_action, keyboard) = ctx.input(|input| {
            (
                input
                    .pointer
                    .hover_pos()
                    .or_else(|| input.pointer.interact_pos()),
                input.smooth_scroll_delta != egui::Vec2::ZERO
                    || input.raw_scroll_delta != egui::Vec2::ZERO,
                input.pointer.any_pressed()
                    || input.pointer.any_down()
                    || input.pointer.any_released(),
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Key { .. } | egui::Event::Text(_))),
            )
        });
        let on_preview_layer = match (self.preview_layer, pointer) {
            (Some(preview), Some(pointer)) => ctx
                .layer_id_at(pointer)
                .map_or(true, |layer| layer == preview),
            _ => true,
        };
        let over_preview = self
            .preview_rect
            .is_some_and(|rect| pointer.is_some_and(|pointer| rect.contains(pointer)))
            && on_preview_layer;
        if self.preview_gesture || (over_preview && (scrolling || pointer_action)) {
            return true;
        }
        self.preview_focused && keyboard
    }
}

fn view(
    ui: &mut Ui,
    entry: &mut Entry,
    save: &mut bool,
    close: &mut bool,
    status: &(String, bool),
    graphs: &[(Uuid, String)],
    open_graph: &mut Option<Uuid>,
    open_model: &mut Option<Uuid>,
    dirty: bool,
) -> bool {
    let id = entry.id;
    let ctx = ui.ctx().clone();
    let key = egui::Id::new(("item paint", id));
    let mut paint = ctx
        .data(|data| data.get_temp::<PaintState>(key))
        .unwrap_or_default();
    let item = entry.item.get_or_insert_with(ItemConfig::default);
    let mut changed = false;
    egui::TopBottomPanel::top("item title")
        .frame(
            Frame::new()
                .fill(HEADER)
                .inner_margin(Margin::symmetric(16, 10)),
        )
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, &entry.name, 18.);
                ui.add_space(2.);
                let mode_2d = !entry.model.enabled;
                if widgets::segment(ui, "2D 物品", mode_2d)
                    .on_hover_text("使用 16 × 16 像素物品贴图")
                    .clicked()
                {
                    entry.model.enabled = false;
                    if *open_model == Some(entry.id) {
                        *open_model = None;
                    }
                    changed = true;
                }
                if widgets::segment(ui, "3D 物品", !mode_2d)
                    .on_hover_text("使用模型工作室制作实体块模型")
                    .clicked()
                {
                    if !entry.model.enabled {
                        if item.pixels.len() == 256 && item.pixels.iter().any(|pixel| pixel[3] > 0)
                        {
                            entry.model.texture.clone_from(&item.pixels);
                            entry.model.texture_width = 16;
                            entry.model.texture_height = 16;
                        }
                    }
                    entry.model.enabled = true;
                    *open_model = Some(entry.id);
                    changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action(ui, "保存项目", TEXT, true, 94.).clicked() {
                        *save = true;
                    }
                    if action(ui, "关闭", TEXT, false, 64.).clicked() {
                        *close = true;
                    }
                    widgets::status_badge(
                        ui,
                        if dirty {
                            "● 有未保存修改"
                        } else {
                            "● 已保存"
                        },
                        if dirty { BLOCK_GREEN } else { MUTED },
                    );
                });
            });
            if status.1 {
                ui.colored_label(RED, &status.0);
            }
        });
    egui::SidePanel::right("item properties")
        .default_width(340.)
        .min_width(280.)
        .max_width(430.)
        .resizable(true)
        .frame(Frame::new().fill(PANEL).inner_margin(Margin::same(12)))
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    changed |= widgets::inspector_card(
                        ui,
                        "基础信息",
                        Some("名称、ID、类型与堆叠。"),
                        |ui| info_basics(ui, item, &mut entry.identifier),
                    );
                    ui.add_space(3.);
                    if item.category.is_some() {
                        changed |= widgets::inspector_card(
                            ui,
                            "类型效果",
                            Some("按物品类型显示的数值与提示。"),
                            |ui| info_effects(ui, item),
                        );
                        ui.add_space(3.);
                    }
                    changed |= widgets::inspector_card(
                        ui,
                        "行为与特殊用法",
                        Some("逻辑图会在对应时机以 @s 为使用者执行。"),
                        |ui| {
                            let mut card_changed = false;
                            if ui.button("打开模型工作室").clicked() {
                                if !entry.model.enabled
                                    && item.pixels.len() == 256
                                    && item.pixels.iter().any(|pixel| pixel[3] > 0)
                                {
                                    entry.model.texture.clone_from(&item.pixels);
                                }
                                entry.model.enabled = true;
                                *open_model = Some(entry.id);
                                card_changed = true;
                            }
                            ui.add_space(4.);
                            let trigger = match item.category {
                                Some(ItemType::Consumable) => "消耗后",
                                Some(ItemType::Melee) if item.melee_reach.is_none() => "左键命中后",
                                Some(ItemType::Melee) => "右键攻击时",
                                Some(ItemType::Ranged) => "发射时",
                                _ if item.stack == 1 => "主手持有时右键",
                                _ => "主手持有时开始潜行",
                            };
                            ui.label(
                                RichText::new(format!("{trigger}执行 · @s 是使用者"))
                                    .size(12.)
                                    .color(MUTED),
                            );
                            card_changed |= super::logic_editor::behavior_picker(
                                ui,
                                &mut entry.behavior,
                                graphs,
                                open_graph,
                            );
                            ui.add_space(5.);
                            let custom_id = entry.identifier.trim();
                            let command = if let Some((namespace, path)) = custom_id.split_once(':')
                            {
                                format!("/function voxel_atlas:items/give/{namespace}/{path}")
                            } else {
                                format!("/function voxel_atlas:items/{id}/give")
                            };
                            if ui.button("复制获取命令").clicked() {
                                ctx.copy_text(command);
                            }
                            card_changed
                        },
                    );
                    ui.add_space(4.);
                })
        });
    egui::CentralPanel::default()
        .frame(Frame::new().fill(BG).inner_margin(Margin::same(14)))
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if ui.available_width() >= 560. {
                        ui.columns(2, |columns| {
                            changed |=
                                texture_panel(&mut columns[0], id, &mut paint, &mut item.pixels);
                            preview_panel(&mut columns[1], &mut paint, &item.pixels, 300.);
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if widgets::segment(
                                ui,
                                "贴图",
                                paint.workspace == WorkspaceTab::Texture,
                            )
                            .clicked()
                            {
                                paint.workspace = WorkspaceTab::Texture;
                            }
                            if widgets::segment(
                                ui,
                                "3D 预览",
                                paint.workspace == WorkspaceTab::Preview,
                            )
                            .clicked()
                            {
                                paint.workspace = WorkspaceTab::Preview;
                            }
                        });
                        ui.add_space(8.);
                        match paint.workspace {
                            WorkspaceTab::Texture => {
                                paint.preview_rect = None;
                                paint.preview_layer = None;
                                paint.preview_focused = false;
                                paint.preview_gesture = false;
                                changed |= texture_panel(ui, id, &mut paint, &mut item.pixels);
                            }
                            WorkspaceTab::Preview => {
                                preview_panel(ui, &mut paint, &item.pixels, 340.);
                            }
                        }
                    }
                });
        });
    ctx.data_mut(|data| data.insert_temp(key, paint));
    changed
}

fn info_basics(ui: &mut Ui, item: &mut ItemConfig, id: &mut String) -> bool {
    let mut changed = optional_text(
        ui,
        "物品显示名称",
        &mut item.display_name,
        "例如 &a疾风之刃",
    );
    ui.label("物品 ID");
    changed |= ui
        .add(field(id).hint_text("无 · 例如 voxel_atlas:wind_blade"))
        .changed();
    let before = item.category;
    egui::ComboBox::from_id_salt("item category")
        .selected_text(item.category.map_or("特性 · 无", ItemType::label))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut item.category, None, "无");
            for category in ItemType::ALL {
                ui.selectable_value(&mut item.category, Some(category), category.label());
            }
        });
    if before != item.category {
        if !item.stack_options().contains(&item.stack) {
            item.stack = item.stack_options()[0];
        }
        changed = true;
    }
    let choices = item.stack_options();
    egui::ComboBox::from_id_salt("item stack")
        .selected_text(format!("堆叠量 · {}", item.stack))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for &count in choices {
                changed |= ui
                    .selectable_value(&mut item.stack, count, count.to_string())
                    .changed();
            }
        });
    changed
}

fn info_effects(ui: &mut Ui, item: &mut ItemConfig) -> bool {
    let mut changed = false;
    match item.category {
        Some(ItemType::Melee) => {
            changed |= option_value(
                ui,
                "造成伤害",
                &mut item.melee_damage,
                5.,
                0.5..=2048.,
                " 点",
            );
            changed |= option_value(ui, "攻击距离", &mut item.melee_reach, 3., 1. ..=12., " 格");
            changed |= option_value(
                ui,
                "攻击冷却",
                &mut item.melee_cooldown,
                12,
                1..=200,
                " tick",
            );
            if item.melee_reach.is_some() {
                ui.label(RichText::new("自定义距离用右键攻击。").color(MUTED));
            }
        }
        Some(ItemType::Ranged) => {
            changed |= optional_text(ui, "消耗物品", &mut item.ranged_ammo, "minecraft:arrow");
            changed |= option_value(
                ui,
                "蓄力时间",
                &mut item.ranged_charge,
                20,
                1..=200,
                " tick",
            );
            changed |= option_value(
                ui,
                "造成伤害",
                &mut item.ranged_damage,
                6.,
                0.5..=2048.,
                " 点",
            );
            ui.label(RichText::new("右键开始蓄力，蓄满后沿准星发射。").color(MUTED));
        }
        Some(ItemType::Consumable) => {
            changed |= option_value(
                ui,
                "基础伤害",
                &mut item.consume_damage,
                2.,
                0.5..=2048.,
                " 点",
            );
            ui.label(RichText::new("消耗后对使用者结算。").color(MUTED));
        }
        _ => {}
    }
    changed
}

fn optional_text(ui: &mut Ui, label: &str, value: &mut Option<String>, hint: &str) -> bool {
    let mut enabled = value.is_some();
    let mut changed = ui.checkbox(&mut enabled, label).changed();
    if enabled {
        changed |= ui
            .add(field(value.get_or_insert_with(String::new)).hint_text(hint))
            .changed();
    } else {
        *value = None;
    }
    if !enabled {
        ui.label(RichText::new("无").color(MUTED));
    }
    changed
}

fn option_value<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut Option<T>,
    initial: T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
) -> bool {
    let mut enabled = value.is_some();
    ui.horizontal(|ui| {
        let mut changed = ui.checkbox(&mut enabled, label).changed();
        if enabled {
            changed |= ui
                .add(
                    egui::DragValue::new(value.get_or_insert(initial))
                        .range(range)
                        .suffix(unit),
                )
                .changed();
        } else {
            *value = None;
            ui.label(RichText::new("无").color(MUTED));
        }
        changed
    })
    .inner
}

#[derive(Clone, Copy)]
enum PreviewCommand {
    Fit,
    Reset,
    Zoom(f32),
}

fn preview_button(ui: &mut Ui, label: &str, hint: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5))
            .corner_radius(5.)
            .min_size(vec2(0., 26.)),
    )
    .on_hover_text(hint)
    .clicked()
}

fn texture_panel(ui: &mut Ui, id: Uuid, paint: &mut PaintState, pixels: &mut Vec<[u8; 4]>) -> bool {
    Frame::new()
        .fill(widgets::CARD)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(8.)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::section_header(ui, "纹理画布", Some("16 × 16 像素 · 左键拖动连续绘制"));
            ui.add_space(5.);
            palette_controls(ui, paint);
            ui.add_space(5.);
            ui.horizontal(|ui| {
                if widgets::segment(ui, "绘制", !paint.erase).clicked() {
                    paint.erase = false;
                }
                if widgets::segment(ui, "擦除", paint.erase).clicked() {
                    paint.erase = true;
                }
                let current = if paint.erase {
                    "透明".to_owned()
                } else {
                    let [r, g, b, _] = paint.color.to_srgba_unmultiplied();
                    format!("#{r:02X}{g:02X}{b:02X}")
                };
                ui.label(RichText::new(current).size(11.).color(MUTED));
            });
            ui.add_space(4.);
            canvas(ui, id, paint, pixels)
        })
        .inner
}

fn palette_controls(ui: &mut Ui, paint: &mut PaintState) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5., 5.);
        for (name, [r, g, b]) in [
            ("雪白", [230, 234, 241]),
            ("墨灰", [47, 52, 63]),
            ("珊瑚红", [241, 111, 108]),
            ("杏橙", [244, 174, 89]),
            ("蜜黄", [237, 215, 111]),
            ("薄荷绿", [109, 195, 155]),
            ("天蓝", [104, 156, 227]),
            ("紫藤", [170, 130, 206]),
        ] {
            let color = Color32::from_rgb(r, g, b);
            let selected = !paint.erase && paint.color == color;
            let label = format!("{name} · #{r:02X}{g:02X}{b:02X}");
            let (rect, response) = ui.allocate_exact_size(vec2(27., 27.), egui::Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
            let border = if selected {
                TEXT
            } else if response.hovered() {
                BLOCK_GREEN_MID
            } else {
                LINE
            };
            ui.painter().rect(
                rect,
                6.,
                color,
                Stroke::new(if selected { 2_f32 } else { 1_f32 }, border),
                StrokeKind::Inside,
            );
            if selected {
                let mark = if u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 170_000
                {
                    Color32::from_black_alpha(220)
                } else {
                    Color32::from_white_alpha(230)
                };
                let a = rect.min + vec2(7., 14.);
                let b = rect.min + vec2(12., 19.);
                let c = rect.min + vec2(20., 9.);
                ui.painter().line_segment([a, b], Stroke::new(2_f32, mark));
                ui.painter().line_segment([b, c], Stroke::new(2_f32, mark));
                ui.painter().rect_stroke(
                    rect.expand(2.),
                    8.,
                    Stroke::new(1_f32, BLOCK_GREEN),
                    StrokeKind::Outside,
                );
            }
            if response.on_hover_text(label).clicked() {
                paint.color = color;
                paint.erase = false;
            }
        }
        if ui
            .color_edit_button_srgba(&mut paint.color)
            .on_hover_text("自定义颜色")
            .changed()
        {
            paint.erase = false;
        }
    });
}

fn canvas(ui: &mut Ui, id: Uuid, paint: &mut PaintState, pixels: &mut Vec<[u8; 4]>) -> bool {
    let count = ITEM_TEXTURE_SIZE;
    let resized = pixels.len() != count * count;
    pixels.resize(count * count, [0; 4]);
    let size = ui.available_width().clamp(160., 336.);
    let step = size / count as f32;
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click_and_drag());
    let point = response
        .interact_pointer_pos()
        .filter(|point| rect.contains(*point))
        .filter(|_| response.is_pointer_button_down_on() || response.clicked())
        .map(|point| {
            let point = ((point - rect.min) / step).floor();
            [point.x, point.y].map(|n| (n as i32).clamp(0, count as i32 - 1))
        });
    let mut changed = resized;
    if let Some([x, y]) = point {
        let [last_x, last_y] = paint.last.unwrap_or([x, y]);
        let distance = (x - last_x).abs().max((y - last_y).abs()).max(1);
        let color = if paint.erase {
            [0; 4]
        } else {
            paint.color.to_srgba_unmultiplied()
        };
        for offset in 0..=distance {
            let t = offset as f32 / distance as f32;
            let px = (last_x as f32 + (x - last_x) as f32 * t).round() as usize;
            let py = (last_y as f32 + (y - last_y) as f32 * t).round() as usize;
            let pixel = &mut pixels[py * count + px];
            changed |= *pixel != color;
            *pixel = color;
        }
    }
    paint.last = point;

    let hash = pixel_hash(pixels);
    if paint.canvas_texture.is_none() || paint.canvas_hash != Some(hash) {
        let mut rgba = Vec::with_capacity(count * count * 4);
        for pixel in pixels.iter() {
            rgba.extend_from_slice(pixel);
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([count, count], &rgba);
        if let Some(texture) = &mut paint.canvas_texture {
            texture.set(image, egui::TextureOptions::NEAREST);
        } else {
            paint.canvas_texture = Some(ui.ctx().load_texture(
                format!("item canvas {id}"),
                image,
                egui::TextureOptions::NEAREST,
            ));
        }
        paint.canvas_hash = Some(hash);
    }

    let painter = ui.painter_at(rect);
    let mut checker = egui::Mesh::default();
    checker.reserve_vertices(count * count * 4);
    checker.reserve_triangles(count * count * 2);
    for y in 0..count {
        for x in 0..count {
            let pixel =
                Rect::from_min_size(rect.min + vec2(x as f32, y as f32) * step, vec2(step, step));
            checker.add_colored_rect(pixel, if (x + y) % 2 == 0 { CONTROL } else { INSET });
        }
    }
    painter.add(egui::Shape::mesh(checker));
    if let Some(texture) = &paint.canvas_texture {
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    }
    painter.rect_stroke(
        rect,
        0.,
        Stroke::new(
            if response.has_focus() { 1.5_f32 } else { 1_f32 },
            if response.has_focus() {
                BLOCK_GREEN_MID
            } else {
                LINE
            },
        ),
        StrokeKind::Inside,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "物品像素画布，16 × 16")
    });
    changed
}

fn preview_panel(ui: &mut Ui, paint: &mut PaintState, pixels: &[[u8; 4]], height: f32) {
    Frame::new()
        .fill(widgets::CARD)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(8.)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::section_header(ui, "3D 预览", Some("左键旋转 · Shift/中键平移 · 滚轮缩放"));
            ui.add_space(4.);
            let mut command = None;
            ui.horizontal_wrapped(|ui| {
                if preview_button(ui, "适配", "保持当前朝向，把模型放进画布并居中") {
                    command = Some(PreviewCommand::Fit);
                }
                if preview_button(ui, "缩小", "镜头缩小（−）") {
                    command = Some(PreviewCommand::Zoom(0.8));
                }
                ui.label(
                    RichText::new(format!("{:.0}%", paint.camera.zoom * 100.))
                        .size(11.5)
                        .color(MUTED),
                );
                if preview_button(ui, "放大", "镜头放大（+）") {
                    command = Some(PreviewCommand::Zoom(1.25));
                }
                if preview_button(ui, "重置", "恢复默认角度并适配") {
                    command = Some(PreviewCommand::Reset);
                }
            });
            ui.add_space(3.);
            let (rect, response) = ui.allocate_exact_size(
                vec2(ui.available_width(), height),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() || response.is_pointer_button_down_on() {
                response.request_focus();
            }
            let focused = response.has_focus();
            let geometry = paint.preview_geometry(pixels);

            let (shift, space) = ui.input(|input| (input.modifiers.shift, input.key_down(egui::Key::Space)));
            let delta = response.drag_delta();
            if response.dragged_by(egui::PointerButton::Middle)
                || (response.dragged_by(egui::PointerButton::Primary) && (shift || space))
            {
                paint.camera.pan_by(delta, rect);
            } else if response.dragged_by(egui::PointerButton::Primary) {
                paint.camera.orbit(delta);
            }

            if focused {
                let (left, right, up, down, plus, minus, fit, reset) = ui.input(|input| {
                    (
                        input.key_pressed(egui::Key::ArrowLeft),
                        input.key_pressed(egui::Key::ArrowRight),
                        input.key_pressed(egui::Key::ArrowUp),
                        input.key_pressed(egui::Key::ArrowDown),
                        input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals),
                        input.key_pressed(egui::Key::Minus),
                        input.key_pressed(egui::Key::F),
                        input.key_pressed(egui::Key::Num0)
                            || input.key_pressed(egui::Key::Home)
                            || input.key_pressed(egui::Key::R),
                    )
                });
                let x = f32::from(right as u8) - f32::from(left as u8);
                let y = f32::from(down as u8) - f32::from(up as u8);
                if shift {
                    if x != 0. || y != 0. {
                        paint.camera.pan_by(vec2(x * 24., y * 24.), rect);
                    }
                } else if x != 0. || y != 0. {
                    paint.camera.orbit(vec2(x * 0.07, y * 0.07));
                }
                if plus {
                    paint.camera.zoom_by(1.15, None, rect);
                }
                if minus {
                    paint.camera.zoom_by(0.87, None, rect);
                }
                if fit {
                    paint.camera.fit(&geometry, rect);
                }
                if reset {
                    paint.camera.reset(&geometry, rect);
                }
            }

            if response.hovered() {
                let scroll = ui.input_mut(|input| {
                    let y = input.smooth_scroll_delta.y;
                    input.smooth_scroll_delta = egui::Vec2::ZERO;
                    y
                });
                if scroll != 0. {
                    let anchor = ui.input(|input| input.pointer.hover_pos());
                    paint
                        .camera
                        .zoom_by((scroll * 0.0015).exp(), anchor, rect);
                }
            }

            match command {
                Some(PreviewCommand::Fit) => paint.camera.fit(&geometry, rect),
                Some(PreviewCommand::Reset) => paint.camera.reset(&geometry, rect),
                Some(PreviewCommand::Zoom(factor)) => paint.camera.zoom_by(factor, None, rect),
                None => {}
            }

            if response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }

            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 8., INSET);
            if geometry.faces.is_empty() {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "还没有可见像素\n在纹理画布绘制后会实时显示",
                    FontId::proportional(12.5),
                    MUTED,
                );
            } else {
                let rotation = paint.camera.rotation();
                let mut visible: Vec<(f32, usize)> = geometry
                    .faces
                    .iter()
                    .enumerate()
                    .filter_map(|(index, face)| {
                        ((rotation * face.normal).z > 0.)
                            .then(|| ((rotation * face.center).z, index))
                    })
                    .collect();
                visible.sort_by(|left, right| left.0.total_cmp(&right.0));
                let mut mesh = egui::Mesh::default();
                mesh.reserve_vertices(visible.len() * 4);
                mesh.reserve_triangles(visible.len() * 2);
                for (_, index) in visible {
                    let face = geometry.faces[index];
                    let base = mesh.vertices.len() as u32;
                    for corner in face.corners {
                        mesh.colored_vertex(paint.camera.project(corner, rect), face.color);
                    }
                    mesh.add_triangle(base, base + 1, base + 2);
                    mesh.add_triangle(base, base + 2, base + 3);
                }
                painter.add(egui::Shape::mesh(mesh));
            }
            let pointer_hint = "左键旋转 · Shift/中键平移 · 滚轮缩放";
            let keyboard_hint = "方向键旋转 · Shift+方向键平移 · F 适配 · 0 重置";
            painter.text(
                rect.left_bottom() + vec2(9., -7.),
                Align2::LEFT_BOTTOM,
                if focused { keyboard_hint } else { pointer_hint },
                FontId::proportional(10.5),
                MUTED,
            );
            painter.rect_stroke(
                rect,
                8.,
                Stroke::new(
                    if focused { 1.5_f32 } else { 1_f32 },
                    if focused { BLOCK_GREEN_MID } else { LINE },
                ),
                StrokeKind::Inside,
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "物品三维预览")
            });
            paint.preview_rect = Some(rect);
            paint.preview_layer = Some(ui.layer_id());
            paint.preview_focused = response.has_focus();
            paint.preview_gesture = response.is_pointer_button_down_on()
                || response.dragged()
                || response.drag_started();
            let _ = response.on_hover_text(
                "拖动旋转，Shift+拖动或中键拖动平移。\n聚焦后可用方向键、Shift+方向键、+/-、F 和 0。",
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_editor_lays_out_each_category_with_a_drawn_texture() {
        let ctx = Context::default();
        let mut entry = Entry::new(Kind::Item, "新建物品", "");
        let mut paint = entry.item.take().unwrap();
        paint.pixels[ITEM_TEXTURE_SIZE + 1] = [32, 120, 240, 255];
        paint.pixels[ITEM_TEXTURE_SIZE + 2] = [32, 120, 240, 255];
        for category in [None].into_iter().chain(ItemType::ALL.map(Some)) {
            paint.category = category;
            paint.stack = paint.stack_options()[0];
            entry.item = Some(paint);
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(970., 760.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert!(!view(
                            ui,
                            &mut entry,
                            &mut false,
                            &mut false,
                            &("就绪".into(), false),
                            &[],
                            &mut None,
                            &mut None,
                            true,
                        ));
                    });
                },
            );
            assert!(output.shapes.len() > 20);
            assert!(
                output.shapes.len() < ITEM_TEXTURE_SIZE.pow(2),
                "棋盘和预览应合批绘制，而不是每个像素生成一个形状"
            );
            paint = entry.item.take().unwrap();
        }
    }

    fn projected_bounds(camera: PreviewCamera, geometry: &PreviewGeometry, rect: Rect) -> Rect {
        let mut min = pos2(f32::INFINITY, f32::INFINITY);
        let mut max = pos2(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for face in &geometry.faces {
            for corner in face.corners {
                let point = camera.project(corner, rect);
                min.x = min.x.min(point.x);
                min.y = min.y.min(point.y);
                max.x = max.x.max(point.x);
                max.y = max.y.max(point.y);
            }
        }
        Rect::from_min_max(min, max)
    }

    #[test]
    fn preview_camera_clamps_orbit_zoom_and_pan() {
        let rect = Rect::from_min_size(pos2(10., 20.), vec2(400., 300.));
        let mut camera = PreviewCamera::default();
        camera.orbit(vec2(0., 100_000.));
        assert_eq!(camera.pitch, PREVIEW_MAX_PITCH);
        camera.orbit(vec2(0., -200_000.));
        assert_eq!(camera.pitch, -PREVIEW_MAX_PITCH);
        camera.orbit(vec2(0., 1.));
        assert!(camera.pitch > -PREVIEW_MAX_PITCH);
        camera.pan_by(vec2(100_000., -100_000.), rect);
        assert_eq!(camera.pan, vec2(PREVIEW_MAX_PAN, -PREVIEW_MAX_PAN));
        camera.zoom_by(100_000., None, rect);
        assert_eq!(camera.zoom, PREVIEW_MAX_ZOOM);
        camera.zoom_by(0.000_001, None, rect);
        assert_eq!(camera.zoom, PREVIEW_MIN_ZOOM);
    }

    #[test]
    fn preview_zoom_keeps_the_point_under_the_cursor() {
        let rect = Rect::from_min_size(pos2(10., 20.), vec2(400., 300.));
        let mut camera = PreviewCamera::default();
        let point = Vec3::new(2.5, -1.5, 0.5);
        let anchor = camera.project(point, rect);
        camera.zoom_by(1.35, Some(anchor), rect);
        assert!((camera.project(point, rect) - anchor).length() < 0.05);

        let mut camera = PreviewCamera::default();
        camera.zoom_by(0.8, Some(anchor), rect);
        assert!((camera.project(point, rect) - anchor).length() < 0.05);
        assert!((camera.zoom - 0.8).abs() < 1e-5);
    }

    #[test]
    fn preview_fit_centers_visible_geometry_and_handles_empty_pixels() {
        let rect = Rect::from_min_size(pos2(20., 40.), vec2(380., 260.));
        let mut pixels = vec![[0_u8; 4]; ITEM_TEXTURE_SIZE * ITEM_TEXTURE_SIZE];
        for y in 2..12 {
            for x in 1..8 {
                pixels[y * ITEM_TEXTURE_SIZE + x] = [200, 80, 40, 255];
            }
        }
        let geometry = PreviewGeometry::from_pixels(&pixels);
        let mut camera = PreviewCamera::default();
        camera.fit(&geometry, rect);
        let bounds = projected_bounds(camera, &geometry, rect);
        assert!(bounds.min.x >= rect.left() + 10.);
        assert!(bounds.max.x <= rect.right() - 10.);
        assert!(bounds.min.y >= rect.top() + 15.);
        assert!(bounds.max.y <= rect.bottom() - 15.);
        assert!((bounds.center() - rect.center()).length() < 1.);

        let empty = PreviewGeometry::from_pixels(&vec![[0_u8; 4]; 256]);
        assert!(empty.faces.is_empty());
        camera.zoom = 5.;
        camera.pan = vec2(0.5, 0.5);
        camera.fit(&empty, rect);
        assert_eq!(camera.zoom, 1.);
        assert_eq!(camera.pan, egui::Vec2::ZERO);
    }

    #[test]
    fn preview_geometry_only_keeps_exposed_faces_and_rebuilds_after_a_pixel_edit() {
        let full = vec![[30_u8, 40, 50, 255]; 256];
        assert_eq!(
            PreviewGeometry::from_pixels(&full).faces.len(),
            2 * 256 + 4 * 16
        );
        let mut one = vec![[0_u8; 4]; 256];
        one[5 * ITEM_TEXTURE_SIZE + 6] = [200, 100, 50, 255];
        assert_eq!(PreviewGeometry::from_pixels(&one).faces.len(), 6);

        let mut paint = PaintState::default();
        let first = paint.preview_geometry(&full);
        let cached = paint.preview_geometry(&full);
        assert!(std::sync::Arc::ptr_eq(&first, &cached));
        let mut edited = full;
        edited[0][3] = 0;
        let rebuilt = paint.preview_geometry(&edited);
        assert!(!std::sync::Arc::ptr_eq(&first, &rebuilt));
        assert!(!std::sync::Arc::ptr_eq(&cached, &rebuilt));
    }

    #[test]
    fn preview_pointer_press_is_view_only_but_a_control_is_not() {
        let rect = Rect::from_min_size(pos2(100., 100.), vec2(200., 200.));
        let state = PaintState {
            preview_rect: Some(rect),
            ..Default::default()
        };
        let pointer = pos2(150., 160.);
        let ctx = Context::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(800., 600.))),
                events: vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    },
                ],
                ..Default::default()
            },
            |ctx| assert!(state.view_only_input(ctx)),
        );
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            assert!(!state.view_only_input(ctx))
        });
        let state = PaintState {
            preview_focused: true,
            ..Default::default()
        };
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::default(),
                }],
                ..Default::default()
            },
            |ctx| assert!(state.view_only_input(ctx)),
        );
    }

    #[test]
    fn preview_clicks_under_a_popup_are_not_treated_as_view_only() {
        let pointer = pos2(150., 160.);
        let rect = Rect::from_min_size(pos2(100., 100.), vec2(200., 200.));
        let ctx = Context::default();
        let raw = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(800., 600.))),
            events: vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(raw(), |ctx| {
            let background = egui::CentralPanel::default()
                .show(ctx, |ui| ui.layer_id())
                .inner;
            let state = PaintState {
                preview_rect: Some(rect),
                preview_layer: Some(background),
                ..Default::default()
            };
            assert_eq!(ctx.layer_id_at(pointer), Some(background));
            assert!(state.view_only_input(ctx));
            let overlay = egui::Area::new(egui::Id::new("item test popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(120., 120.))
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(100., 100.));
                });
            assert_eq!(ctx.layer_id_at(pointer), Some(overlay.response.layer_id));
            assert!(!state.view_only_input(ctx));
        });
    }

    #[test]
    fn narrow_item_editor_switches_between_texture_and_preview_tabs() {
        let ctx = Context::default();
        let mut entry = Entry::new(Kind::Item, "窄屏物品", "");
        let id = entry.id;
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(520., 720.))),
            ..Default::default()
        };
        let output = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                view(
                    ui,
                    &mut entry,
                    &mut false,
                    &mut false,
                    &("就绪".into(), false),
                    &[],
                    &mut None,
                    &mut None,
                    true,
                );
            });
        });
        assert!(output.shapes.len() > 20);
        let key = egui::Id::new(("item paint", id));
        let mut paint = ctx
            .data(|data| data.get_temp::<PaintState>(key))
            .expect("视图应写入物品编辑器状态");
        assert_eq!(paint.workspace, WorkspaceTab::Texture);
        assert!(paint.preview_rect.is_none());
        paint.workspace = WorkspaceTab::Preview;
        ctx.data_mut(|data| data.insert_temp(key, paint));

        let output = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                view(
                    ui,
                    &mut entry,
                    &mut false,
                    &mut false,
                    &("就绪".into(), false),
                    &[],
                    &mut None,
                    &mut None,
                    true,
                );
            });
        });
        assert!(output.shapes.len() > 20);
        let paint = ctx
            .data(|data| data.get_temp::<PaintState>(key))
            .expect("视图应写入物品编辑器状态");
        assert_eq!(paint.workspace, WorkspaceTab::Preview);
        assert!(paint.preview_rect.is_some());
    }
}
