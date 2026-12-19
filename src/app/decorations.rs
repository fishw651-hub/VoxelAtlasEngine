use super::actions::field;
use super::*;
use crate::project::{Decoration, DecorationContent, Face, PAINTINGS};
use anyhow::Context as _;

pub(super) fn is_sign(state: &str) -> bool {
    minecraft::block_name(state).ends_with("_sign")
}

pub(super) fn menu(ui: &mut Ui, editor: &mut Editor, support: Pos, target: Option<Pos>) -> bool {
    let state = minecraft::block_name(editor.doc.world.block(support)).to_owned();
    if is_sign(&state) && ui.button("编辑告示牌文字").clicked() {
        begin_sign(editor, support);
        return true;
    }
    let existing: Vec<_> = editor
        .doc
        .meta
        .decorations
        .iter()
        .filter(|decoration| decoration.face.is_some() && decoration.support() == support)
        .map(|decoration| {
            (
                decoration.id,
                decoration.content.label(),
                decoration.position,
            )
        })
        .collect();
    for (id, label, [x, y, z]) in &existing {
        if ui.button(format!("编辑{label} · {x} {y} {z}")).clicked() {
            select(editor, *id);
            return true;
        }
    }
    let Some((target, face)) =
        target.and_then(|pos| Face::between(support, pos).map(|face| (pos, face)))
    else {
        return false;
    };
    if !editor.doc.world.in_area(target)
        || !minecraft::is_air(editor.doc.world.block(target))
        || existing.iter().any(|(_, _, position)| *position == target)
    {
        return false;
    }
    if ui.button("放置物品展示框").clicked() {
        let _ = place_frame(editor, support, target);
        return true;
    }
    if face.painting().is_some() {
        if ui.button("挂原版画").clicked() {
            if let Err(error) = place_painting(editor, support, target) {
                editor.status = (error.to_string(), true);
            }
            return true;
        }
        if ui.button("上传图片并挂地图画").clicked() {
            match pick_image() {
                Ok(Some(colors)) => add(
                    editor,
                    target,
                    Some(face),
                    DecorationContent::MapArt { colors },
                ),
                Ok(None) => {}
                Err(error) => editor.status = (format!("无法导入地图画：{error:#}"), true),
            }
            return true;
        }
    }
    false
}

/// Selecting a sign in the viewport opens its four lines directly in the
/// inspector. An untouched sign does not create a decoration record.
pub(super) fn begin_sign(editor: &mut Editor, support: Pos) {
    let state = minecraft::block_name(editor.doc.world.block(support)).to_owned();
    editor.sign_lines = match editor.doc.world.sign_lines(support) {
        Ok(lines) => lines,
        Err(error) => {
            editor.status = (format!("无法读取告示牌文字：{error:#}"), true);
            return;
        }
    };
    let exists = editor
        .doc
        .meta
        .decorations
        .iter()
        .any(|decoration| decoration.position == support && decoration.face.is_none());
    if exists {
        editor.sign_draft = None;
    } else {
        let id = Uuid::new_v4();
        editor.sign_draft = Some(Decoration {
            id,
            position: support,
            face: None,
            content: DecorationContent::Sign {
                block: state,
                lines: Default::default(),
            },
        });
    }
    editor.selection = None;
    editor.binding_selection = None;
    editor.decoration_selection = None;
    editor.block_selection = Some(support);
    editor.status = ("在右侧操作栏编辑告示牌文字".into(), false);
}

