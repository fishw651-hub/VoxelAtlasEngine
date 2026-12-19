//! 「项目文件」面板：按文件夹整理的纵向文件树，替代旧的按资源类型平铺的列表。
//!
//! 绘制阶段只读 [`Meta`]，所有增删改都先收进 [`Pending`]，等整棵树画完再统一应用，
//! 因此不会在同一个作用域里两次借用项目数据，也不需要 `unwrap`。

use super::*;
use crate::project::{
    file_label, join_path, normalize_path, numbered_path, parent_path, sanitize_segment, Entry,
    Kind, Meta,
};

/// 一行的高度。
const ROW: f32 = 23.;
/// 每一层文件夹的缩进。
const INDENT: f32 = 12.;
/// 同名文件 / 文件夹自动编号的上限，避免极端数据下死循环。
const LIMIT: u32 = 9_999;

#[derive(Default)]
pub(super) struct TreeState {
    /// 收起的文件夹路径。
    pub collapsed: std::collections::HashSet<String>,
    pub rename: Option<Edit>,
    pub new_folder: Option<String>,
    /// 新建文件夹的父路径，空字符串表示项目根目录。
    pub new_folder_parent: String,
    /// 输入栏刚打开时抢一次焦点。
    pub focus: bool,
    /// 右键“新建生物”时请求打开新建生物向导，值是目标文件夹。
    pub creature_request: Option<String>,
    /// 右键“新建剧情”或“打开剧情编辑器”时请求打开剧情编辑器。
    pub story_request: Option<Uuid>,
    pub animation_request: Option<Uuid>,
    /// Unity-style project browser location and navigation history.
    pub current_folder: String,
    pub history: Vec<String>,
    pub forward: Vec<String>,
    pub search: String,
}

pub(super) enum Edit {
    File(Uuid, String),
    Folder(String, String),
}

/// 一次交互想要做的数据修改，等整棵树画完再统一应用。
enum Pending {
    /// 选中某个文件，`None` 表示清空选中。
    Select(Option<Uuid>),
    /// 展开 / 收起文件夹。
    Toggle(String),
    /// 在指定文件夹（空字符串为根目录）里新建资源文件。
    Create(Kind, String),
    VanillaItem(String),
    /// 在指定父文件夹里新建文件夹。
    NewFolder(String),
    RenameFile(Uuid),
    RenameFolder(String),
    Copy(Uuid),
    DeleteFile(Uuid),
    DeleteFolder(String),
    /// 打开剧情编辑器并选中这个剧情节点。
    OpenStory(Uuid),
    OpenAnimation(Uuid),
    SetDefaultGraph(Uuid),
}

/// 绘制期间用到的只读快照。
struct View<'a> {
    meta: &'a Meta,
    folders: &'a [String],
}

/// 绘制文件树。返回 `true` 表示项目数据发生了变化（新建 / 删除 / 重命名 / 复制），
/// 调用方据此把文档标记为已修改。
pub(super) fn file_tree(
    ui: &mut Ui,
    meta: &mut Meta,
    state: &mut TreeState,
    selection: &mut Option<Uuid>,
) -> bool {
    let mut pending: Option<Pending> = None;
    let folders = folder_paths(meta);
    if !state.current_folder.is_empty()
        && !folders.iter().any(|folder| *folder == state.current_folder)
    {
        state.current_folder.clear();
        state.history.clear();
        state.forward.clear();
    }
    header(ui, meta, folders.len(), &mut pending, state);
    let mut changed = edit_bars(ui, meta, state);

    let current = *selection;
    let view = View {
        meta: &*meta,
        folders: folders.as_slice(),
    };
    browser(ui, &view, current, &mut pending, state);

    if let Some(action) = pending {
        changed |= apply(meta, state, selection, action);
    }
    changed
}

