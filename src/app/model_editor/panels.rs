use super::*;
use std::collections::VecDeque;

pub(super) fn model_left_panel(
    ui: &mut Ui,
    ctx: &Context,
    entry: &mut project::Entry,
    session: &mut Session,
    _profile: ModelProfile,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("UV · 贴图").size(13.5).strong().color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} × {}",
                    entry.model.texture_width, entry.model.texture_height
                ))
                .size(10.5)
                .color(MUTED),
            );
        });
    });
    ui.add_space(4.0);
    if session.mode == Mode::Paint {
        ui.horizontal_wrapped(|ui| {
            for (index, color) in session.paint.recent.clone().into_iter().enumerate() {
                let color32 =
                    Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]);
                let response = ui
                    .add(
                        egui::Button::new(" ")
                            .fill(color32)
                            .stroke(Stroke::new(
                                1.0,
                                if color == session.paint.color {
                                    ACCENT
                                } else {
                                    LINE
                                },
                            ))
                            .min_size(vec2(22.0, 22.0))
                            .corner_radius(4.0),
                    )
                    .on_hover_text(format!(
                        "#{:02X}{:02X}{:02X} · α {}",
                        color[0], color[1], color[2], color[3]
                    ));
                if response.clicked() {
                    session.paint.color = color;
                    session.paint.tool = PaintTool::Brush;
                    remember_color(session);
                }
                let _ = index;
            }
        });
        ui.add_space(4.0);
    } else {
        ui.label(
            RichText::new("选择立方体的一个面，再在贴图上拖动 UV 矩形；右下角小方块改变尺寸。")
                .size(10.5)
                .color(MUTED),
        );
        ui.add_space(4.0);
    }
    ui.horizontal_wrapped(|ui| {
        for index in 0..6 {
            let selected = session.active_face == index;
            let text = RichText::new(FACE_LABELS[index])
                .size(11.0)
                .color(if selected { ACCENT } else { TEXT });
            let button = egui::Button::new(text)
                .selected(selected)
                .min_size(vec2(34.0, 23.0))
                .corner_radius(4.0);
            let button = if selected {
                button
                    .fill(SIDE_ACTIVE)
                    .stroke(Stroke::new(1.0, ACCENT_LINE))
            } else {
                button.fill(CONTROL)
            };
            if ui.add(button).on_hover_text(face_name(index)).clicked() {
                session.active_face = index;
            }
        }
        ui.separator();
        if ui.small_button("−").on_hover_text("缩小").clicked() {
            session.texture_zoom = (session.texture_zoom / 1.25).max(1.0);
        }
        if ui.small_button("＋").on_hover_text("放大").clicked() {
            session.texture_zoom = (session.texture_zoom * 1.25).min(16.0);
        }
        if ui.small_button("适应").clicked() {
            session.texture_zoom = 1.0;
            session.texture_pan = glam::Vec2::ZERO;
        }
    });
    ui.add_space(4.0);

    changed |= ensure_texture_handle(ctx, &entry.model, session);
    let canvas_changed = texture_canvas(ui, ctx, &mut entry.model, session);
    changed |= canvas_changed;

    if session.mode == Mode::Model {
        ui.add_space(6.0);
        changed |= selected_uv_controls(ui, &mut entry.model, session);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_rows_follow_the_model_hierarchy_and_keep_each_parts_keys() {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        let root = ModelNode::group("躯干".into(), None);
        let root_id = root.id;
        let mut child_cube = CubeNode::default();
        child_cube.from = [2.0, 0.0, 2.0];
        child_cube.to = [4.0, 4.0, 4.0];
        let child = ModelNode::cube("左臂".into(), child_cube, Some(root_id));
        let child_id = child.id;
        let grandchild = ModelNode::cube("左手指".into(), CubeNode::default(), Some(child_id));
        let grandchild_id = grandchild.id;
        model.nodes = vec![root, child, grandchild];
        let mut preset = project::AnimationPreset {
            id: Uuid::new_v4(),
            name: "test".into(),
            animation: project::AnimationConfig::default(),
        };
        let mut tracks = Vec::new();
        let mut track_for = HashMap::new();
        for node in &model.nodes {
            let mut track = project::AnimationTrack::new(
                &node.name,
                project::AnimationSubject::Project(Uuid::nil()),
                None,
            );
            track.model_part = Some(node.id);
            track_for.insert(node.id, track.id);
            tracks.push(track);
        }
        preset.animation.timeline = Some(project::AnimationTimeline {
            tracks: tracks.clone(),
            ..Default::default()
        });
        preset.animation.keyframes = vec![
            project::Keyframe {
                actor: Some(track_for[&child_id]),
                tick: 5,
                ..Default::default()
            },
            project::Keyframe {
                actor: Some(track_for[&child_id]),
                tick: 0,
                ..Default::default()
            },
        ];
        let mut rows = Vec::new();
        collect_timeline_rows(
            &model,
            &preset.animation,
            preset.animation.timeline.as_ref().unwrap(),
            None,
            0,
            &mut rows,
            &mut HashSet::new(),
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].node, root_id);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[1].node, child_id);
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[1].ticks, vec![0, 5]);
        assert_eq!(rows[2].node, grandchild_id);
        assert_eq!(rows[2].depth, 2);
        assert!(rows[2].ticks.is_empty());
    }

    #[test]
    fn moving_a_key_rejects_an_occupied_tick_and_keeps_channel_data() {
        let mut preset = project::AnimationPreset {
            id: Uuid::new_v4(),
            name: "test".into(),
            animation: project::AnimationConfig::default(),
        };
        let track = Uuid::new_v4();
        let mut first = project::Keyframe {
            actor: Some(track),
            tick: 0,
            position: [0.0, 0.25, 0.0],
            rotation: [12.0, -8.0],
            roll: 5.0,
            ..Default::default()
        };
        let occupied = project::Keyframe {
            actor: Some(track),
            tick: 10,
            position: [1.0, 2.0, 3.0],
            ..Default::default()
        };
        preset.animation.keyframes = vec![first.clone(), occupied];
        let mut presets = vec![preset];
        let preset_id = presets[0].id;
        assert!(!move_animation_keyframe(
            &mut presets,
            preset_id,
            track,
            0,
            10
        ));
        assert_eq!(presets[0].animation.keyframes[0].tick, 0);
        assert!(move_animation_keyframe(
            &mut presets,
            preset_id,
            track,
            0,
            4
        ));
        let moved = presets[0]
            .animation
            .keyframes
            .iter()
            .find(|frame| frame.actor == Some(track) && frame.tick == 4)
            .unwrap();
        first.tick = 4;
        assert_eq!(moved.position, first.position);
        assert_eq!(moved.rotation, first.rotation);
        assert_eq!(moved.roll, first.roll);
        assert!(delete_animation_keyframe(&mut presets, preset_id, track, 4));
        assert!(!delete_animation_keyframe(
            &mut presets,
            preset_id,
            track,
            4
        ));
        assert_eq!(presets[0].animation.keyframes.len(), 1);
    }

    #[test]
    fn brush_clips_at_the_atlas_edge_and_eraser_writes_transparent_pixels() {
        let mut model = ModelConfig::default();
        let red = [220, 30, 20, 255];
        assert!(brush_square(&mut model, 0, 0, 3, red));
        assert_eq!(model.texture_pixel(0, 0), Some(red));
        assert_eq!(model.texture_pixel(1, 1), Some(red));
        assert_eq!(model.texture_pixel(2, 2), Some([116, 153, 92, 255]));
        let transparent = [0, 0, 0, 0];
        assert!(brush_square(&mut model, 0, 0, 1, transparent));
        assert_eq!(model.texture_pixel(0, 0), Some(transparent));
        // Repeating the same write must not create a fake dirty region.
        assert!(!brush_square(&mut model, 0, 0, 1, transparent));
        // Pixels outside the atlas are ignored rather than wrapping around.
        assert!(!brush_square(&mut model, 4096, 4096, 1, red));
    }

    #[test]
    fn a_drag_line_has_no_missing_texels_between_endpoints() {
        let points = line_pixels([1, 2], [8, 6]);
        assert_eq!(points.first(), Some(&[1, 2]));
        assert_eq!(points.last(), Some(&[8, 6]));
        for pair in points.windows(2) {
            let dx = (pair[0][0] as i32 - pair[1][0] as i32).abs();
            let dy = (pair[0][1] as i32 - pair[1][1] as i32).abs();
            assert!(dx <= 1 && dy <= 1, "adjacent texels {pair:?}");
            assert!(dx + dy > 0, "no duplicated adjacent texels");
        }
    }

    #[test]
    fn bucket_fill_changes_only_the_connected_same_colour_region() {
        let mut model = ModelConfig::default();
        for pixel in &mut model.texture {
            *pixel = [0, 0, 0, 255];
        }
        // A one-pixel vertical wall divides the atlas into two regions.
        for y in 0..model.texture_height {
            model.texture[(y * model.texture_width + 8) as usize] = [255, 255, 255, 255];
        }
        let red = [200, 10, 10, 255];
        assert!(fill_texture(&mut model, 0, 0, [0, 0, 0, 255], red));
        assert_eq!(model.texture_pixel(7, 15), Some(red));
        assert_eq!(model.texture_pixel(8, 15), Some([255, 255, 255, 255]));
        assert_eq!(model.texture_pixel(9, 15), Some([0, 0, 0, 255]));
        assert!(!fill_texture(&mut model, 0, 0, red, red));
    }

    #[test]
    fn a_new_preset_gets_one_neutral_track_per_part_with_model_parenting() {
        let mut model = ModelConfig::default();
        model.nodes.clear();
        let root = ModelNode::group("躯干".into(), None);
        let root_id = root.id;
        let child = ModelNode::cube("左臂".into(), CubeNode::default(), Some(root_id));
        let child_id = child.id;
        model.nodes = vec![root, child];
        let owner = Uuid::new_v4();
        let root_track =
            project::AnimationTrack::new("测试", project::AnimationSubject::Project(owner), None);
        let root_track_id = root_track.id;
        let mut preset = project::AnimationPreset {
            id: Uuid::new_v4(),
            name: "新动作".into(),
            animation: project::AnimationConfig {
                timeline: Some(project::AnimationTimeline {
                    tracks: vec![root_track],
                    ..Default::default()
                }),
                ..Default::default()
            },
        };
        add_missing_model_tracks(&mut preset, &model, owner);
        let timeline = preset.animation.timeline.as_ref().unwrap();
        assert_eq!(timeline.tracks.len(), 3);
        let bone = timeline
            .tracks
            .iter()
            .find(|track| track.model_part == Some(root_id))
            .unwrap();
        let arm = timeline
            .tracks
            .iter()
            .find(|track| track.model_part == Some(child_id))
            .unwrap();
        assert_eq!(bone.parent, Some(root_track_id));
        assert_eq!(bone.offset, [0.0, 0.0, 0.0]);
        assert_eq!(arm.parent, Some(bone.id));
        assert_eq!(arm.offset, [0.5, 0.5, 0.5]);
        assert_eq!(preset.animation.keyframes.len(), 2);
        assert!(preset
            .animation
            .keyframes
            .iter()
            .all(|frame| frame.position == [0.0; 3] && frame.rotation == [0.0; 2]));
        add_missing_model_tracks(&mut preset, &model, owner);
        assert_eq!(preset.animation.timeline.as_ref().unwrap().tracks.len(), 3);
    }
}