/// Sign text is the second layer of the block inspector. It shares the lazy
/// decoration record with the old decoration panel, so merely selecting a sign
/// never creates project data.
pub(super) fn sign_section(ui: &mut Ui, editor: &mut Editor, support: Pos) -> bool {
    let index = editor
        .doc
        .meta
        .decorations
        .iter()
        .position(|decoration| decoration.position == support && decoration.face.is_none());
    let Some(id) = index
        .map(|index| editor.doc.meta.decorations[index].id)
        .or_else(|| editor.sign_draft.as_ref().map(|draft| draft.id))
    else {
        return false;
    };
    let decoration = if let Some(index) = index {
        &mut editor.doc.meta.decorations[index]
    } else if let Some(draft) = editor.sign_draft.as_mut().filter(|draft| draft.id == id) {
        draft
    } else {
        return false;
    };
    let mut changed = false;
    if let DecorationContent::Sign { lines, .. } = &mut decoration.content {
        for (index, line) in lines.iter_mut().enumerate() {
            ui.label(format!("第 {} 行", index + 1));
            let mut text = line.as_ref().unwrap_or(&editor.sign_lines[index]).clone();
            if ui
                .add(field(&mut text).desired_width(f32::INFINITY))
                .changed()
            {
                *line = Some(text);
                changed = true;
            }
        }
        ui.label(
            RichText::new("支持 &a、&l 等文字格式；第一次修改后才会保存为项目装饰。")
                .size(10.5)
                .color(MUTED),
        );
    }
    if changed && index.is_none() {
        if let Some(draft) = editor.sign_draft.take() {
            editor.doc.meta.decorations.push(draft);
        }
    }
    editor.doc.dirty |= changed;
    changed
}

pub(super) fn place_painting(editor: &mut Editor, support: Pos, position: Pos) -> Result<()> {
    let face = Face::between(support, position)
        .filter(|face| face.painting().is_some())
        .context("请选择竖直墙面")?;
    ensure!(
        editor.doc.world.in_area(position) && minecraft::is_air(editor.doc.world.block(position)),
        "请选择前方留空的墙面"
    );
    ensure!(
        !editor.doc.meta.decorations.iter().any(|decoration| {
            if let DecorationContent::Painting { variant } = &decoration.content {
                let size = PAINTINGS
                    .iter()
                    .find(|(id, _, _)| id == variant)
                    .map_or([1, 1], |entry| entry.2);
                decoration
                    .painting_cells(size)
                    .any(|(cell, _)| cell == position)
            } else {
                decoration.position == position && decoration.face.is_some()
            }
        }),
        "该位置已有装饰"
    );
    add(
        editor,
        position,
        Some(face),
        DecorationContent::Painting {
            variant: "kebab".into(),
        },
    );
    Ok(())
}

fn select(editor: &mut Editor, id: Uuid) {
    editor.selection = None;
    editor.block_selection = None;
    editor.binding_selection = None;
    editor.sign_draft = None;
    editor.decoration_selection = Some(id);
}

pub(super) fn place_frame(editor: &mut Editor, support: Pos, position: Pos) -> Result<()> {
    let face = Face::between(support, position).ok_or_else(|| anyhow::anyhow!("请选择方块表面"))?;
    ensure!(editor.doc.world.in_area(position), "展示框超出了可编辑范围");
    ensure!(
        minecraft::is_air(editor.doc.world.block(position)),
        "展示框前方需要留空"
    );
    ensure!(
        !editor
            .doc
            .meta
            .decorations
            .iter()
            .any(|decoration| decoration.position == position && decoration.face == Some(face)),
        "这个表面已有装饰"
    );
    add(
        editor,
        position,
        Some(face),
        DecorationContent::ItemFrame {
            item: String::new(),
            invisible: false,
            allow_take: true,
        },
    );
    editor.status = ("已放置物品展示框".into(), false);
    Ok(())
}

pub(super) fn select_on_face(
    editor: &mut Editor,
    support: Pos,
    position: Pos,
    rect: Rect,
    cursor: egui::Pos2,
) -> bool {
    let id = editor
        .doc
        .meta
        .decorations
        .iter()
        .find(|decoration| {
            decoration.position == position
                && decoration.support() == support
                && matches!(decoration.content, DecorationContent::ItemFrame { .. })
        })
        .map(|decoration| decoration.id);
    let Some(id) = id else { return false };
    let Some(face) = Face::between(support, position) else {
        return false;
    };
    let offset = face.offset();
    let center: [f32; 3] =
        std::array::from_fn(|axis| support[axis] as f32 + 0.5 + offset[axis] as f32 * 0.52);
    let extent: [f32; 3] = offset.map(|normal| if normal == 0 { 0.375 } else { 0.05 });
    let min = std::array::from_fn(|axis| center[axis] - extent[axis]);
    let max = std::array::from_fn(|axis| center[axis] + extent[axis]);
    if editor.camera.pick_box(rect, cursor, min, max).is_none() {
        return false;
    }
    select(editor, id);
    true
}