fn header(
    ui: &mut Ui,
    meta: &Meta,
    folders: usize,
    pending: &mut Option<Pending>,
    state: &mut TreeState,
) {
    let files = meta
        .entries
        .iter()
        .filter(|entry| entry.kind != Kind::Text)
        .count();
    let current_folder = state.current_folder.clone();
    ui.horizontal(|ui| {
        heading(ui, "项目文件", 15.);
        ui.label(
            RichText::new(format!("{files} 个文件 · {folders} 个文件夹"))
                .size(11.)
                .color(MUTED),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.menu_button(RichText::new("+  新建").size(12.).color(GREEN), |ui| {
                for kind in Kind::ALL {
                    if kind == Kind::Item {
                        item_menu(ui, &current_folder, pending);
                        continue;
                    }
                    if ui.button(kind.label()).on_hover_text(kind.hint()).clicked() {
                        *pending = Some(Pending::Create(kind, current_folder.clone()));
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button("新建文件夹").clicked() {
                    *pending = Some(Pending::NewFolder(current_folder.clone()));
                    ui.close_menu();
                }
            });
        });
    });
    ui.add_space(2.);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!state.history.is_empty(), egui::Button::new("←"))
            .on_hover_text("后退")
            .clicked()
        {
            if let Some(previous) = state.history.pop() {
                state.forward.push(state.current_folder.clone());
                state.current_folder = previous;
            }
        }
        if ui
            .add_enabled(!state.forward.is_empty(), egui::Button::new("→"))
            .on_hover_text("前进")
            .clicked()
        {
            if let Some(next) = state.forward.pop() {
                state.history.push(state.current_folder.clone());
                state.current_folder = next;
            }
        }
        if ui
            .add_enabled(!state.current_folder.is_empty(), egui::Button::new("↑"))
            .on_hover_text("上一级")
            .clicked()
        {
            browse_to(state, parent_path(&state.current_folder).to_owned());
        }
        ui.separator();
        let mut breadcrumb = None;
        if ui
            .selectable_label(state.current_folder.is_empty(), "项目")
            .clicked()
        {
            breadcrumb = Some(String::new());
        }
        let mut path = String::new();
        for part in state
            .current_folder
            .split('/')
            .filter(|part| !part.is_empty())
        {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(part);
            ui.label(RichText::new("/").color(MUTED));
            if ui
                .selectable_label(state.current_folder == path, part)
                .clicked()
            {
                breadcrumb = Some(path.clone());
            }
        }
        if let Some(target) = breadcrumb {
            browse_to(state, target);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("搜索整个项目")
                    .desired_width(180.),
            );
        });
    });
    ui.add_space(3.);
}

fn browse_to(state: &mut TreeState, target: String) {
    if state.current_folder == target {
        return;
    }
    state.history.push(state.current_folder.clone());
    state.current_folder = target;
    state.forward.clear();
}

enum Tile {
    Folder(String),
    File(Uuid, Kind, String),
}

fn browser(
    ui: &mut Ui,
    view: &View<'_>,
    selected: Option<Uuid>,
    pending: &mut Option<Pending>,
    state: &mut TreeState,
) {
    egui::SidePanel::left("project folder navigation")
        .exact_width(154.)
        .frame(
            Frame::new()
                .fill(INSET)
                .inner_margin(Margin::symmetric(6, 4)),
        )
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("project folder navigation scroll")
                .show(ui, |ui| {
                    if ui
                        .selectable_label(state.current_folder.is_empty(), "▣  项目")
                        .clicked()
                    {
                        browse_to(state, String::new());
                    }
                    for folder in view.folders {
                        let depth = folder.matches('/').count();
                        ui.add_space((depth as f32 * 2.).min(8.));
                        let label =
                            format!("　{}{}", "  ".repeat(depth.min(5)), file_label(folder));
                        if ui
                            .selectable_label(state.current_folder == *folder, label)
                            .on_hover_text(folder)
                            .clicked()
                        {
                            browse_to(state, folder.clone());
                        }
                    }
                });
        });
    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(PANEL)
                .inner_margin(Margin::symmetric(8, 4)),
        )
        .show_inside(ui, |ui| {
            let searching = !state.search.trim().is_empty();
            let needle = state.search.trim().to_lowercase();
            let mut tiles = Vec::new();
            if searching {
                for entry in &view.meta.entries {
                    if entry.kind == Kind::Text {
                        continue;
                    }
                    let haystack = format!("{} {} {}", entry.name, entry.identifier, entry.path)
                        .to_lowercase();
                    if haystack.contains(&needle) {
                        tiles.push(Tile::File(entry.id, entry.kind, entry.path.clone()));
                    }
                }
            } else {
                for folder in view.folders {
                    if parent_path(folder) == state.current_folder {
                        tiles.push(Tile::Folder(folder.clone()));
                    }
                }
                for entry in &view.meta.entries {
                    if entry.kind != Kind::Text && parent_path(&entry.path) == state.current_folder
                    {
                        tiles.push(Tile::File(entry.id, entry.kind, entry.path.clone()));
                    }
                }
            }
            egui::ScrollArea::both()
                .id_salt("project desktop asset grid")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if tiles.is_empty() {
                        empty_state_message(
                            ui,
                            if searching {
                                "没有匹配的项目文件"
                            } else {
                                "这个文件夹还是空的"
                            },
                        );
                        return;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 4.);
                        for tile in tiles {
                            match &tile {
                                Tile::Folder(path) => {
                                    let response =
                                        asset_tile(ui, "▣", file_label(path), 0, false, false);
                                    if response.double_clicked() || response.clicked() {
                                        if response.double_clicked() {
                                            browse_to(state, path.clone());
                                        }
                                    }
                                    response.context_menu(|ui| {
                                        folder_menu(ui, path, pending);
                                        if state.current_folder != *path
                                            && ui.button("设为当前文件夹").clicked()
                                        {
                                            browse_to(state, path.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                                Tile::File(id, kind, path) => {
                                    let is_default = *kind == Kind::Script
                                        && state_default_graph(view.meta) == Some(*id);
                                    let response = asset_tile(
                                        ui,
                                        kind.icon(),
                                        file_label(path),
                                        0,
                                        selected == Some(*id),
                                        is_default,
                                    );
                                    response.clone().on_hover_text(format!(
                                        "{} · {}\n{}",
                                        file_label(path),
                                        kind.label(),
                                        path
                                    ));
                                    if response.clicked() || response.double_clicked() {
                                        *pending = Some(Pending::Select(Some(*id)));
                                    }
                                    response.context_menu(|ui| {
                                        if ui.button("打开").clicked() {
                                            *pending = Some(Pending::Select(Some(*id)));
                                            ui.close_menu();
                                        }
                                        if *kind == Kind::Script
                                            && state_default_graph(view.meta) != Some(*id)
                                            && ui.button("设为默认逻辑图").clicked()
                                        {
                                            *pending = Some(Pending::SetDefaultGraph(*id));
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        file_menu(ui, *id, *kind, pending);
                                    });
                                }
                            }
                        }
                    });
                });
        });
}

fn state_default_graph(meta: &Meta) -> Option<Uuid> {
    meta.default_graph
}

fn asset_tile(
    ui: &mut Ui,
    icon: &str,
    name: &str,
    _unused: u8,
    selected: bool,
    emphasized: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(104., 91.), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        widgets::ACCENT_SOFT
    } else if hovered {
        CONTROL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect(
        rect,
        6.,
        fill,
        Stroke::new(
            if selected { 1.2_f32 } else { 0.0_f32 },
            if selected {
                GREEN
            } else {
                Color32::TRANSPARENT
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center_top() + vec2(0., 27.),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(34.),
        if selected || emphasized { GREEN } else { TEXT },
    );
    let mut label: String = name.chars().take(12).collect();
    if name.chars().count() > 12 {
        label.push('…');
    }
    ui.painter().text(
        rect.center_bottom() - vec2(0., 17.),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        TEXT,
    );
    response
}

fn empty_state_message(ui: &mut Ui, text: &str) {
    ui.add_space(30.);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).size(12.).color(MUTED));
        ui.label(
            RichText::new("在空白处右键可新建文件或文件夹")
                .size(11.)
                .color(MUTED),
        );
    });
}