fn ensure_texture_handle(ctx: &Context, model: &ModelConfig, session: &mut Session) -> bool {
    if !model.valid_texture() {
        return false;
    }
    if session.texture_handle.is_none() || session.ui_texture_revision != session.texture_revision {
        let pixels: Vec<u8> = model.texture.iter().flatten().copied().collect();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [model.texture_width as usize, model.texture_height as usize],
            &pixels,
        );
        if let Some(handle) = &mut session.texture_handle {
            handle.set(image, egui::TextureOptions::NEAREST);
        } else {
            session.texture_handle = Some(ctx.load_texture(
                format!("model-editor-atlas-{:?}", session.model_id),
                image,
                egui::TextureOptions::NEAREST,
            ));
        }
        session.ui_texture_revision = session.texture_revision;
    }
    true
}

fn texture_canvas(
    ui: &mut Ui,
    ctx: &Context,
    model: &mut ModelConfig,
    session: &mut Session,
) -> bool {
    if !model.valid_texture() {
        ui.label(RichText::new("贴图尺寸无效").color(RED));
        return false;
    }
    let width = ui.available_width().max(120.0);
    let aspect = model.texture_height as f32 / model.texture_width.max(1) as f32;
    let height = (width * aspect).clamp(170.0, 330.0);
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, height), egui::Sense::click_and_drag());
    ui.painter()
        .rect_filled(rect, 5.0, Color32::from_rgb(10, 11, 14));
    let painter = ui.painter().with_clip_rect(rect);
    let painter = painter.with_clip_rect(rect.intersect(ui.clip_rect()));
    let fit = (rect.width() / model.texture_width as f32)
        .min(rect.height() / model.texture_height as f32)
        .max(0.01);
    let scale = fit * session.texture_zoom;
    let texture_size = vec2(
        model.texture_width as f32 * scale,
        model.texture_height as f32 * scale,
    );
    let image_rect = Rect::from_min_size(
        rect.center() - texture_size * 0.5 + vec2(session.texture_pan.x, session.texture_pan.y),
        texture_size,
    );
    // A quiet checker is enough to communicate transparency without competing
    // with the pixel art itself.
    let cells = 8.0;
    let mut y = rect.top();
    let mut row = 0;
    while y < rect.bottom() {
        let mut x = rect.left();
        let mut column = 0;
        while x < rect.right() {
            let tone = if (row + column) % 2 == 0 { 22 } else { 26 };
            painter.rect_filled(
                Rect::from_min_size(pos2(x, y), vec2(cells, cells)),
                0.0,
                Color32::from_gray(tone),
            );
            x += cells;
            column += 1;
        }
        y += cells;
        row += 1;
    }
    if let Some(handle) = &session.texture_handle {
        painter.image(
            handle.id(),
            image_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    painter.rect_stroke(rect, 5.0, Stroke::new(1.0, LINE), StrokeKind::Inside);

    if response.hovered() {
        let scroll = ui.input(|input| input.raw_scroll_delta.y);
        if scroll.abs() > 0.01 && !ui.input(|input| input.modifiers.command) {
            let old = session.texture_zoom;
            session.texture_zoom =
                (session.texture_zoom * (1.0 + scroll * 0.0015)).clamp(1.0, 16.0);
            if let Some(pointer) = response.hover_pos() {
                let around =
                    pointer - rect.center() - vec2(session.texture_pan.x, session.texture_pan.y);
                let adjustment = around * (session.texture_zoom / old - 1.0);
                session.texture_pan -= glam::Vec2::new(adjustment.x, adjustment.y);
            }
        }
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        let delta = ui.input(|input| input.pointer.delta());
        session.texture_pan += glam::Vec2::new(delta.x, delta.y);
    }

    let pointer = response.interact_pointer_pos();
    let primary_down = ui.input(|input| input.pointer.primary_down());
    let alt = ui.input(|input| input.modifiers.alt);
    let mut changed = false;

    if session.mode == Mode::Paint {
        let right_click = response.clicked_by(egui::PointerButton::Secondary);
        if right_click || (primary_down && alt && response.hovered()) {
            if let Some(pointer) = pointer {
                if let Some([x, y]) = texture_pixel_at(pointer, image_rect, model) {
                    if let Some(pixel) = model.texture_pixel(x, y) {
                        session.paint.color = pixel;
                        session.paint.tool = PaintTool::Brush;
                        remember_color(session);
                    }
                }
            }
        } else if !alt {
            if primary_down && (response.hovered() || session.gesture.is_some()) {
                let painting_gesture = session
                    .gesture
                    .as_ref()
                    .is_some_and(|gesture| matches!(gesture.kind, GestureKind::Paint));
                if !painting_gesture && session.gesture.is_none() {
                    session.begin_gesture("绘制贴图", model, GestureKind::Paint);
                    session.gesture.as_mut().unwrap().drag = Some(DragAction::Paint {
                        last: None,
                        pick_only: session.paint.tool == PaintTool::Pick,
                        surface: None,
                    });
                }
                let paint_drag = session.gesture.as_ref().and_then(|gesture| {
                    if !matches!(gesture.kind, GestureKind::Paint) {
                        return None;
                    }
                    match gesture.drag.as_ref() {
                        Some(DragAction::Paint {
                            last, pick_only, ..
                        }) => Some((*last, *pick_only)),
                        _ => None,
                    }
                });
                if let (Some((last, pick_only)), Some(pointer)) = (paint_drag, pointer) {
                    if let Some([x, y]) = texture_pixel_at(pointer, image_rect, model) {
                        let tool = session.paint.tool;
                        let brush_color = session.paint.color;
                        let brush_size = session.paint.brush_size.max(1);
                        let mut stroke_changed = false;
                        if pick_only || tool == PaintTool::Pick {
                            if let Some(pixel) = model.texture_pixel(x, y) {
                                session.paint.color = pixel;
                                session.paint.tool = PaintTool::Brush;
                                remember_color(session);
                            }
                        } else if tool == PaintTool::Fill {
                            if last.is_none() {
                                if let Some(pixel) = model.texture_pixel(x, y) {
                                    let replacement = if tool == PaintTool::Erase {
                                        [0, 0, 0, 0]
                                    } else {
                                        brush_color
                                    };
                                    stroke_changed |= fill_texture(model, x, y, pixel, replacement);
                                }
                            }
                        } else {
                            let color = if tool == PaintTool::Erase {
                                [0, 0, 0, 0]
                            } else {
                                brush_color
                            };
                            let path = line_pixels(last.unwrap_or([x, y]), [x, y]);
                            for [px, py] in path {
                                stroke_changed |= brush_square(model, px, py, brush_size, color);
                            }
                        }
                        if let Some(gesture) = session.gesture.as_mut() {
                            gesture.changed |= stroke_changed;
                            if let Some(DragAction::Paint { last, .. }) = gesture.drag.as_mut() {
                                *last = Some([x, y]);
                            }
                        }
                        if stroke_changed {
                            session.texture_revision = session.texture_revision.wrapping_add(1);
                        }
                        changed |= stroke_changed;
                    }
                }
            }
        }
    } else {
        if let Some(id) = session.selection_primary() {
            if let Some(cube) = model.node(id).and_then(|node| node.kind.cube()) {
                let face = session.active_face.min(5);
                let uv = cube.uv_faces[face].rect;
                let overlay = uv_rect_on_screen(uv, image_rect, model);
                let active_clip = overlay.intersect(rect);
                painter.rect_filled(
                    active_clip,
                    0.0,
                    Color32::from_rgba_unmultiplied(183, 230, 132, 28),
                );
                painter.rect_stroke(
                    active_clip,
                    0.0,
                    Stroke::new(1.5, ACCENT),
                    StrokeKind::Inside,
                );
                let handle = Rect::from_center_size(overlay.right_bottom(), vec2(9.0, 9.0));
                painter.rect_filled(handle, 1.0, ACCENT);
                if response.hovered() && primary_down {
                    if let Some(pointer) = pointer {
                        if overlay.contains(pointer) {
                            let resize = handle.expand(4.0).contains(pointer);
                            if session.gesture.is_none()
                                && !response.dragged_by(egui::PointerButton::Middle)
                            {
                                session.begin_gesture("调整 UV", model, GestureKind::Uv);
                                session.gesture.as_mut().unwrap().drag = Some(DragAction::Uv {
                                    face,
                                    resize,
                                    start: pointer,
                                    original: uv,
                                });
                            }
                        }
                    }
                }
                let uv_drag = if primary_down {
                    session.gesture.as_ref().and_then(|gesture| {
                        if !matches!(gesture.kind, GestureKind::Uv) {
                            return None;
                        }
                        match gesture.drag.as_ref() {
                            Some(DragAction::Uv {
                                face,
                                resize,
                                start,
                                original,
                            }) => Some((*face, *resize, *start, *original, gesture.before.clone())),
                            _ => None,
                        }
                    })
                } else {
                    None
                };
                if let (Some((face, resize, start, original, before)), Some(pointer_now)) =
                    (uv_drag, ui.input(|input| input.pointer.latest_pos()))
                {
                    let delta = pointer_now - start;
                    let dx = (delta.x / image_rect.width() * model.texture_width as f32).round();
                    let dy = (delta.y / image_rect.height() * model.texture_height as f32).round();
                    let max_w = model.texture_width as f32;
                    let max_h = model.texture_height as f32;
                    let mut next = original;
                    if resize {
                        next[2] = (original[2] + dx).clamp(1.0, (max_w - original[0]).max(1.0));
                        next[3] = (original[3] + dy).clamp(1.0, (max_h - original[1]).max(1.0));
                    } else {
                        next[0] = (original[0] + dx).clamp(0.0, (max_w - original[2]).max(0.0));
                        next[1] = (original[1] + dy).clamp(0.0, (max_h - original[3]).max(0.0));
                    }
                    if next != original {
                        let mut restored = before;
                        if let Some(cube) =
                            restored.node_mut(id).and_then(|node| node.kind.cube_mut())
                        {
                            cube.uv_faces[face].rect = next;
                        }
                        *model = restored;
                        if let Some(active) = session.gesture.as_mut() {
                            active.changed = true;
                        }
                        changed = true;
                    }
                }
            }
        }
    }

    // Hovering a texel shows its coordinates and colour. This replaces the
    // old permanent tutorial text with information useful at a glance.
    if let Some(pointer) = pointer.or_else(|| response.hover_pos()) {
        if let Some([x, y]) = texture_pixel_at(pointer, image_rect, model) {
            if rect.contains(pointer) {
                let label = format!(
                    "{x}, {y}  ·  {} × {}",
                    model.texture_width, model.texture_height
                );
                let text_pos = rect.left_bottom() + vec2(8.0, -7.0);
                painter.text(
                    text_pos,
                    Align2::LEFT_BOTTOM,
                    label,
                    FontId::monospace(10.0),
                    MUTED,
                );
            }
        }
    }
    let _ = ctx;
    changed
}

fn texture_pixel_at(pointer: Pos2, image_rect: Rect, model: &ModelConfig) -> Option<[u32; 2]> {
    if !image_rect.contains(pointer) {
        return None;
    }
    let x =
        ((pointer.x - image_rect.left()) / image_rect.width() * model.texture_width as f32).floor();
    let y = ((pointer.y - image_rect.top()) / image_rect.height() * model.texture_height as f32)
        .floor();
    if x < 0.0 || y < 0.0 || x >= model.texture_width as f32 || y >= model.texture_height as f32 {
        None
    } else {
        Some([x as u32, y as u32])
    }
}

fn uv_rect_on_screen(uv: [f32; 4], image_rect: Rect, model: &ModelConfig) -> Rect {
    let sx = image_rect.width() / model.texture_width.max(1) as f32;
    let sy = image_rect.height() / model.texture_height.max(1) as f32;
    Rect::from_min_max(
        pos2(
            image_rect.left() + uv[0] * sx,
            image_rect.top() + uv[1] * sy,
        ),
        pos2(
            image_rect.left() + (uv[0] + uv[2]) * sx,
            image_rect.top() + (uv[1] + uv[3]) * sy,
        ),
    )
}

pub(super) fn brush_square(
    model: &mut ModelConfig,
    x: u32,
    y: u32,
    size: u32,
    color: [u8; 4],
) -> bool {
    let half = (size / 2) as i32;
    let mut changed = false;
    for dy in -half..=(size as i32 - 1 - half) {
        for dx in -half..=(size as i32 - 1 - half) {
            let px = x as i32 + dx;
            let py = y as i32 + dy;
            if px < 0
                || py < 0
                || px >= model.texture_width as i32
                || py >= model.texture_height as i32
            {
                continue;
            }
            let index = (py as u32 * model.texture_width + px as u32) as usize;
            if let Some(pixel) = model.texture.get_mut(index) {
                if *pixel != color {
                    *pixel = color;
                    changed = true;
                }
            }
        }
    }
    changed
}

pub(super) fn line_pixels(from: [u32; 2], to: [u32; 2]) -> Vec<[u32; 2]> {
    let (x0, y0) = (from[0] as i32, from[1] as i32);
    let (x1, y1) = (to[0] as i32, to[1] as i32);
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    let (mut x, mut y) = (x0, y0);
    let mut result = Vec::new();
    loop {
        result.push([x as u32, y as u32]);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * error;
        if e2 >= dy {
            error += dy;
            x += sx;
        }
        if e2 <= dx {
            error += dx;
            y += sy;
        }
    }
    result
}

pub(super) fn fill_texture(
    model: &mut ModelConfig,
    x: u32,
    y: u32,
    target: [u8; 4],
    replacement: [u8; 4],
) -> bool {
    if target == replacement {
        return false;
    }
    let width = model.texture_width as i64;
    let height = model.texture_height as i64;
    let mut queue = VecDeque::from([(x as i64, y as i64)]);
    let mut visited = HashSet::new();
    let mut changed = false;
    while let Some((px, py)) = queue.pop_front() {
        if px < 0 || py < 0 || px >= width || py >= height || !visited.insert((px, py)) {
            continue;
        }
        let index = (py as u32 * model.texture_width + px as u32) as usize;
        if model.texture[index] != target {
            continue;
        }
        model.texture[index] = replacement;
        changed = true;
        queue.extend([(px + 1, py), (px - 1, py), (px, py + 1), (px, py - 1)]);
    }
    changed
}

fn selected_uv_controls(ui: &mut Ui, model: &mut ModelConfig, session: &mut Session) -> bool {
    let Some(id) = session.selection_primary() else {
        return false;
    };
    let face = session.active_face.min(5);
    let Some(cube) = model.node(id).and_then(|node| node.kind.cube()) else {
        ui.label(
            RichText::new("所选是组：请选择一个立方体面来编辑 UV。")
                .size(11.0)
                .color(MUTED),
        );
        return false;
    };
    let uv = cube.uv_faces[face].rect;
    ui.label(
        RichText::new(format!("所选 · {} 面", FACE_LABELS[face]))
            .size(11.0)
            .color(MUTED),
    );
    let mut inputs = uv;
    let mut dirty = false;
    ui.horizontal(|ui| {
        dirty |= ui
            .add(egui::DragValue::new(&mut inputs[0]).prefix("U ").speed(0.2))
            .changed();
        dirty |= ui
            .add(egui::DragValue::new(&mut inputs[1]).prefix("V ").speed(0.2))
            .changed();
        dirty |= ui
            .add(
                egui::DragValue::new(&mut inputs[2])
                    .prefix("W ")
                    .range(0.01..=f32::INFINITY)
                    .speed(0.2),
            )
            .changed();
        dirty |= ui
            .add(
                egui::DragValue::new(&mut inputs[3])
                    .prefix("H ")
                    .range(0.01..=f32::INFINITY)
                    .speed(0.2),
            )
            .changed();
    });
    if dirty && inputs != uv {
        return immediate_edit(session, model, "调整 UV", |model| {
            if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
                cube.uv_faces[face].rect = inputs;
                true
            } else {
                false
            }
        });
    }
    if let Some(cube) = model.node(id).and_then(|node| node.kind.cube()) {
        let before_rotation = cube.uv_faces[face].rotation;
        let mut rotation = before_rotation;
        ui.horizontal(|ui| {
            ui.label("UV 旋转");
            egui::ComboBox::from_id_salt("uv rotation")
                .selected_text(format!("{rotation}°"))
                .show_ui(ui, |ui| {
                    for value in [0u16, 90, 180, 270] {
                        ui.selectable_value(&mut rotation, value, format!("{value}°"));
                    }
                });
        });
        if rotation != before_rotation {
            return immediate_edit(session, model, "旋转 UV", |model| {
                if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
                    cube.uv_faces[face].rotation = rotation;
                    true
                } else {
                    false
                }
            });
        }
    }
    false
}