fn add(editor: &mut Editor, position: Pos, face: Option<Face>, content: DecorationContent) {
    let id = Uuid::new_v4();
    editor.doc.meta.decorations.push(Decoration {
        id,
        position,
        face,
        content,
    });
    editor.doc.dirty = true;
    select(editor, id);
}

fn pick_image() -> Result<Option<Vec<u8>>> {
    rfd::FileDialog::new()
        .set_title("选择地图画图片")
        .add_filter("图片", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
        .map(|path| project::load_map_art(&path))
        .transpose()
}

pub(super) fn inspector(ui: &mut Ui, editor: &mut Editor, id: Uuid) {
    let index = editor
        .doc
        .meta
        .decorations
        .iter()
        .position(|decoration| decoration.id == id);
    let decoration = if let Some(index) = index {
        &mut editor.doc.meta.decorations[index]
    } else if let Some(draft) = editor.sign_draft.as_mut().filter(|draft| draft.id == id) {
        draft
    } else {
        editor.decoration_selection = None;
        return;
    };
    heading(ui, decoration.content.label(), 16.);
    let [x, y, z] = decoration.position;
    let mount = (decoration.position, decoration.face);
    ui.label(
        RichText::new(format!("{x}  {y}  {z}"))
            .color(MUTED)
            .monospace(),
    );
    let mut changed = false;
    match &mut decoration.content {
        DecorationContent::Sign { lines, .. } => {
            for (index, line) in lines.iter_mut().enumerate() {
                ui.label(format!("第 {} 行", index + 1));
                let mut text = line.as_ref().unwrap_or(&editor.sign_lines[index]).clone();
                if ui
                    .add(field(&mut text).desired_width(f32::INFINITY))
                    .changed()
                {
                    *line = Some(text);
                    changed = true;
                }
            }
            ui.label(
                RichText::new("支持 &a、&l 等文字格式")
                    .size(11.)
                    .color(MUTED),
            );
        }
        DecorationContent::ItemFrame {
            item,
            invisible,
            allow_take,
        } => {
            ui.label("物品资源 ID");
            changed |= ui
                .add(
                    field(item)
                        .hint_text("minecraft:diamond")
                        .desired_width(f32::INFINITY),
                )
                .changed();
            ui.label(RichText::new("留空可放置空展示框").size(11.).color(MUTED));
            changed |= ui.checkbox(invisible, "隐藏边框和底板").changed();
            changed |= ui.checkbox(allow_take, "允许玩家取出物品").changed();
        }
        DecorationContent::Painting { variant } => {
            let label =
                |name: &str, [width, height]: [u8; 2]| format!("{name} · {width} × {height} 格");
            let selected = PAINTINGS
                .iter()
                .find(|(id, _, _)| *id == variant)
                .map_or_else(|| variant.clone(), |(_, name, size)| label(name, *size));
            egui::ComboBox::from_id_salt(id)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for &(id, name, size) in PAINTINGS {
                        let candidate = Decoration {
                            id: decoration.id,
                            position: mount.0,
                            face: mount.1,
                            content: DecorationContent::Painting { variant: id.into() },
                        };
                        let fits = candidate.painting_cells(size).all(|(cell, support)| {
                            editor.doc.world.in_area(cell)
                                && minecraft::is_air(editor.doc.world.block(cell))
                                && !minecraft::is_air(editor.doc.world.block(support))
                        });
                        if ui
                            .add_enabled(
                                fits,
                                egui::Button::new(label(name, size)).selected(variant == id),
                            )
                            .on_disabled_hover_text("需要足够大的墙面，画前每格都要留空")
                            .clicked()
                        {
                            *variant = id.into();
                            changed = true;
                        }
                    }
                });
            ui.label(
                RichText::new("画作需要对应尺寸的墙面空间")
                    .size(11.)
                    .color(MUTED),
            );
        }
        DecorationContent::MapArt { colors } => {
            let key = map_preview_key(editor.doc.meta.id, id);
            let texture = map_preview(ui.ctx(), key, colors);
            ui.add(egui::Image::new((texture.id(), vec2(128., 128.))));
            ui.label(
                RichText::new("128 × 128 · 原版地图色板")
                    .size(11.)
                    .color(MUTED),
            );
            if ui.button("替换图片").clicked() {
                match pick_image() {
                    Ok(Some(image)) => {
                        *colors = image;
                        ui.ctx()
                            .data_mut(|data| data.remove::<egui::TextureHandle>(key));
                        changed = true;
                    }
                    Ok(None) => {}
                    Err(error) => editor.status = (format!("无法导入地图画：{error:#}"), true),
                }
            }
        }
    }
    if let Some(index) = index.filter(|_| {
        decoration.face.is_some() && ui.button(RichText::new("移除装饰").color(RED)).clicked()
    }) {
        editor.doc.meta.decorations.remove(index);
        editor.decoration_selection = None;
        let key = map_preview_key(editor.doc.meta.id, id);
        ui.ctx()
            .data_mut(|data| data.remove::<egui::TextureHandle>(key));
        changed = true;
    }
    if changed && index.is_none() {
        if let Some(draft) = editor.sign_draft.take() {
            editor.doc.meta.decorations.push(draft);
        }
    }
    editor.doc.dirty |= changed;
}