fn root_menu(ui: &mut Ui, pending: &mut Option<Pending>) {
    for kind in Kind::ALL {
        if kind == Kind::Item {
            item_menu(ui, "", pending);
            continue;
        }
        if ui.button(format!("新建{}", kind.label())).clicked() {
            *pending = Some(Pending::Create(kind, String::new()));
            ui.close_menu();
        }
    }
    ui.separator();
    if ui.button("新建文件夹").clicked() {
        *pending = Some(Pending::NewFolder(String::new()));
        ui.close_menu();
    }
}

fn folder_menu(ui: &mut Ui, folder: &str, pending: &mut Option<Pending>) {
    for kind in Kind::ALL {
        if kind == Kind::Item {
            item_menu(ui, folder, pending);
            continue;
        }
        if ui.button(format!("新建{}", kind.label())).clicked() {
            *pending = Some(Pending::Create(kind, folder.to_owned()));
            ui.close_menu();
        }
    }
    ui.separator();
    if ui.button("在此新建文件夹").clicked() {
        *pending = Some(Pending::NewFolder(folder.to_owned()));
        ui.close_menu();
    }
    if ui.button("重命名文件夹").clicked() {
        *pending = Some(Pending::RenameFolder(folder.to_owned()));
        ui.close_menu();
    }
    if ui
        .button(RichText::new("删除文件夹（含内容）").color(RED))
        .clicked()
    {
        *pending = Some(Pending::DeleteFolder(folder.to_owned()));
        ui.close_menu();
    }
}

fn file_menu(ui: &mut Ui, id: Uuid, kind: Kind, pending: &mut Option<Pending>) {
    if kind == Kind::Dialogue && ui.button("打开剧情编辑器").clicked() {
        *pending = Some(Pending::OpenStory(id));
        ui.close_menu();
    }
    if ui.button("重命名").clicked() {
        *pending = Some(Pending::RenameFile(id));
        ui.close_menu();
    }
    if ui.button("复制文件").clicked() {
        *pending = Some(Pending::Copy(id));
        ui.close_menu();
    }
    ui.separator();
    if ui.button(RichText::new("删除文件").color(RED)).clicked() {
        *pending = Some(Pending::DeleteFile(id));
        ui.close_menu();
    }
}