fn outliner_rows(model: &ModelConfig) -> Vec<(Uuid, usize, bool, bool)> {
    fn visit(
        model: &ModelConfig,
        parent: Option<Uuid>,
        depth: usize,
        seen: &mut HashSet<Uuid>,
        rows: &mut Vec<(Uuid, usize, bool, bool)>,
    ) {
        for node in model.children(parent) {
            if depth > 64 || !seen.insert(node.id) {
                continue;
            }
            let has_children = model.children(Some(node.id)).next().is_some();
            rows.push((node.id, depth, node.kind.is_group(), has_children));
            visit(model, Some(node.id), depth + 1, seen, rows);
        }
    }
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    visit(model, None, 0, &mut seen, &mut rows);
    for node in &model.nodes {
        if seen.insert(node.id) {
            rows.push((node.id, 0, node.kind.is_group(), false));
        }
    }
    rows
}

pub(super) fn model_right_panel(
    ui: &mut Ui,
    _ctx: &Context,
    entry: &mut project::Entry,
    session: &mut Session,
    profile: ModelProfile,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("大纲").size(13.5).strong().color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("删除").on_hover_text("Delete").clicked() {
                delete_selected(session, &mut entry.model);
                changed = true;
            }
            if ui.small_button("复制").on_hover_text("Ctrl+D").clicked() {
                changed |= duplicate_selected(session, &mut entry.model);
            }
        });
    });
    ui.add_space(3.0);
    let rows = outliner_rows(&entry.model);
    let mut action: Option<OutlinerAction> = None;
    egui::ScrollArea::vertical()
        .id_salt("model outliner")
        .max_height((ui.available_height() * 0.47).max(150.0))
        .show(ui, |ui| {
            for (id, depth, is_group, has_children) in rows {
                let Some(node) = entry.model.node(id) else {
                    continue;
                };
                let selected = session.selected.contains(&id);
                let row = ui.horizontal(|ui| {
                    ui.add_space(depth as f32 * 11.0);
                    if has_children {
                        ui.label(RichText::new("▾").size(10.0).color(MUTED));
                    } else {
                        ui.add_space(10.0);
                    }
                    ui.label(
                        RichText::new(if is_group { "▣" } else { "◆" })
                            .size(11.0)
                            .color(if is_group {
                                Color32::from_rgb(126, 165, 224)
                            } else {
                                MUTED
                            }),
                    );
                    let clicked = ui
                        .add(
                            egui::Button::new(RichText::new(&node.name).size(12.0).color(
                                if selected {
                                    ACCENT
                                } else if node.visible {
                                    TEXT
                                } else {
                                    MUTED
                                },
                            ))
                            .frame(false)
                            .sense(egui::Sense::click()),
                        )
                        .clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let eye = if node.visible { "◉" } else { "○" };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(eye).size(11.0).color(
                                    if node.visible {
                                        MUTED
                                    } else {
                                        Color32::from_gray(72)
                                    },
                                ))
                                .frame(false),
                            )
                            .on_hover_text("仅控制编辑时可见；不会改变导出")
                            .clicked()
                        {
                            action = Some(OutlinerAction::Toggle(id, OutlinerField::Visible));
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if node.locked { "▪" } else { "▫" })
                                        .size(11.0)
                                        .color(if node.locked {
                                            Color32::from_rgb(224, 179, 111)
                                        } else {
                                            Color32::from_gray(74)
                                        }),
                                )
                                .frame(false),
                            )
                            .on_hover_text("锁定后不能在视口选择或变换")
                            .clicked()
                        {
                            action = Some(OutlinerAction::Toggle(id, OutlinerField::Locked));
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if node.export { "↑" } else { "–" })
                                        .size(11.0)
                                        .color(if node.export {
                                            MUTED
                                        } else {
                                            Color32::from_gray(74)
                                        }),
                                )
                                .frame(false),
                            )
                            .on_hover_text("参与导出")
                            .clicked()
                        {
                            action = Some(OutlinerAction::Toggle(id, OutlinerField::Export));
                        }
                    });
                    (clicked, ui.input(|input| input.modifiers))
                });
                let (clicked, modifiers) = row.inner;
                if clicked {
                    if modifiers.ctrl || modifiers.command {
                        session.toggle_selected(id);
                    } else if modifiers.shift && is_group {
                        session.select_only(Some(id));
                        for child in entry.model.descendants(id) {
                            if entry
                                .model
                                .node(child)
                                .is_some_and(|node| node.kind.cube().is_some())
                            {
                                session.selected.push(child);
                            }
                        }
                    } else {
                        session.select_only(Some(id));
                    }
                }
            }
            if entry.model.nodes.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("空模型 · 用上方“＋ 立方体”开始")
                        .size(11.5)
                        .color(MUTED),
                );
            }
        });
    if let Some(action) = action {
        match action {
            OutlinerAction::Toggle(id, field) => {
                changed |=
                    immediate_edit(session, &mut entry.model, "切换部件状态", |model| {
                        let Some(node) = model.node_mut(id) else {
                            return false;
                        };
                        match field {
                            OutlinerField::Visible => node.visible = !node.visible,
                            OutlinerField::Locked => node.locked = !node.locked,
                            OutlinerField::Export => node.export = !node.export,
                        }
                        true
                    });
            }
        }
    }
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(5.0);
    let mut inspector_changed = false;
    egui::ScrollArea::vertical()
        .id_salt("model inspector")
        .show(ui, |ui| {
            inspector_changed = if session.mode == Mode::Animate {
                animation_inspector(ui, entry, session)
            } else {
                model_inspector(ui, &mut entry.model, session, profile)
            };
        });
    changed | inspector_changed
}