fn map_preview_key(project: Uuid, decoration: Uuid) -> egui::Id {
    egui::Id::new(("map art", project, decoration))
}

fn map_preview(ctx: &Context, key: egui::Id, colors: &[u8]) -> egui::TextureHandle {
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    let size = project::MAP_ART_SIZE;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for pixel in 0..(size * size) {
        rgba.extend(project::map_art_rgb(
            colors.get(pixel).copied().unwrap_or(0),
        ));
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([size, size], &rgba);
    let texture = ctx.load_texture("地图画预览", image, egui::TextureOptions::NEAREST);
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

pub(super) fn paint(
    editor: &Editor,
    rect: Rect,
    painter: &egui::Painter,
    frame_texture: Option<(egui::TextureId, Rect)>,
    atlas: &Atlas,
) {
    for decoration in &editor.doc.meta.decorations {
        let support = decoration.support();
        let face = decoration.face.map_or([0, 1, 0], Face::offset);
        let point =
            std::array::from_fn(|axis| support[axis] as f32 + 0.5 + face[axis] as f32 * 0.51);
        let Some(screen) = editor.camera.project(rect, point) else {
            continue;
        };
        if let DecorationContent::Painting { variant } = &decoration.content {
            if let Some(texture) = atlas.painting_image(painter.ctx(), variant) {
                let size = PAINTINGS
                    .iter()
                    .find(|(id, _, _)| id == variant)
                    .map_or([1, 1], |entry| entry.2);
                paint_art(editor, rect, painter, decoration, size, texture.id());
                continue;
            }
        }
        if !rect.contains(screen)
            || editor
                .camera
                .hit(&editor.doc.world, rect, screen)
                .is_none_or(|(block, _)| block != support)
        {
            continue;
        }
        let selected = editor.decoration_selection == Some(decoration.id)
            && editor.selection.is_none()
            && editor.binding_selection.is_none();
        let image = match &decoration.content {
            DecorationContent::MapArt { colors } => {
                let key = map_preview_key(editor.doc.meta.id, decoration.id);
                let texture = map_preview(painter.ctx(), key, colors);
                Some((
                    texture.id(),
                    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    0.5,
                ))
            }
            DecorationContent::ItemFrame {
                invisible: false, ..
            } => frame_texture.map(|(texture, uv)| (texture, uv, 0.375)),
            _ => None,
        };
        if let Some((texture, uv, half)) = image {
            let (horizontal, vertical) = if face[1] == 0 {
                ([face[2] as f32, 0., -face[0] as f32], [0., 1., 0.])
            } else {
                ([1., 0., 0.], [0., 0., -face[1] as f32])
            };
            let corners = [(-half, half), (half, half), (half, -half), (-half, -half)];
            let projected = corners.map(|(x, y)| {
                let corner = std::array::from_fn(|axis| {
                    point[axis] + horizontal[axis] * x + vertical[axis] * y
                });
                editor.camera.project(rect, corner)
            });
            if let [Some(top_left), Some(top_right), Some(bottom_right), Some(bottom_left)] =
                projected
            {
                let mut quad = egui::Mesh::with_texture(texture);
                for (pos, uv) in [top_left, top_right, bottom_right, bottom_left]
                    .into_iter()
                    .zip([
                        uv.left_top(),
                        uv.right_top(),
                        uv.right_bottom(),
                        uv.left_bottom(),
                    ])
                {
                    quad.vertices.push(egui::epaint::Vertex {
                        pos,
                        uv,
                        color: Color32::WHITE,
                    });
                }
                quad.indices.extend([0, 1, 2, 0, 2, 3]);
                painter.add(egui::Shape::mesh(quad));
                if selected {
                    painter.add(egui::Shape::closed_line(
                        vec![top_left, top_right, bottom_right, bottom_left],
                        Stroke::new(1.5_f32, GREEN),
                    ));
                }
                continue;
            }
        }
        let size = if selected { 6. } else { 4. };
        painter.circle_filled(screen, size + 1., INSET);
        painter.circle_filled(screen, size, if selected { GREEN } else { MUTED });
        if selected {
            painter.text(
                screen + vec2(10., 0.),
                Align2::LEFT_CENTER,
                decoration.content.label(),
                FontId::proportional(12.),
                TEXT,
            );
        }
    }
}

fn paint_art(
    editor: &Editor,
    rect: Rect,
    painter: &egui::Painter,
    art: &Decoration,
    size: [u8; 2],
    texture: egui::TextureId,
) {
    let Some(face) = art.face else { return };
    let right = glam::Vec3::from_array(face.wall_right().map(|component| component as f32));
    let normal = glam::Vec3::from_array(face.offset().map(|component| component as f32));
    let [width, height] = size.map(f32::from);
    let mut mesh = egui::Mesh::with_texture(texture);
    for (index, (cell, support)) in art.painting_cells(size).enumerate() {
        let center = glam::Vec3::from_array(cell.map(|value| value as f32 + 0.5)) - normal * 0.45;
        if (editor.camera.eye() - center).dot(normal) <= 0. {
            continue;
        }
        let Some(point) = editor.camera.project(rect, center.to_array()) else {
            continue;
        };
        if editor
            .camera
            .hit(&editor.doc.world, rect, point)
            .is_some_and(|(block, _)| block != support)
        {
            continue;
        }
        let column = (index % size[0] as usize) as f32;
        let row = height - 1. - (index / size[0] as usize) as f32;
        let points = [(-0.5, 0.5), (0.5, 0.5), (0.5, -0.5), (-0.5, -0.5)].map(|(x, y)| {
            editor
                .camera
                .project(rect, (center + right * x + glam::Vec3::Y * y).to_array())
        });
        let [Some(a), Some(b), Some(c), Some(d)] = points else {
            continue;
        };
        let start = mesh.vertices.len() as u32;
        for (pos, (x, y)) in [a, b, c, d]
            .into_iter()
            .zip([(0., 0.), (1., 0.), (1., 1.), (0., 1.)])
        {
            mesh.vertices.push(egui::epaint::Vertex {
                pos,
                uv: pos2((column + x) / width, (row + y) / height),
                color: Color32::WHITE,
            });
        }
        mesh.indices
            .extend([0, 1, 2, 0, 2, 3].map(|index| start + index));
    }
    painter.add(egui::Shape::mesh(mesh));
}