/// 重命名 / 新建文件夹的输入栏，返回 `Some(true)` 表示确定、`Some(false)` 表示取消。
fn edit_bars(ui: &mut Ui, meta: &mut Meta, state: &mut TreeState) -> bool {
    let mut changed = false;
    let mut rename_action = None;
    {
        let TreeState { rename, focus, .. } = state;
        if let Some(edit) = rename.as_mut() {
            let (title, buffer) = match edit {
                Edit::File(_, buffer) => ("重命名文件", buffer),
                Edit::Folder(_, buffer) => ("重命名文件夹", buffer),
            };
            rename_action = edit_bar(
                ui,
                ui.id().with("project rename bar"),
                title,
                "输入新名称，可带 .mcfunction / .json 扩展名",
                buffer,
                focus,
            );
        }
    }
    match rename_action {
        Some(true) => {
            if let Some(edit) = state.rename.take() {
                changed |= commit_rename(meta, state, edit);
            }
        }
        Some(false) => state.rename = None,
        None => {}
    }

    let mut folder_action = None;
    {
        let TreeState {
            new_folder, focus, ..
        } = state;
        if let Some(buffer) = new_folder.as_mut() {
            folder_action = edit_bar(
                ui,
                ui.id().with("project new folder bar"),
                "新建文件夹",
                "文件夹名称",
                buffer,
                focus,
            );
        }
    }
    if let Some(confirm) = folder_action {
        if confirm {
            let parent = state.new_folder_parent.clone();
            if let Some(buffer) = state.new_folder.take() {
                if let Some(path) = add_folder(meta, &parent, &buffer) {
                    reveal(state, &path);
                    changed = true;
                }
            }
        } else {
            state.new_folder = None;
        }
    }
    changed
}

fn edit_bar(
    ui: &mut Ui,
    id: egui::Id,
    title: &str,
    hint: &str,
    buffer: &mut String,
    focus: &mut bool,
) -> Option<bool> {
    let mut result = None;
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(6.)
        .inner_margin(Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(11.5).color(MUTED));
                let response = ui.add(
                    egui::TextEdit::singleline(buffer)
                        .id(id)
                        .desired_width(260.)
                        .background_color(INSET)
                        .text_color(TEXT)
                        .hint_text(hint),
                );
                if *focus {
                    response.request_focus();
                    *focus = false;
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                if enter && (response.has_focus() || response.lost_focus()) {
                    result = Some(true);
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    result = Some(false);
                }
                if bar_button(ui, "确定", GREEN).clicked() {
                    result = Some(true);
                }
                if bar_button(ui, "取消", MUTED).clicked() {
                    result = Some(false);
                }
            });
        });
    ui.add_space(6.);
    result
}

fn bar_button(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(12.).color(color))
            .min_size(vec2(44., 22.))
            .corner_radius(5.)
            .fill(CONTROL)
            .stroke(Stroke::new(1_f32, LINE)),
    )
}

fn folder_paths(meta: &Meta) -> Vec<String> {
    let mut list: Vec<String> = meta
        .folders
        .iter()
        .map(|folder| normalize_path(folder))
        .filter(|folder| !folder.is_empty())
        .collect();
    for entry in &meta.entries {
        let path = normalize_path(&entry.path);
        let mut parent = parent_path(&path).to_owned();
        while !parent.is_empty() {
            list.push(parent.clone());
            parent = parent_path(&parent).to_owned();
        }
    }
    let files: std::collections::HashSet<String> = meta
        .entries
        .iter()
        .map(|entry| normalize_path(&entry.path).to_lowercase())
        .collect();
    let mut seen = std::collections::HashSet::new();
    list.retain(|folder| {
        !files.contains(&folder.to_lowercase()) && seen.insert(folder.to_lowercase())
    });
    list
}

fn tree_rows(
    ui: &mut Ui,
    view: &View<'_>,
    selection: Option<Uuid>,
    pending: &mut Option<Pending>,
    parent: &str,
    depth: usize,
) {
    let mut dirs: Vec<&String> = view
        .folders
        .iter()
        .filter(|folder| parent_path(folder.as_str()) == parent)
        .collect();
    dirs.sort_by_cached_key(|folder| file_label(folder.as_str()).to_lowercase());
    let mut files: Vec<&Entry> = view
        .meta
        .entries
        .iter()
        .filter(|entry| parent_path(&entry.path) == parent)
        .collect();
    files.sort_by_cached_key(|entry| file_label(&entry.path).to_lowercase());

    for folder in dirs {
        let path = folder.as_str();
        let open = true;
        let count = view
            .meta
            .entries
            .iter()
            .filter(|entry| inside(&entry.path, path))
            .count();
        folder_row(ui, path, depth, count, open, pending);
        if open {
            tree_rows(ui, view, selection, pending, path, depth + 1);
        }
    }
    for entry in files {
        let selected = selection == Some(entry.id);
        file_row(ui, entry, depth, selected, pending);
    }
}