enum OutlinerAction {
    Toggle(Uuid, OutlinerField),
}
#[derive(Clone, Copy)]
enum OutlinerField {
    Visible,
    Locked,
    Export,
}

fn model_inspector(
    ui: &mut Ui,
    model: &mut ModelConfig,
    session: &mut Session,
    profile: ModelProfile,
) -> bool {
    let mut changed = false;
    let Some(id) = session.selection_primary() else {
        ui.label(
            RichText::new("选择视口或大纲中的部件查看属性。")
                .size(11.5)
                .color(MUTED),
        );
        return false;
    };
    let Some(node) = model.node(id).cloned() else {
        return false;
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(if node.kind.is_group() {
                if profile.is_rigged() {
                    "骨骼"
                } else {
                    "组"
                }
            } else {
                "立方体"
            })
            .size(10.5)
            .color(MUTED),
        );
        if session.selected.len() > 1 {
            ui.label(
                RichText::new(format!("＋{} 个多选", session.selected.len() - 1))
                    .size(10.5)
                    .color(ACCENT),
            );
        }
    });
    let mut next_name = node.name.clone();
    if ui
        .add(egui::TextEdit::singleline(&mut next_name).desired_width(f32::INFINITY))
        .changed()
        && next_name != node.name
        && !next_name.trim().is_empty()
    {
        changed |= immediate_edit(session, model, "重命名", |model| {
            if let Some(node) = model.node_mut(id) {
                node.name = next_name;
                true
            } else {
                false
            }
        });
    }
    ui.horizontal(|ui| {
        let mut visible = model.node(id).is_some_and(|node| node.visible);
        let mut locked = model.node(id).is_some_and(|node| node.locked);
        let mut export = model.node(id).is_some_and(|node| node.export);
        let mut dirty = false;
        changed |= ui.checkbox(&mut visible, "可见").changed();
        changed |= ui.checkbox(&mut locked, "锁定").changed();
        changed |= ui.checkbox(&mut export, "导出").changed();
        let _ = dirty;
        if visible != node.visible || locked != node.locked || export != node.export {
            changed |= immediate_edit(session, model, "切换部件状态", |model| {
                if let Some(node) = model.node_mut(id) {
                    node.visible = visible;
                    node.locked = locked;
                    node.export = export;
                    true
                } else {
                    false
                }
            });
        }
    });
    // Parent selector, with descendants and the node itself excluded so the
    // outline can never create a cycle through this control.
    let forbidden: HashSet<Uuid> = std::iter::once(id).chain(model.descendants(id)).collect();
    let current_parent = node.parent;
    let mut next_parent = current_parent;
    let parent_name = current_parent
        .and_then(|parent| model.node(parent))
        .map(|parent| parent.name.clone())
        .unwrap_or_else(|| "根层".into());
    ui.horizontal(|ui| {
        ui.label("父级");
        egui::ComboBox::from_id_salt("model parent selector")
            .selected_text(parent_name)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut next_parent, None, "根层");
                for candidate in &model.nodes {
                    if candidate.kind.is_group() && !forbidden.contains(&candidate.id) {
                        ui.selectable_value(&mut next_parent, Some(candidate.id), &candidate.name);
                    }
                }
            });
    });
    if next_parent != current_parent {
        changed |= immediate_edit(session, model, "更改父级", |model| {
            if let Some(node) = model.node_mut(id) {
                node.parent = next_parent;
                true
            } else {
                false
            }
        });
    }
    ui.separator();
    match model.node(id).map(|node| node.kind.clone()) {
        Some(NodeKind::Cube(cube)) => {
            ui.label(RichText::new("变换").size(11.5).strong());
            changed |= cube_center_editor(ui, model, session, id, &cube);
            changed |= cube_size_editor(ui, model, session, id, &cube);
            changed |= cube_rotation_editor(ui, model, session, id, &cube);
            changed |= cube_origin_editor(ui, model, session, id, &cube);
            ui.separator();
            ui.label(RichText::new("六面 UV").size(11.5).strong());
            let face = session.active_face.min(5);
            changed |= selected_uv_controls(ui, model, session);
            let _ = face;
        }
        Some(NodeKind::Group(group)) => {
            ui.label(
                RichText::new(if profile.is_rigged() {
                    "骨骼姿势"
                } else {
                    "组变换"
                })
                .size(11.5)
                .strong(),
            );
            if !profile.is_rigged() {
                ui.label(
                    RichText::new(
                        "静态方块／物品的组只是文件夹，不参与变换；需要带动子部件请使用生物骨架。",
                    )
                    .size(11.0)
                    .color(MUTED),
                );
            } else {
                let mut origin = group.origin;
                if vector3_inspector(
                    ui,
                    "轴心",
                    &mut origin,
                    0.25,
                    model,
                    session,
                    id,
                    "调整轴心",
                    |node, origin| {
                        if let Some(group) = node.kind.group_mut() {
                            group.origin = origin;
                        } else {
                            return false;
                        }
                        true
                    },
                ) {
                    changed = true;
                }
                let mut rotation = group.rotation;
                if vector3_inspector(
                    ui,
                    "静止旋转",
                    &mut rotation,
                    0.5,
                    model,
                    session,
                    id,
                    "调整骨骼旋转",
                    |node, rotation| {
                        if let Some(group) = node.kind.group_mut() {
                            group.rotation = rotation;
                        } else {
                            return false;
                        }
                        true
                    },
                ) {
                    changed = true;
                }
            }
        }
        None => {}
    }
    let issues: Vec<_> = validate_model(model, profile)
        .into_iter()
        .filter(|issue| issue.node == Some(id) && issue.severity == Severity::Error)
        .collect();
    if !issues.is_empty() {
        ui.separator();
        for issue in issues {
            ui.label(
                RichText::new(format!("⚠ {}", issue.message))
                    .size(11.0)
                    .color(RED),
            );
        }
    }
    let _ = &node;
    changed
}