fn folder_row(
    ui: &mut Ui,
    folder: &str,
    depth: usize,
    count: usize,
    open: bool,
    pending: &mut Option<Pending>,
) {
    let width = ui.available_width().max(48.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), egui::Sense::hover());
    let response = ui
        .interact(
            rect,
            ui.id().with(("project folder", folder)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let paint = ui.painter_at(rect);
    if response.hovered() {
        paint.rect_filled(rect.shrink2(vec2(0., 1.)), 5., CONTROL_HOVER);
    }
    let center = rect.center().y;
    let left = rect.left() + 8. + INDENT * depth as f32;
    // 自绘展开箭头，避免字体缺少 ▾ / ▸ 时出现方块。
    let arrow = if open {
        vec![
            egui::pos2(left, center - 2.5),
            egui::pos2(left + 8., center - 2.5),
            egui::pos2(left + 4., center + 2.5),
        ]
    } else {
        vec![
            egui::pos2(left + 1., center - 4.),
            egui::pos2(left + 1., center + 4.),
            egui::pos2(left + 6., center),
        ]
    };
    paint.add(egui::Shape::convex_polygon(
        arrow,
        if open { TEXT } else { MUTED },
        egui::Stroke::NONE,
    ));
    paint.text(
        pos2(left + 13., center),
        Align2::LEFT_CENTER,
        "▣",
        FontId::proportional(11.),
        GREEN,
    );
    let label_x = left + 28.;
    let right = rect.right() - 9.;
    let count_text = count.to_string();
    paint.text(
        pos2(right, center),
        Align2::RIGHT_CENTER,
        &count_text,
        FontId::proportional(10.5),
        MUTED,
    );
    let limit = right - text_width(&paint, &count_text, 10.5) - 8. - label_x;
    paint.text(
        pos2(label_x, center),
        Align2::LEFT_CENTER,
        elide(&paint, file_label(folder), 12.5, limit),
        FontId::proportional(12.5),
        TEXT,
    );
    if response.clicked() {
        *pending = Some(Pending::Toggle(folder.to_owned()));
    }
    response.context_menu(|ui| folder_menu(ui, folder, pending));
}

fn file_row(
    ui: &mut Ui,
    entry: &Entry,
    depth: usize,
    selected: bool,
    pending: &mut Option<Pending>,
) {
    let width = ui.available_width().max(48.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), egui::Sense::hover());
    let response = ui
        .interact(
            rect,
            ui.id().with(("project file", entry.id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let paint = ui.painter_at(rect);
    if selected {
        paint.rect_filled(rect.shrink2(vec2(0., 1.)), 5., SELECTED);
        paint.rect_filled(
            Rect::from_min_size(pos2(rect.left() + 1., rect.top() + 3.), vec2(2., ROW - 6.)),
            1.,
            GREEN,
        );
    } else if response.hovered() {
        paint.rect_filled(rect.shrink2(vec2(0., 1.)), 5., CONTROL_HOVER);
    }
    let center = rect.center().y;
    let left = rect.left() + 8. + INDENT * depth as f32;
    paint.text(
        pos2(left, center),
        Align2::LEFT_CENTER,
        entry.kind.icon(),
        FontId::proportional(10.5),
        kind_color(entry.kind),
    );
    let label_x = left + 14.;
    let right = rect.right() - 9.;
    let kind_label = entry.kind.label();
    paint.text(
        pos2(right, center),
        Align2::RIGHT_CENTER,
        kind_label,
        FontId::proportional(10.5),
        MUTED,
    );
    let limit = right - text_width(&paint, kind_label, 10.5) - 8. - label_x;
    paint.text(
        pos2(label_x, center),
        Align2::LEFT_CENTER,
        elide(&paint, file_label(&entry.path), 12.5, limit),
        FontId::proportional(12.5),
        if selected { GREEN } else { TEXT },
    );
    if entry.kind == Kind::Animation && response.double_clicked() {
        *pending = Some(Pending::OpenAnimation(entry.id));
    } else if response.clicked() {
        *pending = Some(Pending::Select(Some(entry.id)));
    }
    response.context_menu(|ui| file_menu(ui, entry.id, entry.kind, pending));
}

fn empty(ui: &mut Ui, pending: &mut Option<Pending>) {
    let response = Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(7.)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.label(
                RichText::new("还没有资源文件，右键或点“新建”开始。")
                    .size(12.)
                    .color(MUTED),
            );
        })
        .response;
    ui.interact(
        response.rect,
        ui.id().with("project file tree empty"),
        egui::Sense::click(),
    )
    .context_menu(|ui| root_menu(ui, pending));
}

/// 黑色主题里所有资源图标统一用中性色，靠字形和文字区分类型。
fn kind_color(_kind: Kind) -> Color32 {
    MUTED
}

fn text_width(paint: &egui::Painter, text: &str, size: f32) -> f32 {
    paint
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), MUTED)
        .size()
        .x
}

/// 超出宽度时截成省略号，避免标签压到右侧的类型 / 数量标记上。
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

fn item_menu(ui: &mut Ui, folder: &str, pending: &mut Option<Pending>) {
    if ui.button("添加原版物品").clicked() {
        *pending = Some(Pending::VanillaItem(folder.to_owned()));
        ui.close_menu();
    }
    if ui.button("添加自定义物品").clicked() {
        *pending = Some(Pending::Create(Kind::Item, folder.to_owned()));
        ui.close_menu();
    }
}

fn apply(
    meta: &mut Meta,
    state: &mut TreeState,
    selection: &mut Option<Uuid>,
    action: Pending,
) -> bool {
    match action {
        Pending::Select(id) => {
            *selection = id;
            false
        }
        Pending::Toggle(folder) => {
            if !state.collapsed.remove(&folder) {
                state.collapsed.insert(folder);
            }
            false
        }
        Pending::Create(kind, folder) => {
            // 生物要先选人形 / 动物和皮肤，交给向导处理。
            if kind == Kind::Creature {
                state.creature_request = Some(folder);
                return false;
            }
            let Some(id) = create(meta, kind, &folder) else {
                return false;
            };
            *selection = Some(id);
            reveal(state, &folder);
            if kind == Kind::Dialogue {
                state.story_request = Some(id);
            }
            true
        }
        Pending::VanillaItem(folder) => {
            let Some(id) = create(meta, Kind::Item, &folder) else {
                return false;
            };
            let entry = meta.entry_mut(id).expect("已创建物品");
            entry
                .item
                .get_or_insert_with(project::ItemConfig::default)
                .vanilla = Some(project::VanillaItem {
                base: "minecraft:stick".into(),
                ..Default::default()
            });
            *selection = Some(id);
            reveal(state, &folder);
            true
        }
        Pending::OpenStory(id) => {
            *selection = Some(id);
            state.story_request = Some(id);
            false
        }
        Pending::OpenAnimation(id) => {
            *selection = Some(id);
            state.animation_request = Some(id);
            false
        }
        Pending::SetDefaultGraph(id) => {
            if meta
                .entry(id)
                .is_some_and(|entry| entry.kind == Kind::Script)
            {
                meta.default_graph = Some(id);
                true
            } else {
                false
            }
        }
        Pending::NewFolder(parent) => {
            state.rename = None;
            state.new_folder_parent = parent;
            state.new_folder = Some(String::new());
            state.focus = true;
            false
        }
        Pending::RenameFile(id) => {
            let Some(entry) = meta.entry(id) else {
                return false;
            };
            state.new_folder = None;
            state.rename = Some(Edit::File(id, file_label(&entry.path).to_owned()));
            state.focus = true;
            false
        }
        Pending::RenameFolder(folder) => {
            if folder.is_empty() {
                return false;
            }
            let label = file_label(&folder).to_owned();
            state.new_folder = None;
            state.rename = Some(Edit::Folder(folder, label));
            state.focus = true;
            false
        }
        Pending::Copy(id) => match copy(meta, id) {
            Some(id) => {
                *selection = Some(id);
                true
            }
            None => false,
        },
        Pending::DeleteFile(id) => {
            let Some(index) = meta.entry_index(id) else {
                return false;
            };
            meta.entries.remove(index);
            if selection.is_some_and(|current| current == id) {
                *selection = None;
            }
            let editing = match &state.rename {
                Some(Edit::File(active, _)) => *active == id,
                _ => false,
            };
            if editing {
                state.rename = None;
            }
            release(meta, &[id]);
            if meta.default_graph == Some(id) || meta.default_graph().is_none() {
                meta.default_graph = None;
                meta.ensure_default_graph();
            }
            true
        }
        Pending::DeleteFolder(folder) => {
            let target = normalize_path(&folder);
            if target.is_empty() {
                return false;
            }
            let removed: Vec<Uuid> = meta
                .entries
                .iter()
                .filter(|entry| inside(&entry.path, &target))
                .map(|entry| entry.id)
                .collect();
            let before = meta.entries.len() + meta.folders.len();
            meta.entries.retain(|entry| !inside(&entry.path, &target));
            meta.folders.retain(|other| !inside(other, &target));
            state.collapsed.retain(|other| !inside(other, &target));
            if selection.is_some_and(|current| removed.contains(&current)) {
                *selection = None;
            }
            let editing = match &state.rename {
                Some(Edit::Folder(active, _)) => inside(active, &target),
                _ => false,
            };
            if editing {
                state.rename = None;
            }
            if state.new_folder.is_some() && inside(&state.new_folder_parent, &target) {
                state.new_folder = None;
            }
            release(meta, &removed);
            if meta.default_graph().is_none()
                || meta
                    .default_graph
                    .is_some_and(|graph| removed.contains(&graph))
            {
                meta.default_graph = None;
                meta.ensure_default_graph();
            }
            !removed.is_empty() || meta.entries.len() + meta.folders.len() != before
        }
    }
}