fn cube_center_editor(
    ui: &mut Ui,
    model: &mut ModelConfig,
    session: &mut Session,
    id: Uuid,
    current: &CubeNode,
) -> bool {
    let mut center = [
        (current.from[0] + current.to[0]) * 0.5,
        (current.from[1] + current.to[1]) * 0.5,
        (current.from[2] + current.to[2]) * 0.5,
    ];
    let changed = vector3_widget(ui, "位置", &mut center, 0.25);
    if !changed {
        return false;
    }
    immediate_edit(session, model, "移动立方体", |model| {
        if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
            let half = [
                (cube.to[0] - cube.from[0]) * 0.5,
                (cube.to[1] - cube.from[1]) * 0.5,
                (cube.to[2] - cube.from[2]) * 0.5,
            ];
            for axis in 0..3 {
                cube.from[axis] = center[axis] - half[axis];
                cube.to[axis] = center[axis] + half[axis];
            }
            // Pivot moves with an unrotated cube, matching a direct move in
            // the viewport. Its exact position stays editable separately.
            if cube.rotation == [0.0; 3] {
                cube.origin = center;
            }
            true
        } else {
            false
        }
    })
}

fn cube_size_editor(
    ui: &mut Ui,
    model: &mut ModelConfig,
    session: &mut Session,
    id: Uuid,
    current: &CubeNode,
) -> bool {
    let mut size = [
        (current.to[0] - current.from[0]).abs(),
        (current.to[1] - current.from[1]).abs(),
        (current.to[2] - current.from[2]).abs(),
    ];
    let changed = vector3_widget(ui, "尺寸", &mut size, 0.25);
    if !changed {
        return false;
    }
    size = size.map(|value| value.max(0.01));
    immediate_edit(session, model, "缩放立方体", |model| {
        if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
            let center = [
                (cube.from[0] + cube.to[0]) * 0.5,
                (cube.from[1] + cube.to[1]) * 0.5,
                (cube.from[2] + cube.to[2]) * 0.5,
            ];
            for axis in 0..3 {
                cube.from[axis] = center[axis] - size[axis] * 0.5;
                cube.to[axis] = center[axis] + size[axis] * 0.5;
            }
            true
        } else {
            false
        }
    })
}

fn cube_origin_editor(
    ui: &mut Ui,
    model: &mut ModelConfig,
    session: &mut Session,
    id: Uuid,
    current: &CubeNode,
) -> bool {
    let mut origin = current.origin;
    if vector3_widget(ui, "轴心", &mut origin, 0.25) {
        return immediate_edit(session, model, "调整轴心", |model| {
            if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
                cube.origin = origin;
                true
            } else {
                false
            }
        });
    }
    if ui.small_button("轴心居中").clicked() {
        let center = [
            (current.from[0] + current.to[0]) * 0.5,
            (current.from[1] + current.to[1]) * 0.5,
            (current.from[2] + current.to[2]) * 0.5,
        ];
        return immediate_edit(session, model, "居中轴心", |model| {
            if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
                cube.origin = center;
                true
            } else {
                false
            }
        });
    }
    false
}

fn cube_rotation_editor(
    ui: &mut Ui,
    model: &mut ModelConfig,
    session: &mut Session,
    id: Uuid,
    current: &CubeNode,
) -> bool {
    let active = current
        .rotation
        .iter()
        .position(|value| value.abs() > 0.001);
    let mut axis = active.unwrap_or(0);
    let mut angle = active.map(|axis| current.rotation[axis]).unwrap_or(0.0);
    let before = current.rotation;
    ui.horizontal(|ui| {
        ui.label("旋转");
        ui.add_enabled_ui(active.is_none(), |ui| {
            egui::ComboBox::from_id_salt("cube rotation axis")
                .selected_text(["X", "Y", "Z"][axis])
                .show_ui(ui, |ui| {
                    for (index, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                        ui.selectable_value(&mut axis, index, label);
                    }
                });
        });
        egui::ComboBox::from_id_salt("cube rotation angle")
            .selected_text(format!("{angle:.1}°"))
            .show_ui(ui, |ui| {
                for allowed in CUBE_ANGLES {
                    ui.selectable_value(&mut angle, allowed, format!("{allowed:.1}°"));
                }
            });
    });
    let mut rotation = [0.0; 3];
    rotation[axis] = angle;
    if rotation != before {
        return immediate_edit(session, model, "旋转立方体", |model| {
            if let Some(cube) = model.node_mut(id).and_then(|node| node.kind.cube_mut()) {
                cube.rotation = rotation;
                true
            } else {
                false
            }
        });
    }
    false
}

fn vector3_widget(ui: &mut Ui, label: &str, values: &mut [f32; 3], speed: f64) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(MUTED));
        for (axis, value) in ["X", "Y", "Z"].into_iter().zip(values.iter_mut()) {
            let color = match axis {
                "X" => AXIS_X,
                "Y" => AXIS_Y,
                _ => AXIS_Z,
            };
            ui.label(RichText::new(axis).size(10.0).color(color));
            changed |= ui
                .add(
                    egui::DragValue::new(value)
                        .speed(speed)
                        .max_decimals(2)
                        .min_decimals(0),
                )
                .changed();
        }
    });
    changed
}

fn vector3_inspector(
    ui: &mut Ui,
    label: &str,
    values: &mut [f32; 3],
    speed: f64,
    model: &mut ModelConfig,
    session: &mut Session,
    id: Uuid,
    undo_label: &str,
    mut apply: impl FnMut(&mut ModelNode, [f32; 3]) -> bool,
) -> bool {
    if !vector3_widget(ui, label, values, speed) {
        return false;
    }
    let next = *values;
    immediate_edit(session, model, undo_label, |model| {
        if let Some(node) = model.node_mut(id) {
            apply(node, next)
        } else {
            false
        }
    })
}

pub(super) fn duplicate_selected(session: &mut Session, model: &mut ModelConfig) -> bool {
    let roots = top_level_selection(model, &session.selected);
    if roots.is_empty() {
        return false;
    }
    let mut created_roots = Vec::new();
    let changed = immediate_edit(session, model, "复制部件", |model| {
        let original_nodes = model.nodes.clone();
        let mut id_map = HashMap::new();
        for id in &roots {
            for item in std::iter::once(*id).chain(model.descendants(*id)) {
                id_map.entry(item).or_insert_with(Uuid::new_v4);
            }
        }
        let mut additions = Vec::new();
        for id in &roots {
            let mut subtree: Vec<Uuid> =
                std::iter::once(*id).chain(model.descendants(*id)).collect();
            subtree.sort_by_key(|id| {
                original_nodes
                    .iter()
                    .position(|node| node.id == *id)
                    .unwrap_or(usize::MAX)
            });
            for old_id in subtree {
                let Some(original) = original_nodes.iter().find(|node| node.id == old_id) else {
                    continue;
                };
                let mut copy = original.clone();
                copy.id = id_map[&old_id];
                if original
                    .parent
                    .is_some_and(|parent| id_map.contains_key(&parent))
                {
                    copy.parent = original.parent.map(|parent| id_map[&parent]);
                } else {
                    copy.parent = original.parent;
                }
                copy.name = format!("{} 副本", original.name);
                match &mut copy.kind {
                    NodeKind::Cube(cube) => {
                        for axis in 0..3 {
                            cube.from[axis] += 1.0;
                            cube.to[axis] += 1.0;
                            cube.origin[axis] += 1.0;
                        }
                    }
                    NodeKind::Group(group) => {
                        group.origin[0] += 1.0;
                    }
                }
                additions.push(copy);
            }
            if let Some(root) = id_map.get(id) {
                created_roots.push(*root);
            }
        }
        if additions.is_empty() {
            return false;
        }
        // Preserve sibling placement by appending; creation order inside each
        // duplicated subtree follows the original document order.
        model.nodes.extend(additions);
        true
    });
    if changed {
        session.selected = created_roots;
    }
    changed
}

fn animation_keyframe_at(
    config: &project::AnimationConfig,
    track: Uuid,
    tick: u32,
) -> Option<&project::Keyframe> {
    config
        .keyframes
        .iter()
        .find(|frame| frame.actor == Some(track) && frame.tick == tick)
}