fn default_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Block => "新建方块",
        Kind::Item => "新建物品",
        Kind::Creature => "新建生物",
        Kind::Animation => "新建动画",
        Kind::Dialogue => "新建剧情",
        Kind::Region => "新建区域",
        Kind::Script => "新建逻辑图",
        Kind::Text => "新建数据文件",
    }
}

/// 在 `folder`（空字符串为根目录）里新建一个资源文件，成功后返回新文件的 ID。
fn create(meta: &mut Meta, kind: Kind, folder: &str) -> Option<Uuid> {
    let folder = normalize_path(folder);
    let base = default_name(kind);
    let mut name = base.to_owned();
    let mut number = 2;
    while path_used(meta, &join_path(&folder, &sanitize_segment(&name))) {
        if number > LIMIT {
            return None;
        }
        name = format!("{base} {number}");
        number += 1;
    }
    let identifier = match kind {
        Kind::Block => "minecraft:stone",
        Kind::Creature => "minecraft:pig",
        _ => "",
    };
    let mut entry = Entry::new(kind, name.clone(), identifier);
    entry.path = join_path(&folder, &sanitize_segment(&name));
    if kind == Kind::Text {
        let short: String = entry.id.simple().to_string().chars().take(8).collect();
        entry.identifier = format!("functions/{short}.mcfunction");
    }
    let id = entry.id;
    meta.entries.push(entry);
    meta.normalize();
    Some(id)
}

/// 复制一个文件，路径自动加编号，成功后返回副本的 ID。
fn copy(meta: &mut Meta, id: Uuid) -> Option<Uuid> {
    let mut entry = meta.entries.iter().find(|entry| entry.id == id)?.clone();
    entry.name = format!("{} 副本", entry.name);
    let base = entry.path.clone();
    let mut number = 2;
    loop {
        entry.path = numbered_path(&base, number);
        if !path_used(meta, &entry.path) {
            break;
        }
        if number > LIMIT {
            break;
        }
        number += 1;
    }
    entry.id = Uuid::new_v4();
    for preset in &mut entry.animation_presets {
        preset.id = Uuid::new_v4();
        if let Some(timeline) = &mut preset.animation.timeline {
            for track in &mut timeline.tracks {
                track.subject.remap_entry(id, entry.id);
            }
        }
    }
    if entry.kind == Kind::Item {
        entry.identifier.clear();
    }
    if entry.kind == Kind::Text {
        // 副本不能写回同一个数据包路径，否则保存时会报路径冲突。
        let short: String = entry.id.simple().to_string().chars().take(8).collect();
        entry.identifier = format!("functions/{short}.mcfunction");
    }
    if entry.kind == Kind::Script {
        // A bound block trigger belongs to one placed block. Copying the graph
        // must not make that block fire the same event twice.
        entry
            .logic
            .nodes
            .retain(|node| node.kind != project::LogicKind::BlockEvent);
    }
    let id = entry.id;
    meta.entries.push(entry);
    meta.normalize();
    Some(id)
}

fn commit_rename(meta: &mut Meta, state: &mut TreeState, edit: Edit) -> bool {
    match edit {
        Edit::File(id, buffer) => rename_file(meta, id, &buffer),
        Edit::Folder(path, buffer) => match rename_folder(meta, &path, &buffer) {
            Some((old, new)) => {
                let rebased: std::collections::HashSet<String> = state
                    .collapsed
                    .iter()
                    .map(|folder| rebase(folder, &old, &new))
                    .collect();
                state.collapsed = rebased;
                state.current_folder = rebase(&state.current_folder, &old, &new);
                state.history = state
                    .history
                    .iter()
                    .map(|folder| rebase(folder, &old, &new))
                    .collect();
                state.forward = state
                    .forward
                    .iter()
                    .map(|folder| rebase(folder, &old, &new))
                    .collect();
                true
            }
            None => false,
        },
    }
}