pub(super) fn insert_animation_keyframe(
    presets: &mut [project::AnimationPreset],
    preset_id: Uuid,
    track: Uuid,
    tick: u32,
) -> bool {
    let Some(preset) = presets.iter_mut().find(|preset| preset.id == preset_id) else {
        return false;
    };
    preset.animation.insert_pose_key(track, tick)
}

pub(super) fn move_animation_keyframe(
    presets: &mut [project::AnimationPreset],
    preset_id: Uuid,
    track: Uuid,
    from_tick: u32,
    to_tick: u32,
) -> bool {
    if from_tick == to_tick {
        return false;
    }
    let Some(preset) = presets.iter_mut().find(|preset| preset.id == preset_id) else {
        return false;
    };
    if preset
        .animation
        .keyframes
        .iter()
        .any(|frame| frame.actor == Some(track) && frame.tick == to_tick)
    {
        return false;
    }
    let Some(frame) = preset
        .animation
        .keyframes
        .iter_mut()
        .find(|frame| frame.actor == Some(track) && frame.tick == from_tick)
    else {
        return false;
    };
    frame.tick = to_tick;
    preset.animation.keyframes.sort_by_key(|frame| frame.tick);
    true
}

pub(super) fn delete_animation_keyframe(
    presets: &mut [project::AnimationPreset],
    preset_id: Uuid,
    track: Uuid,
    tick: u32,
) -> bool {
    let Some(config) = presets
        .iter_mut()
        .find(|preset| preset.id == preset_id)
        .map(|preset| &mut preset.animation)
    else {
        return false;
    };
    let before = config.keyframes.len();
    config
        .keyframes
        .retain(|frame| !(frame.actor == Some(track) && frame.tick == tick));
    config.keyframes.len() != before
}

fn add_missing_model_tracks(
    preset: &mut project::AnimationPreset,
    model: &ModelConfig,
    owner: Uuid,
) {
    let Some(timeline) = preset.animation.timeline.as_mut() else {
        return;
    };
    let root = timeline
        .tracks
        .iter()
        .find(|track| track.model_part.is_none())
        .map(|track| track.id);
    for node in &model.nodes {
        if timeline
            .tracks
            .iter()
            .any(|track| track.model_part == Some(node.id))
        {
            continue;
        }
        let parent = node
            .parent
            .and_then(|parent| {
                timeline
                    .tracks
                    .iter()
                    .find(|track| track.model_part == Some(parent))
                    .map(|track| track.id)
            })
            .or(root);
        let mut track = project::AnimationTrack::new(
            &node.name,
            project::AnimationSubject::Project(owner),
            parent,
        );
        track.model_part = Some(node.id);
        track.offset = model_track_offset(model, node);
        preset.animation.keyframes.push(project::Keyframe {
            actor: Some(track.id),
            ..Default::default()
        });
        timeline.tracks.push(track);
    }
}

/// Pivot offset in blocks relative to the parent model node. The animation
/// sampler adds this offset before composing parents, so runtime parts get
/// their joint position while editor keys remain relative to the joint.
pub(super) fn model_track_offset(model: &ModelConfig, node: &ModelNode) -> [f32; 3] {
    fn pivot(node: &ModelNode) -> glam::Vec3 {
        match &node.kind {
            NodeKind::Group(group) => glam::Vec3::from_array(group.origin),
            NodeKind::Cube(cube) => glam::Vec3::from_array(cube.origin),
        }
    }
    let own = pivot(node);
    let parent = node
        .parent
        .and_then(|parent| model.node(parent))
        .map(pivot)
        .unwrap_or(glam::Vec3::ZERO);
    ((own - parent) / 16.0).to_array()
}

pub(super) fn active_animation_track(
    session: &mut Session,
    entry: &project::Entry,
    preset_id: Uuid,
) -> Option<Uuid> {
    let preset = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)?;
    let timeline = preset.animation.timeline.as_ref()?;
    // Selecting a bone/part in the viewport or outliner is the primary way to
    // choose a timeline track, just like selecting a bone in Blockbench.
    if let Some(node) = session.selection_primary() {
        if let Some(track) = timeline
            .tracks
            .iter()
            .find(|track| track.model_part == Some(node))
        {
            session.animation_track = Some(track.id);
            return Some(track.id);
        }
    }
    if let Some(track) = session
        .animation_track
        .filter(|id| timeline.tracks.iter().any(|track| track.id == *id))
    {
        return Some(track);
    }
    let track = timeline
        .tracks
        .iter()
        .find(|track| track.model_part.is_some())
        .or_else(|| {
            timeline.tracks.iter().find(|track| {
                track.model_part.is_none()
                    && track.subject == project::AnimationSubject::Project(entry.id)
            })
        })
        .or_else(|| timeline.tracks.first())
        .map(|track| track.id);
    session.animation_track = track;
    track
}

fn draw_key_diamond(painter: &egui::Painter, center: Pos2, selected: bool, hovered: bool) {
    let radius = if selected || hovered { 6.0 } else { 5.0 };
    let points = vec![
        center + vec2(0.0, -radius),
        center + vec2(radius, 0.0),
        center + vec2(0.0, radius),
        center + vec2(-radius, 0.0),
    ];
    let fill = if selected {
        ACCENT
    } else if hovered {
        Color32::from_rgb(232, 196, 106)
    } else {
        Color32::from_rgb(145, 198, 224)
    };
    painter.add(egui::Shape::convex_polygon(
        points,
        fill,
        Stroke::new(1.0, Color32::from_rgb(12, 14, 18)),
    ));
}