fn rename_file(meta: &mut Meta, id: Uuid, buffer: &str) -> bool {
    if project::plain(buffer).trim().is_empty() {
        return false;
    }
    let segment = sanitize_segment(buffer);
    let Some(index) = meta.entry_index(id) else {
        return false;
    };
    let parent = parent_path(&meta.entries[index].path).to_owned();
    let old_label = file_label(&meta.entries[index].path).to_owned();
    let derived_name = sanitize_segment(&project::plain(&meta.entries[index].name)) == old_label;
    let mut path = join_path(&parent, &segment);
    if meta.entries[index].path == path {
        return false;
    }
    let mut number = 2;
    while path_used_by_other(meta, &path, id) {
        if number > LIMIT {
            return false;
        }
        path = numbered_path(&join_path(&parent, &segment), number);
        number += 1;
    }
    meta.entries[index].path = path;
    if derived_name {
        meta.entries[index].name = project::plain(&segment);
    }
    true
}

/// 重命名文件夹及其所有子项，返回（旧路径，新路径）。
fn rename_folder(meta: &mut Meta, path: &str, buffer: &str) -> Option<(String, String)> {
    if project::plain(buffer).trim().is_empty() {
        return None;
    }
    let old = normalize_path(path);
    if old.is_empty() {
        return None;
    }
    let segment = sanitize_segment(buffer);
    let parent = parent_path(&old).to_owned();
    let mut target = join_path(&parent, &segment);
    let mut number = 2;
    while folder_taken(meta, &target, &old) {
        if number > LIMIT {
            return None;
        }
        target = numbered_path(&join_path(&parent, &segment), number);
        number += 1;
    }
    if target == old {
        return None;
    }
    let folders: Vec<String> = meta
        .folders
        .iter()
        .map(|folder| rebase(folder, &old, &target))
        .collect();
    meta.folders = folders;
    for entry in &mut meta.entries {
        entry.path = rebase(&entry.path, &old, &target);
    }
    meta.normalize();
    Some((old, target))
}

fn add_folder(meta: &mut Meta, parent: &str, buffer: &str) -> Option<String> {
    if project::plain(buffer).trim().is_empty() {
        return None;
    }
    let parent = normalize_path(parent);
    let segment = sanitize_segment(buffer);
    let mut path = join_path(&parent, &segment);
    let mut number = 2;
    while path_used(meta, &path) {
        if number > LIMIT {
            return None;
        }
        path = numbered_path(&join_path(&parent, &segment), number);
        number += 1;
    }
    meta.folders.push(path.clone());
    meta.normalize();
    Some(path)
}

/// 清理指向已删除文件的各种引用，避免保存时校验失败。
fn release(meta: &mut Meta, removed: &[Uuid]) {
    meta.forget(removed);
}

/// 展开 `folder` 及其所有父文件夹，让新建的文件可见。
fn reveal(state: &mut TreeState, folder: &str) {
    let mut path = normalize_path(folder);
    while !path.is_empty() {
        state.collapsed.remove(&path);
        path = parent_path(&path).to_owned();
    }
}

/// `path` 是否等于 `folder` 或位于 `folder` 之下。
fn inside(path: &str, folder: &str) -> bool {
    path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// 把 `old` 及其子路径换成 `new` 下的对应路径。
fn rebase(path: &str, old: &str, new: &str) -> String {
    if path == old {
        return new.to_owned();
    }
    let prefix = format!("{old}/");
    match path.strip_prefix(&prefix) {
        Some(rest) if !rest.is_empty() => join_path(new, rest),
        _ => path.to_owned(),
    }
}

fn path_used(meta: &Meta, path: &str) -> bool {
    let key = path.to_lowercase();
    meta.entries
        .iter()
        .any(|entry| entry.path.to_lowercase() == key)
        || meta
            .folders
            .iter()
            .any(|folder| folder.to_lowercase() == key)
}

fn path_used_by_other(meta: &Meta, path: &str, ignore: Uuid) -> bool {
    let key = path.to_lowercase();
    meta.entries
        .iter()
        .any(|entry| entry.id != ignore && entry.path.to_lowercase() == key)
        || meta
            .folders
            .iter()
            .any(|folder| folder.to_lowercase() == key)
}

fn folder_taken(meta: &Meta, path: &str, old: &str) -> bool {
    let key = path.to_lowercase();
    if key == old.to_lowercase() {
        return false;
    }
    meta.folders
        .iter()
        .any(|folder| folder.to_lowercase() == key)
        || meta
            .entries
            .iter()
            .any(|entry| entry.path.to_lowercase() == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_navigation_keeps_history_and_clears_forward() {
        let mut state = TreeState::default();
        browse_to(&mut state, "方块".into());
        browse_to(&mut state, "方块/机关".into());
        assert_eq!(state.current_folder, "方块/机关");
        assert_eq!(state.history, vec!["".to_owned(), "方块".to_owned()]);
        state.current_folder = state.history.pop().unwrap();
        state.forward.push("方块/机关".into());
        browse_to(&mut state, "物品".into());
        assert_eq!(state.current_folder, "物品");
        assert!(state.forward.is_empty());
        assert_eq!(state.history.last().map(String::as_str), Some("方块"));
    }
}