/// The keyframe view. A VA pose frame stores position and rotation together,
/// so both channel rows operate on the same diamond at a tick. This is the
/// native data model, not a missing channel UI: dragging any diamond moves the
/// whole pose frame, exactly as the sampler evaluates it.
pub(super) fn animation_preview_panel(
    ui: &mut Ui,
    ctx: &Context,
    session: &mut Session,
    entry: &mut project::Entry,
) -> bool {
    let mut changed = false;
    if entry.animation_presets.is_empty() {
        ui.label(
            RichText::new("这个生物还没有动作预设。")
                .size(11.5)
                .color(MUTED),
        );
        if entry.animation_presets.len() < project::ANIMATION_PRESET_LIMIT
            && ui.button("＋ 新建动作预设").clicked()
        {
            let before = entry.animation_presets.clone();
            let id = super::super::animation::new_preset(entry);
            if let Some(preset) = entry
                .animation_presets
                .iter_mut()
                .find(|preset| preset.id == id)
            {
                if entry.kind == project::Kind::Creature {
                    add_missing_model_tracks(preset, &entry.model, entry.id);
                }
            }
            session.animation_preview_preset = Some(id);
            session.animation_track = None;
            session.tick = 0;
            session.playing_since = None;
            session.push_animation_undo(AnimationUndo {
                label: "新建动作预设".into(),
                before,
                after: entry.animation_presets.clone(),
                sequence: 0,
            });
            return true;
        }
        return false;
    }
    let mut preset_id = session
        .animation_preview_preset
        .filter(|id| {
            entry
                .animation_presets
                .iter()
                .any(|preset| preset.id == *id)
        })
        .unwrap_or_else(|| entry.animation_presets[0].id);
    let mut preset_name = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
        .map(|preset| preset.name.clone())
        .unwrap_or_default();
    let mut duration = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
        .map(|preset| preset.animation.duration)
        .unwrap_or(20);
    let mut easing = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
        .and_then(|preset| preset.animation.timeline.as_ref())
        .map(|timeline| timeline.easing)
        .unwrap_or_default();
    let mut preset_selection = preset_id;
    let mut duration_edit = duration;
    let mut easing_edit = easing;

    ui.horizontal(|ui| {
        ui.label(RichText::new("动画时间轴").size(13.0).strong().color(TEXT));
        ui.label(
            RichText::new("K 帧已保存到动作预设 · 分部件逐帧指令已通过 1.19.4 服务端验证")
                .size(10.5)
                .color(Color32::from_rgb(224, 179, 111)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("tick {}", session.tick))
                    .size(10.5)
                    .monospace()
                    .color(MUTED),
            );
        });
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("动作").size(11.0).color(MUTED));
        egui::ComboBox::from_id_salt("model animation preset")
            .selected_text(&preset_name)
            .width(130.0)
            .show_ui(ui, |ui| {
                for preset in &entry.animation_presets {
                    ui.selectable_value(&mut preset_selection, preset.id, &preset.name);
                }
            });
        if preset_selection != preset_id {
            preset_id = preset_selection;
            preset_name = entry
                .animation_presets
                .iter()
                .find(|preset| preset.id == preset_id)
                .map(|preset| preset.name.clone())
                .unwrap_or_default();
            duration = entry
                .animation_presets
                .iter()
                .find(|preset| preset.id == preset_id)
                .map(|preset| preset.animation.duration)
                .unwrap_or(20);
            easing = entry
                .animation_presets
                .iter()
                .find(|preset| preset.id == preset_id)
                .and_then(|preset| preset.animation.timeline.as_ref())
                .map(|timeline| timeline.easing)
                .unwrap_or_default();
            duration_edit = duration;
            easing_edit = easing;
            session.animation_preview_preset = Some(preset_id);
            session.animation_track = None;
            session.tick = 0;
            session.playing_since = None;
            session.key_drag = None;
        }
        ui.label(RichText::new("时长").size(11.0).color(MUTED));
        let duration_changed = ui
            .add(
                egui::DragValue::new(&mut duration_edit)
                    .range(1..=72_000)
                    .suffix(" tick"),
            )
            .changed();
        if duration_changed && duration_edit != duration {
            changed |= animation_edit(
                session,
                &mut entry.animation_presets,
                "修改动作时长",
                |presets| {
                    let Some(preset) = presets.iter_mut().find(|preset| preset.id == preset_id)
                    else {
                        return false;
                    };
                    preset.animation.duration = duration_edit;
                    true
                },
            );
            duration = duration_edit;
        }
        ui.label(RichText::new("插值").size(11.0).color(MUTED));
        egui::ComboBox::from_id_salt("animation easing")
            .selected_text(match easing_edit {
                project::AnimationEasing::Linear => "线性",
                project::AnimationEasing::Smooth => "平滑",
                project::AnimationEasing::Step => "阶跃",
            })
            .show_ui(ui, |ui| {
                for (value, label) in [
                    (project::AnimationEasing::Linear, "线性"),
                    (project::AnimationEasing::Smooth, "平滑"),
                    (project::AnimationEasing::Step, "阶跃"),
                ] {
                    ui.selectable_value(&mut easing_edit, value, label);
                }
            });
        if easing_edit != easing {
            changed |= animation_edit(
                session,
                &mut entry.animation_presets,
                "修改插值",
                |presets| {
                    let Some(timeline) = presets
                        .iter_mut()
                        .find(|preset| preset.id == preset_id)
                        .and_then(|preset| preset.animation.timeline.as_mut())
                    else {
                        return false;
                    };
                    timeline.easing = easing_edit;
                    true
                },
            );
            easing = easing_edit;
        }
        if let Some(started) = session.playing_since {
            let now = ctx.input(|input| input.time);
            session.tick = (((now - started).max(0.0) * 20.0) as u32) % (duration.max(1) + 1);
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        session.tick = session.tick.min(duration.max(1));
        if ui
            .button(if session.playing_since.is_some() {
                "暂停  Space"
            } else {
                "▶ 播放  Space"
            })
            .clicked()
        {
            let now = ctx.input(|input| input.time);
            session.playing_since = if session.playing_since.is_some() {
                None
            } else {
                Some(now - f64::from(session.tick) / 20.0)
            };
        }
        if ui
            .button("＋ K 帧")
            .on_hover_text("在时间指针处插入姿势关键帧；有前一帧时复制它的位置与旋转")
            .clicked()
        {
            if let Some(track) = active_animation_track(session, entry, preset_id) {
                let tick = session.tick;
                changed |= animation_edit(
                    session,
                    &mut entry.animation_presets,
                    "插入关键帧",
                    |presets| insert_animation_keyframe(presets, preset_id, track, tick),
                );
            }
        }
        if ui
            .button("删除此帧")
            .on_hover_text("删除当前轨道在时间指针处的关键帧")
            .clicked()
        {
            if let Some(track) = active_animation_track(session, entry, preset_id) {
                let tick = session.tick;
                changed |= animation_edit(
                    session,
                    &mut entry.animation_presets,
                    "删除关键帧",
                    |presets| delete_animation_keyframe(presets, preset_id, track, tick),
                );
            }
        }
    });
    let Some(track_id) = active_animation_track(session, entry, preset_id) else {
        ui.label(
            RichText::new("这个动作没有可编辑的模型轨道。")
                .size(11.0)
                .color(MUTED),
        );
        return changed;
    };
    let Some(preset) = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
    else {
        return changed;
    };
    let Some(timeline) = preset.animation.timeline.as_ref() else {
        return changed;
    };
    let mut rows = Vec::new();
    collect_timeline_rows(
        &entry.model,
        &preset.animation,
        timeline,
        None,
        0,
        &mut rows,
        &mut HashSet::new(),
    );
    if let Some(track) = timeline.tracks.iter().find(|track| {
        track.parent.is_none()
            && track.model_part.is_none()
            && track.subject == project::AnimationSubject::Project(entry.id)
    }) {
        let mut ticks: Vec<u32> = preset
            .animation
            .keyframes
            .iter()
            .filter(|frame| frame.actor == Some(track.id))
            .map(|frame| frame.tick)
            .collect();
        ticks.sort_unstable();
        ticks.dedup();
        rows.insert(
            0,
            TimelineRow {
                track: track.id,
                node: Uuid::nil(),
                depth: 0,
                name: if entry.kind == project::Kind::Block {
                    "整个方块".into()
                } else {
                    "整个资源".into()
                },
                is_group: true,
                visible: true,
                ticks,
            },
        );
    }
    if rows.is_empty() {
        ui.label(
            RichText::new("这个动作还没有绑定到模型部位的轨道。")
                .size(11.0)
                .color(MUTED),
        );
        return changed;
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} 个部位轨道 · 缩进显示父子层级", rows.len()))
                .size(10.5)
                .color(MUTED),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(node) = entry.model.node(
                rows.iter()
                    .find(|row| row.track == track_id)
                    .map(|row| row.node)
                    .unwrap_or(Uuid::nil()),
            ) {
                ui.label(
                    RichText::new(format!("当前 · {}", node.name))
                        .size(10.5)
                        .color(MUTED),
                );
            }
        });
    });
    let px_per_tick = 22.0f32;
    let ruler_height = 22.0;
    let row_height = 23.0;
    let label_width = 178.0;
    let timeline_padding = 18.0;
    let canvas_height = ruler_height + rows.len() as f32 * row_height + 5.0;
    egui::ScrollArea::both()
        .id_salt("animation timeline hierarchy")
        .max_height(ui.available_height().max(82.0))
        .show(ui, |ui| {
            let timeline_width = timeline_padding * 2.0 + duration as f32 * px_per_tick + 8.0;
            let width = (label_width + timeline_width).max(ui.available_width());
            let (rect, _) =
                ui.allocate_exact_size(vec2(width, canvas_height), egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 16, 20));
            let timeline_left = rect.left() + label_width;
            painter.rect_filled(
                Rect::from_min_max(rect.min, pos2(timeline_left, rect.bottom())),
                0.0,
                Color32::from_rgb(18, 20, 25),
            );
            painter.line_segment(
                [
                    pos2(timeline_left, rect.top()),
                    pos2(timeline_left, rect.bottom()),
                ],
                Stroke::new(1.0, SIDE_LINE),
            );
            for (index, row) in rows.iter().enumerate() {
                let top = rect.top() + ruler_height + index as f32 * row_height;
                let row_rect =
                    Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), row_height));
                let active = row.track == track_id;
                if active {
                    painter.rect_filled(
                        row_rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(61, 88, 55, 55),
                    );
                } else if index % 2 == 0 {
                    painter.rect_filled(row_rect, 0.0, Color32::from_rgb(17, 19, 24));
                }
                painter.line_segment(
                    [
                        pos2(rect.left(), top + row_height),
                        pos2(rect.right(), top + row_height),
                    ],
                    Stroke::new(0.5, Color32::from_rgb(33, 36, 43)),
                );
                // Indent guides make the real model parent chain visible even
                // when ancestors do not currently own a keyframe track.
                for level in 1..=row.depth {
                    let x = rect.left() + 9.0 + level as f32 * 11.0;
                    painter.line_segment(
                        [pos2(x, top), pos2(x, top + row_height)],
                        Stroke::new(0.5, Color32::from_rgb(46, 50, 60)),
                    );
                }
            }
            for tick in 0..=duration {
                let x = timeline_left + timeline_padding + tick as f32 * px_per_tick;
                if x > rect.right() - 2.0 {
                    break;
                }
                let major = tick % 5 == 0;
                painter.line_segment(
                    [
                        pos2(x, rect.top() + if major { 8.0 } else { 14.0 }),
                        pos2(x, rect.bottom() - 1.0),
                    ],
                    Stroke::new(
                        0.6,
                        if major {
                            Color32::from_gray(60)
                        } else {
                            Color32::from_gray(32)
                        },
                    ),
                );
                if major {
                    painter.text(
                        pos2(x + 3.0, rect.top() + 2.0),
                        Align2::LEFT_TOP,
                        tick.to_string(),
                        FontId::monospace(9.5),
                        MUTED,
                    );
                }
            }
            painter.text(
                pos2(rect.left() + 8.0, rect.top() + 5.0),
                Align2::LEFT_TOP,
                "模型大纲",
                FontId::proportional(9.5),
                MUTED,
            );
            let ruler_rect = Rect::from_min_max(
                pos2(timeline_left, rect.top()),
                pos2(rect.right(), rect.top() + ruler_height),
            );
            let ruler_response = ui.interact(
                ruler_rect,
                egui::Id::new(("animation-ruler", preset_id)),
                egui::Sense::click_and_drag(),
            );
            if (ruler_response.clicked() || ruler_response.dragged()) && session.key_drag.is_none()
            {
                if let Some(pointer) = ruler_response.interact_pointer_pos() {
                    session.tick = (((pointer.x - timeline_left - timeline_padding) / px_per_tick)
                        .round() as i64)
                        .clamp(0, i64::from(duration)) as u32;
                    session.playing_since = None;
                }
            }
            for (row_index, row) in rows.iter().enumerate() {
                let top = rect.top() + ruler_height + row_index as f32 * row_height;
                let label_rect = Rect::from_min_size(
                    pos2(rect.left() + 2.0, top + 1.0),
                    vec2(label_width - 8.0, row_height - 2.0),
                );
                let label_response = ui.interact(
                    label_rect,
                    egui::Id::new(("animation-row-label", preset_id, row.track)),
                    egui::Sense::click(),
                );
                let color = if row.track == track_id {
                    ACCENT
                } else if row.visible {
                    TEXT
                } else {
                    Color32::from_gray(95)
                };
                let indent = 9.0 + row.depth as f32 * 11.0;
                painter.text(
                    pos2(rect.left() + indent, top + row_height * 0.5),
                    Align2::LEFT_CENTER,
                    if row.is_group { "▣" } else { "◆" },
                    FontId::proportional(10.0),
                    if row.is_group {
                        Color32::from_rgb(126, 165, 224)
                    } else {
                        MUTED
                    },
                );
                painter.text(
                    pos2(rect.left() + indent + 16.0, top + row_height * 0.5),
                    Align2::LEFT_CENTER,
                    &row.name,
                    FontId::proportional(11.0),
                    color,
                );
                if label_response.clicked() {
                    session.animation_track = Some(row.track);
                    if row.node.is_nil() {
                        session.select_only(None);
                    } else if entry.model.node(row.node).is_some() {
                        session.select_only(Some(row.node));
                    }
                    session.playing_since = None;
                }
                for tick in &row.ticks {
                    let center = pos2(
                        timeline_left + timeline_padding + *tick as f32 * px_per_tick,
                        top + row_height * 0.5,
                    );
                    let id = egui::Id::new(("animation-keyframe-row", preset_id, row.track, *tick));
                    let marker = ui.interact(
                        Rect::from_center_size(center, vec2(18.0, row_height - 2.0)),
                        id,
                        egui::Sense::click_and_drag(),
                    );
                    draw_key_diamond(
                        &painter,
                        center,
                        row.track == track_id && session.tick == *tick,
                        marker.hovered(),
                    );
                    if marker.clicked() {
                        session.animation_track = Some(row.track);
                        if row.node.is_nil() {
                            session.select_only(None);
                        } else if entry.model.node(row.node).is_some() {
                            session.select_only(Some(row.node));
                        }
                        session.tick = *tick;
                        session.playing_since = None;
                    }
                    if marker.drag_started() {
                        if let Some(pointer) = ctx.input(|input| input.pointer.latest_pos()) {
                            session.animation_track = Some(row.track);
                            if row.node.is_nil() {
                                session.select_only(None);
                            } else if entry.model.node(row.node).is_some() {
                                session.select_only(Some(row.node));
                            }
                            session.key_drag = Some(KeyDrag {
                                track: row.track,
                                original_tick: *tick,
                                start_x: pointer.x,
                                before: entry.animation_presets.clone(),
                                changed: false,
                            });
                        }
                    }
                }
            }
            // While a diamond is dragged, derive its new integer tick from the
            // original snapshot. An occupied tick rejects the move instead of
            // silently overwriting another keyframe.
            if let Some(drag) = session.key_drag.as_ref() {
                if let Some(pointer) = ctx.input(|input| input.pointer.latest_pos()) {
                    let delta = ((pointer.x - drag.start_x) / px_per_tick).round() as i64;
                    let new_tick = (i64::from(drag.original_tick) + delta)
                        .clamp(0, i64::from(duration)) as u32;
                    if new_tick != drag.original_tick {
                        let mut restored = drag.before.clone();
                        if move_animation_keyframe(
                            &mut restored,
                            preset_id,
                            drag.track,
                            drag.original_tick,
                            new_tick,
                        ) {
                            entry.animation_presets = restored;
                            session.tick = new_tick;
                            session.playing_since = None;
                            if let Some(active) = session.key_drag.as_mut() {
                                active.changed = true;
                            }
                            changed = true;
                        }
                    } else {
                        entry.animation_presets = drag.before.clone();
                    }
                }
            }
            if session.key_drag.as_ref().is_some_and(|drag| drag.changed)
                && !ctx.input(|input| input.pointer.primary_down())
            {
                if let Some(drag) = session.key_drag.take() {
                    session.push_animation_undo(AnimationUndo {
                        label: "移动关键帧".into(),
                        before: drag.before,
                        after: entry.animation_presets.clone(),
                        sequence: 0,
                    });
                }
            }
            let playhead_x = timeline_left + timeline_padding + session.tick as f32 * px_per_tick;
            painter.line_segment(
                [
                    pos2(playhead_x, rect.top() + 10.0),
                    pos2(playhead_x, rect.bottom() - 2.0),
                ],
                Stroke::new(1.5, ACCENT),
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(playhead_x - 5.0, rect.top() + 1.0),
                    pos2(playhead_x + 5.0, rect.top() + 1.0),
                    pos2(playhead_x, rect.top() + 9.0),
                ],
                ACCENT,
                Stroke::NONE,
            ));
        });
    changed
}

struct TimelineRow {
    track: Uuid,
    node: Uuid,
    depth: usize,
    name: String,
    is_group: bool,
    visible: bool,
    ticks: Vec<u32>,
}

fn collect_timeline_rows(
    model: &ModelConfig,
    animation: &project::AnimationConfig,
    timeline: &project::AnimationTimeline,
    parent: Option<Uuid>,
    depth: usize,
    rows: &mut Vec<TimelineRow>,
    seen: &mut HashSet<Uuid>,
) {
    for node in model.children(parent) {
        if depth > 64 || !seen.insert(node.id) {
            continue;
        }
        if let Some(track) = timeline
            .tracks
            .iter()
            .find(|track| track.model_part == Some(node.id))
        {
            let mut ticks: Vec<u32> = animation
                .keyframes
                .iter()
                .filter(|frame| frame.actor == Some(track.id))
                .map(|frame| frame.tick)
                .collect();
            ticks.sort_unstable();
            ticks.dedup();
            rows.push(TimelineRow {
                track: track.id,
                node: node.id,
                depth,
                name: node.name.clone(),
                is_group: node.kind.is_group(),
                visible: node.visible,
                ticks,
            });
        }
        collect_timeline_rows(
            model,
            animation,
            timeline,
            Some(node.id),
            depth + 1,
            rows,
            seen,
        );
    }
}

fn animation_inspector(ui: &mut Ui, entry: &mut project::Entry, session: &mut Session) -> bool {
    let Some(preset_id) = session
        .animation_preview_preset
        .or_else(|| entry.animation_presets.first().map(|preset| preset.id))
    else {
        ui.label(
            RichText::new("先在时间轴选择动作。")
                .size(11.0)
                .color(MUTED),
        );
        return false;
    };
    let Some(track_id) = active_animation_track(session, entry, preset_id) else {
        return false;
    };
    let tick = session.tick;
    let frame = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
        .and_then(|preset| animation_keyframe_at(&preset.animation, track_id, tick))
        .cloned();
    let track_name = entry
        .animation_presets
        .iter()
        .find(|preset| preset.id == preset_id)
        .and_then(|preset| preset.animation.timeline.as_ref())
        .and_then(|timeline| timeline.tracks.iter().find(|track| track.id == track_id))
        .map(|track| {
            track
                .model_part
                .and_then(|node| entry.model.node(node))
                .map(|node| node.name.clone())
                .unwrap_or_else(|| track.name.clone())
        })
        .unwrap_or_else(|| "轨道".into());
    ui.label(
        RichText::new(format!("关键帧 · {track_name}"))
            .size(11.5)
            .strong(),
    );
    ui.label(
        RichText::new(format!("tick {tick} · 位置与旋转属于同一姿势帧"))
            .size(10.5)
            .color(MUTED),
    );
    let Some(frame) = frame else {
        ui.add_space(6.0);
        ui.label(
            RichText::new("这个时间点还没有关键帧。")
                .size(11.0)
                .color(MUTED),
        );
        if ui.button("＋ 在时间指针处插入").clicked() {
            return animation_edit(
                session,
                &mut entry.animation_presets,
                "插入关键帧",
                |presets| insert_animation_keyframe(presets, preset_id, track_id, tick),
            );
        }
        return false;
    };
    let mut changed = false;
    let mut position = frame.position;
    let mut rotation = frame.rotation;
    let mut roll = frame.roll;
    ui.separator();
    let position_changed = vector3_widget(ui, "位置", &mut position, 0.02);
    let rotation_changed = ui
        .horizontal(|ui| {
            ui.label(RichText::new("旋转").size(11.0).color(MUTED));
            let mut dirty = false;
            dirty |= ui
                .add(
                    egui::DragValue::new(&mut rotation[0])
                        .prefix("偏航 ")
                        .suffix("°")
                        .speed(0.5),
                )
                .changed();
            dirty |= ui
                .add(
                    egui::DragValue::new(&mut rotation[1])
                        .prefix("俯仰 ")
                        .suffix("°")
                        .speed(0.5),
                )
                .changed();
            dirty |= ui
                .add(
                    egui::DragValue::new(&mut roll)
                        .prefix("横滚 ")
                        .suffix("°")
                        .speed(0.5),
                )
                .changed();
            dirty
        })
        .inner;
    if position_changed || rotation_changed {
        changed |= animation_edit(
            session,
            &mut entry.animation_presets,
            "编辑关键帧",
            |presets| {
                let Some(config) = presets
                    .iter_mut()
                    .find(|preset| preset.id == preset_id)
                    .map(|preset| &mut preset.animation)
                else {
                    return false;
                };
                if let Some(frame) = config
                    .keyframes
                    .iter_mut()
                    .find(|frame| frame.actor == Some(track_id) && frame.tick == tick)
                {
                    frame.position = position;
                    frame.rotation = rotation;
                    frame.roll = roll;
                    true
                } else {
                    false
                }
            },
        );
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button("删除此帧").clicked() {
            changed |= animation_edit(
                session,
                &mut entry.animation_presets,
                "删除关键帧",
                |presets| delete_animation_keyframe(presets, preset_id, track_id, tick),
            );
        }
        ui.label(
            RichText::new("拖动时间轴菱形移动整帧")
                .size(10.5)
                .color(MUTED),
        );
    });
    changed
}
