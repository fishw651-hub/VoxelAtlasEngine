use super::*;
use crate::app::model_viewport::{project_point, OrbitCamera};
use crate::model::{cube_corners, ModelScene};
use eframe::egui::Pos2;
use glam::{Mat4, Vec2, Vec3};

pub(super) fn model_viewport_ui(
    ui: &mut Ui,
    ctx: &Context,
    wgpu: Option<&egui_wgpu::RenderState>,
    entry: &mut project::Entry,
    session: &mut Session,
    profile: ModelProfile,
    rect: Rect,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(rect.size(), egui::Sense::click_and_drag());
    let mut changed = false;
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return false;
    }
    let aspect = rect.width() / rect.height().max(1.0);
    let poses = if session.mode == Mode::Animate {
        preview_pose_map(entry, session.animation_preview_preset, session.tick)
    } else {
        PoseMap::new()
    };
    let evaluator = ModelEvaluator::new(&entry.model, profile, &poses);
    let scene = evaluator.scene();
    if session.need_frame {
        if let Some(primary) = session
            .selection_primary()
            .filter(|_| session.frame_selection)
        {
            let positions: Vec<_> = std::iter::once(primary)
                .chain(entry.model.descendants(primary))
                .filter_map(|id| {
                    entry
                        .model
                        .node(id)
                        .and_then(|node| node.kind.cube())
                        .map(|cube| (id, cube))
                })
                .filter_map(|(id, cube)| {
                    let geom = evaluator.cube(entry.model.node(id)?, cube);
                    Some((
                        geom.corners
                            .iter()
                            .copied()
                            .fold(Vec3::splat(f32::INFINITY), Vec3::min),
                        geom.corners
                            .iter()
                            .copied()
                            .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max),
                    ))
                })
                .collect();
            if !positions.is_empty() {
                let min = positions
                    .iter()
                    .fold(Vec3::splat(f32::INFINITY), |a, b| a.min(b.0));
                let max = positions
                    .iter()
                    .fold(Vec3::splat(f32::NEG_INFINITY), |a, b| a.max(b.1));
                session.camera.frame(min, max, aspect);
            } else {
                session
                    .camera
                    .frame(scene.bounds_min, scene.bounds_max, aspect);
            }
        } else {
            session
                .camera
                .frame(scene.bounds_min, scene.bounds_max, aspect);
        }
        session.frame_selection = false;
        session.need_frame = false;
    }
    let view_proj = session.camera.view_projection(aspect);
    let pixels_per_point = ctx.pixels_per_point();
    let width = (rect.width() * pixels_per_point).round().max(1.0) as u32;
    let height = (rect.height() * pixels_per_point).round().max(1.0) as u32;

    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgb(10, 11, 14));
    let mut texture_id = None;
    if let Some(state) = wgpu {
        let gpu = session
            .gpu
            .get_or_insert_with(|| model_viewport::ModelGpu::new(state));
        texture_id = gpu.render(
            state,
            &entry.model,
            &scene,
            session.texture_revision,
            &view_proj,
            width,
            height,
        );
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    // The grid is painted beneath the transparent offscreen target. Opaque
    // model pixels cover it; depth does the rest inside the target itself.
    draw_floor_grid(&painter, rect, &view_proj);
    if let Some(texture_id) = texture_id {
        ui.painter().image(
            texture_id,
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "正在初始化模型视口…",
            FontId::proportional(13.0),
            MUTED,
        );
    }
    draw_selection_outlines(&painter, rect, &view_proj, &scene, session);

    // Navigation: the same mouse map as the map viewport so switching windows
    // does not change muscle memory. Left-button remains reserved for tools.
    if response.dragged_by(egui::PointerButton::Secondary) {
        let delta = ui.input(|input| input.pointer.delta());
        session.camera.orbit(delta.x, delta.y);
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        let delta = ui.input(|input| input.pointer.delta());
        session.camera.pan(delta.x, delta.y, rect.height());
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.raw_scroll_delta.y);
        if scroll.abs() > 0.01 {
            session.camera.zoom(scroll);
        }
    }

    let aspect = rect.width() / rect.height().max(1.0);
    let view_proj = session.camera.view_projection(aspect);
    let pointer = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos());
    let primary_pressed =
        ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary));
    let primary_down = ui.input(|input| input.pointer.primary_down());
    let alt = ui.input(|input| input.modifiers.alt);
    let ctrl = ui.input(|input| input.modifiers.ctrl || input.modifiers.command);
    let pointer_latest = ui.input(|input| input.pointer.latest_pos());

    let pick_pointer = ui
        .input(|input| input.pointer.hover_pos())
        .or(pointer_latest)
        .or(pointer);
    let mut picked_node = None;
    if let Some(pointer) = pick_pointer {
        if rect.contains(pointer) {
            let ndc = Vec2::new(
                (pointer.x - rect.left()) / rect.width() * 2.0 - 1.0,
                1.0 - (pointer.y - rect.top()) / rect.height() * 2.0,
            );
            let (origin, direction) = session.camera.ray(aspect, ndc);
            let hits = evaluator.hit_test(origin, direction);
            picked_node = hits.into_iter().find(|hit| {
                entry
                    .model
                    .node(hit.node_id)
                    .is_some_and(|node| !node.locked)
            });
        }
    }
    if response.hovered() && session.gesture.is_none() {
        session.hover = picked_node.as_ref().map(|hit| hit.node_id);
    }

    // Painting on the 3D surface resolves the exact hit face through the same
    // UV mapping as the renderer, then writes the one shared texture.
    if session.mode == Mode::Paint && primary_down && !alt {
        if let Some(hit) = &picked_node {
            if let Some(node) = entry.model.node(hit.node_id) {
                if let Some(cube) = node.kind.cube() {
                    let coord = face_texture_coordinate(
                        cube,
                        hit.face,
                        hit.local_point,
                        entry.model.texture_width,
                        entry.model.texture_height,
                    );
                    let tx = coord.x.floor().max(0.0) as u32;
                    let ty = coord.y.floor().max(0.0) as u32;
                    let tx = tx.min(entry.model.texture_width.saturating_sub(1));
                    let ty = ty.min(entry.model.texture_height.saturating_sub(1));
                    let painting = session
                        .gesture
                        .as_ref()
                        .is_some_and(|gesture| matches!(gesture.kind, GestureKind::Paint));
                    if !painting && session.gesture.is_none() {
                        session.begin_gesture("在模型上绘制", &entry.model, GestureKind::Paint);
                        session.gesture.as_mut().unwrap().drag = Some(DragAction::Paint {
                            last: None,
                            pick_only: session.paint.tool == PaintTool::Pick,
                            surface: None,
                        });
                    }
                    let paint_state = session.gesture.as_ref().and_then(|gesture| {
                        if !matches!(gesture.kind, GestureKind::Paint) {
                            return None;
                        }
                        match gesture.drag.as_ref() {
                            Some(DragAction::Paint {
                                last,
                                pick_only,
                                surface,
                            }) => Some((*last, *pick_only, *surface)),
                            _ => None,
                        }
                    });
                    if let Some((last, pick_only, last_surface)) = paint_state {
                        let tool = session.paint.tool;
                        let brush_color = session.paint.color;
                        let brush_size = session.paint.brush_size.max(1);
                        let mut stroke_changed = false;
                        if pick_only || tool == PaintTool::Pick {
                            if let Some(pixel) = entry.model.texture_pixel(tx, ty) {
                                session.paint.color = pixel;
                                session.paint.tool = PaintTool::Brush;
                                remember_color(session);
                            }
                        } else if tool == PaintTool::Fill {
                            if last.is_none() {
                                if let Some(pixel) = entry.model.texture_pixel(tx, ty) {
                                    let replacement = if tool == PaintTool::Erase {
                                        [0, 0, 0, 0]
                                    } else {
                                        brush_color
                                    };
                                    stroke_changed |= super::panels::fill_texture(
                                        &mut entry.model,
                                        tx,
                                        ty,
                                        pixel,
                                        replacement,
                                    );
                                }
                            }
                        } else {
                            let color = if tool == PaintTool::Erase {
                                [0, 0, 0, 0]
                            } else {
                                brush_color
                            };
                            let current_surface = Some((hit.node_id, hit.face));
                            let points = if last.is_some() && last_surface == current_surface {
                                super::panels::line_pixels(last.unwrap_or([tx, ty]), [tx, ty])
                            } else {
                                vec![[tx, ty]]
                            };
                            for [px, py] in points {
                                stroke_changed |= super::panels::brush_square(
                                    &mut entry.model,
                                    px,
                                    py,
                                    brush_size,
                                    color,
                                );
                            }
                        }
                        if let Some(gesture) = session.gesture.as_mut() {
                            gesture.changed |= stroke_changed;
                            if let Some(DragAction::Paint { last, .. }) = gesture.drag.as_mut() {
                                *last = Some([tx, ty]);
                            }
                            if let Some(DragAction::Paint { surface, .. }) = gesture.drag.as_mut() {
                                *surface = Some((hit.node_id, hit.face));
                            }
                        }
                        if stroke_changed {
                            session.texture_revision = session.texture_revision.wrapping_add(1);
                            changed = true;
                        }
                    }
                }
            }
        } else if session.gesture.is_some() {
            // Keep capturing until release so a stroke leaving the silhouette
            // finishes as one undo entry instead of starting another.
        }
    }

    let mut gizmo_hit: Option<DragAction> = None;
    if session.mode == Mode::Model {
        if let Some(pointer) = pointer {
            if response.hovered() && session.gesture.is_none() {
                gizmo_hit = hit_gizmo(
                    pointer,
                    rect,
                    &view_proj,
                    &entry.model,
                    session,
                    profile,
                    alt,
                );
            }
        }
        draw_gizmo(&painter, rect, &view_proj, &entry.model, session, profile);
    }

    if matches!(session.mode, Mode::Model | Mode::Animate) && primary_pressed && response.hovered()
    {
        if session.gesture.is_none() {
            if let Some(action) = gizmo_hit {
                let label = match action {
                    DragAction::Move { .. } => "移动部件",
                    DragAction::Resize { .. } => "缩放立方体",
                    DragAction::Rotate { .. } => "旋转部件",
                    DragAction::Pivot { .. } => "移动轴心",
                    _ => "变换",
                };
                session.begin_gesture(label, &entry.model, GestureKind::Transform);
                session.gesture.as_mut().unwrap().drag = Some(action);
            } else if let Some(pointer) = pointer {
                if let Some(hit) = &picked_node {
                    let hit_id = hit.node_id;
                    let was_selected = session.selected.contains(&hit_id);
                    if ctrl {
                        session.toggle_selected(hit_id);
                    } else if !was_selected {
                        session.select_only(Some(hit_id));
                    }
                    if session.mode == Mode::Model
                        && session.selected.contains(&hit_id)
                        && session.tool == Tool::Move
                    {
                        let start = session.selection_pivot_for_view(&entry.model);
                        session.begin_gesture("移动部件", &entry.model, GestureKind::Transform);
                        session.gesture.as_mut().unwrap().drag = Some(DragAction::Move {
                            axis: None,
                            start: pointer,
                            pivot: start,
                            plane: true,
                        });
                    } else if session.mode == Mode::Model
                        && session.selected.contains(&hit_id)
                        && session.tool == Tool::Rotate
                    {
                        let forward =
                            (session.camera.target - session.camera.eye()).normalize_or_zero();
                        let axis = if forward.y.abs() > 0.75 { 0 } else { 1 };
                        if can_rotate_axis(&entry.model, session, profile, axis) {
                            if let Some(node_id) = session.selection_primary() {
                                if let Some(node) = entry.model.node(node_id) {
                                    let start_rotation = match &node.kind {
                                        NodeKind::Cube(cube) => cube.rotation,
                                        NodeKind::Group(group) => group.rotation,
                                    };
                                    let pivot = session.selection_pivot_for_view(&entry.model);
                                    if let Some(center) = project_point(&view_proj, pivot, rect) {
                                        session.begin_gesture(
                                            "旋转部件",
                                            &entry.model,
                                            GestureKind::Transform,
                                        );
                                        session.gesture.as_mut().unwrap().drag =
                                            Some(DragAction::Rotate {
                                                node: node_id,
                                                axis,
                                                start: pointer,
                                                start_angle: (pointer - center).angle(),
                                                start_rotation,
                                                pivot,
                                            });
                                    }
                                }
                            }
                        }
                    }
                } else if !ctrl {
                    session.select_only(None);
                }
            }
        }
    }

    // Drag updates always derive from the document snapshot taken at the start
    // of the gesture, never from the previous frame's result.
    if let Some(gesture) = session.gesture.as_ref() {
        if matches!(gesture.kind, GestureKind::Transform) && primary_down {
            if let (Some(pointer_now), Some(action)) = (pointer_latest, gesture.drag.clone()) {
                apply_transform_drag(
                    session,
                    &mut entry.model,
                    profile,
                    rect,
                    &view_proj,
                    pointer_now,
                    ctrl,
                    alt,
                    action,
                );
                changed = true;
            }
        }
    }
    if primary_down && session.gesture.is_some() {
        ctx.request_repaint();
    }

    // Viewport orientation label and a compact legend.
    painter.text(
        rect.left_bottom() + vec2(12.0, -9.0),
        Align2::LEFT_BOTTOM,
        "右键旋转 · 中键平移 · 滚轮缩放",
        FontId::proportional(10.5),
        MUTED,
    );
    if session.mode == Mode::Paint {
        painter.text(
            rect.right_bottom() + vec2(-12.0, -9.0),
            Align2::RIGHT_BOTTOM,
            "在模型表面绘制 · Alt 取色",
            FontId::proportional(10.5),
            MUTED,
        );
    }
    session.current_viewport = Some((rect, view_proj, aspect));
    draw_hover_info(&painter, rect, session, &entry.model);
    changed
}

fn draw_hover_info(painter: &egui::Painter, rect: Rect, session: &Session, model: &ModelConfig) {
    if let Some(hover) = session.hover {
        if let Some(node) = model.node(hover) {
            let text = if node.kind.is_group() {
                format!("{} · 组", node.name)
            } else {
                node.name.clone()
            };
            painter.text(
                rect.left_top() + vec2(12.0, 10.0),
                Align2::LEFT_TOP,
                text,
                FontId::proportional(11.0),
                Color32::from_gray(190),
            );
        }
    }
}

fn draw_floor_grid(painter: &egui::Painter, rect: Rect, view_proj: &Mat4) {
    let line = Color32::from_rgba_unmultiplied(160, 174, 188, 22);
    let major = Color32::from_rgba_unmultiplied(170, 190, 206, 40);
    for index in -16..=32 {
        let color = if index % 16 == 0 { major } else { line };
        let offset = index as f32;
        if let (Some(a), Some(b)) = (
            project_point(view_proj, Vec3::new(offset, 0.0, -16.0), rect),
            project_point(view_proj, Vec3::new(offset, 0.0, 32.0), rect),
        ) {
            painter.line_segment([a, b], Stroke::new(0.6, color));
        }
        if let (Some(a), Some(b)) = (
            project_point(view_proj, Vec3::new(-16.0, 0.0, offset), rect),
            project_point(view_proj, Vec3::new(32.0, 0.0, offset), rect),
        ) {
            painter.line_segment([a, b], Stroke::new(0.6, color));
        }
    }
    let origin = Vec3::ZERO;
    for (axis, color) in [(Vec3::X, AXIS_X), (Vec3::Y, AXIS_Y), (Vec3::Z, AXIS_Z)] {
        if let (Some(a), Some(b)) = (
            project_point(view_proj, origin, rect),
            project_point(view_proj, origin + axis * 8.0, rect),
        ) {
            painter.line_segment([a, b], Stroke::new(1.5, color.gamma_multiply(0.8)));
        }
    }
}

fn draw_selection_outlines(
    painter: &egui::Painter,
    rect: Rect,
    view_proj: &Mat4,
    scene: &ModelScene,
    session: &Session,
) {
    let edges = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    for cube in &scene.cubes {
        if !cube.visible {
            continue;
        }
        let selected = session.selected.contains(&cube.node_id);
        let hovered = session.hover == Some(cube.node_id);
        if !selected && !hovered {
            continue;
        }
        let color = if selected {
            ACCENT
        } else {
            Color32::from_rgb(235, 209, 132)
        };
        let width = if selected { 1.5 } else { 1.0 };
        for (a, b) in edges {
            if let (Some(pa), Some(pb)) = (
                project_point(view_proj, cube.corners[a], rect),
                project_point(view_proj, cube.corners[b], rect),
            ) {
                painter.line_segment([pa, pb], Stroke::new(width, color));
            }
        }
    }
}

fn selection_pivot(model: &ModelConfig, session: &Session) -> Option<(Vec3, Uuid)> {
    let primary = session.selection_primary()?;
    let node = model.node(primary)?;
    let poses = PoseMap::new();
    let evaluator = ModelEvaluator::new(model, ModelProfile::Rigged, &poses);
    let local = match &node.kind {
        NodeKind::Group(group) => Vec3::from_array(group.origin),
        NodeKind::Cube(cube) => Vec3::from_array(cube.origin),
    };
    Some((
        evaluator.world_matrix(primary).transform_point3(local),
        primary,
    ))
}

impl Session {
    fn selection_pivot_for_view(&self, model: &ModelConfig) -> Vec3 {
        selection_pivot(model, self)
            .map(|(p, _)| p)
            .unwrap_or(Vec3::ZERO)
    }
}

fn units_per_pixel(camera: &OrbitCamera, pivot: Vec3, rect: Rect) -> f32 {
    if camera.orthographic {
        camera.distance * 0.9 / rect.height().max(1.0)
    } else {
        let forward = (camera.target - camera.eye()).normalize_or_zero();
        let depth = (pivot - camera.eye()).dot(forward).abs().max(0.2);
        2.0 * depth * 21f32.to_radians().tan() / rect.height().max(1.0)
    }
}

fn gizmo_axes(session: &Session, model: &ModelConfig) -> Option<(Vec3, [Vec3; 3])> {
    let (pivot, _) = selection_pivot(model, session)?;
    Some((pivot, [Vec3::X, Vec3::Y, Vec3::Z]))
}

fn draw_gizmo(
    painter: &egui::Painter,
    rect: Rect,
    view_proj: &Mat4,
    model: &ModelConfig,
    session: &Session,
    profile: ModelProfile,
) {
    if session.selected.is_empty()
        || session
            .gesture
            .as_ref()
            .is_some_and(|g| matches!(g.kind, GestureKind::Paint | GestureKind::Uv))
    {
        return;
    }
    match session.tool {
        Tool::Move | Tool::Pivot => {
            let Some((pivot, axes)) = gizmo_axes(session, model) else {
                return;
            };
            let Some(center) = project_point(view_proj, pivot, rect) else {
                return;
            };
            let unit = units_per_pixel(&session.camera, pivot, rect);
            let length = unit * 48.0;
            for (index, axis) in axes.iter().enumerate() {
                let end = pivot + *axis * length;
                let Some(end_screen) = project_point(view_proj, end, rect) else {
                    continue;
                };
                let color = [AXIS_X, AXIS_Y, AXIS_Z][index];
                painter.line_segment([center, end_screen], Stroke::new(2.0, color));
                painter.circle_filled(end_screen, 4.0, color);
                let label_pos = end_screen + (end_screen - center).normalized() * 11.0;
                painter.text(
                    label_pos,
                    Align2::CENTER_CENTER,
                    ["X", "Y", "Z"][index],
                    FontId::proportional(10.0),
                    color,
                );
            }
            painter.circle_stroke(center, 6.0, Stroke::new(1.5, Color32::from_gray(190)));
            painter.circle_filled(center, 2.0, Color32::from_gray(220));
        }
        Tool::Resize => {
            let Some(id) = session.selection_primary() else {
                return;
            };
            let Some(node) = model.node(id) else { return };
            let Some(cube) = node.kind.cube() else { return };
            let poses = PoseMap::new();
            let evaluator = ModelEvaluator::new(model, ModelProfile::Rigged, &poses);
            let matrix = evaluator.world_matrix(id);
            let corners = cube_corners(cube);
            let min = Vec3::from_array(cube.from).min(Vec3::from_array(cube.to));
            let max = Vec3::from_array(cube.from).max(Vec3::from_array(cube.to));
            let center = (min + max) * 0.5;
            for axis in 0..3 {
                for (is_max, color) in [
                    (false, Color32::from_gray(180)),
                    (true, [AXIS_X, AXIS_Y, AXIS_Z][axis]),
                ] {
                    let mut point = center;
                    point[axis] = if is_max { max[axis] } else { min[axis] };
                    let world = matrix.transform_point3(point);
                    if let Some(screen) = project_point(view_proj, world, rect) {
                        let size = 7.0;
                        let handle = Rect::from_center_size(screen, vec2(size, size));
                        painter.rect_filled(handle, 2.0, color);
                        painter.rect_stroke(
                            handle,
                            2.0,
                            Stroke::new(1.0, Color32::from_rgb(13, 14, 17)),
                            StrokeKind::Inside,
                        );
                    }
                }
            }
            let _ = corners;
            let _ = profile;
        }
        Tool::Rotate => {
            let Some((pivot, _)) = selection_pivot(model, session) else {
                return;
            };
            let Some(center) = project_point(view_proj, pivot, rect) else {
                return;
            };
            let unit = units_per_pixel(&session.camera, pivot, rect);
            let radius = unit * 63.0;
            for (axis, color) in [AXIS_X, AXIS_Y, AXIS_Z].into_iter().enumerate() {
                if !can_rotate_axis(model, session, profile, axis) {
                    continue;
                }
                let (u, v) = match axis {
                    0 => (Vec3::Y, Vec3::Z),
                    1 => (Vec3::X, Vec3::Z),
                    _ => (Vec3::X, Vec3::Y),
                };
                let steps = 64;
                let mut previous: Option<Pos2> = None;
                for step in 0..=steps {
                    let angle = std::f32::consts::TAU * step as f32 / steps as f32;
                    let point = pivot + (u * angle.cos() + v * angle.sin()) * radius;
                    let screen = project_point(view_proj, point, rect);
                    if let (Some(a), Some(b)) = (previous, screen) {
                        if (a - center).length() < rect.width().max(rect.height()) * 1.5 {
                            painter
                                .line_segment([a, b], Stroke::new(1.4, color.gamma_multiply(0.9)));
                        }
                    }
                    previous = screen;
                }
            }
        }
    }
}

fn point_segment_distance(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let denom = ab.length_sq();
    if denom < 1e-5 {
        return point.distance(a);
    }
    let t = ((point - a).dot(ab) / denom).clamp(0.0, 1.0);
    point.distance(a + ab * t)
}

fn hit_gizmo(
    pointer: Pos2,
    rect: Rect,
    view_proj: &Mat4,
    model: &ModelConfig,
    session: &Session,
    profile: ModelProfile,
    alt: bool,
) -> Option<DragAction> {
    let (pivot, axes) = gizmo_axes(session, model)?;
    let center = project_point(view_proj, pivot, rect)?;
    let unit = units_per_pixel(&session.camera, pivot, rect);
    match session.tool {
        Tool::Move | Tool::Pivot => {
            let length = unit * 48.0;
            let mut best: Option<(f32, usize)> = None;
            for (index, axis) in axes.iter().enumerate() {
                let end = project_point(view_proj, pivot + *axis * length, rect)?;
                let distance = point_segment_distance(pointer, center, end);
                if distance < 9.0 && best.is_none_or(|(d, _)| distance < d) {
                    best = Some((distance, index));
                }
            }
            if let Some((_, axis)) = best {
                return Some(if session.tool == Tool::Move {
                    DragAction::Move {
                        axis: Some(axis),
                        start: pointer,
                        pivot,
                        plane: false,
                    }
                } else {
                    DragAction::Pivot {
                        axis: Some(axis),
                        start: pointer,
                        pivot,
                    }
                });
            }
            if pointer.distance(center) < 12.0 {
                return Some(if session.tool == Tool::Move {
                    DragAction::Move {
                        axis: None,
                        start: pointer,
                        pivot,
                        plane: true,
                    }
                } else {
                    DragAction::Pivot {
                        axis: None,
                        start: pointer,
                        pivot,
                    }
                });
            }
        }
        Tool::Resize => {
            let id = session.selection_primary()?;
            let node = model.node(id)?;
            let cube = node.kind.cube()?;
            let poses = PoseMap::new();
            let evaluator = ModelEvaluator::new(model, profile, &poses);
            let matrix = evaluator.world_matrix(id);
            let min = Vec3::from_array(cube.from).min(Vec3::from_array(cube.to));
            let max = Vec3::from_array(cube.from).max(Vec3::from_array(cube.to));
            let center = (min + max) * 0.5;
            for axis in 0..3 {
                for is_max in [false, true] {
                    let mut point = center;
                    point[axis] = if is_max { max[axis] } else { min[axis] };
                    let screen = project_point(view_proj, matrix.transform_point3(point), rect)?;
                    if pointer.distance(screen) < 11.0 {
                        return Some(DragAction::Resize {
                            node: id,
                            axis,
                            max_side: is_max,
                            start: pointer,
                        });
                    }
                }
            }
            let _ = alt;
        }
        Tool::Rotate => {
            let (_, _) = selection_pivot(model, session)?;
            let radius = unit * 63.0;
            let mut best: Option<(f32, usize)> = None;
            for axis in 0..3 {
                if !can_rotate_axis(model, session, profile, axis) {
                    continue;
                }
                let (u, v) = match axis {
                    0 => (Vec3::Y, Vec3::Z),
                    1 => (Vec3::X, Vec3::Z),
                    _ => (Vec3::X, Vec3::Y),
                };
                let steps = 64;
                let mut previous: Option<Pos2> = None;
                for step in 0..=steps {
                    let angle = std::f32::consts::TAU * step as f32 / steps as f32;
                    let point = pivot + (u * angle.cos() + v * angle.sin()) * radius;
                    let screen = project_point(view_proj, point, rect);
                    if let (Some(a), Some(b)) = (previous, screen) {
                        let distance = point_segment_distance(pointer, a, b);
                        if distance < 11.0 && best.is_none_or(|(old, _)| distance < old) {
                            best = Some((distance, axis));
                        }
                    }
                    previous = screen;
                }
            }
            if let Some((_, axis)) = best {
                let node_id = session.selection_primary()?;
                let node = model.node(node_id)?;
                let start_rotation = match &node.kind {
                    NodeKind::Cube(cube) => cube.rotation,
                    NodeKind::Group(group) => group.rotation,
                };
                let start_angle = (pointer - center).angle();
                return Some(DragAction::Rotate {
                    node: node_id,
                    axis,
                    start: pointer,
                    start_angle,
                    start_rotation,
                    pivot,
                });
            }
        }
    }
    None
}

fn can_rotate_axis(
    model: &ModelConfig,
    session: &Session,
    profile: ModelProfile,
    axis: usize,
) -> bool {
    let Some(id) = session.selection_primary() else {
        return false;
    };
    let Some(node) = model.node(id) else {
        return false;
    };
    if node.locked {
        return false;
    }
    match &node.kind {
        NodeKind::Group(_) => profile.is_rigged(),
        NodeKind::Cube(cube) => {
            let active: Vec<_> = cube
                .rotation
                .iter()
                .enumerate()
                .filter(|(_, value)| value.abs() > 0.001)
                .collect();
            active.is_empty() || (active.len() == 1 && active[0].0 == axis)
        }
    }
}

fn apply_transform_drag(
    session: &mut Session,
    model: &mut ModelConfig,
    profile: ModelProfile,
    rect: Rect,
    view_proj: &Mat4,
    pointer_now: Pos2,
    ctrl: bool,
    alt: bool,
    action: DragAction,
) {
    session.restore_gesture_before(model);
    let Some(gesture) = session.gesture.as_ref() else {
        return;
    };
    let before = gesture.before.clone();
    let Some((pivot, _)) = selection_pivot(&before, session) else {
        return;
    };
    let unit = units_per_pixel(&session.camera, pivot, rect);
    let mut changed = false;
    match action {
        DragAction::Move {
            axis,
            start,
            pivot,
            plane,
        } => {
            let delta_px = pointer_now - start;
            let world_delta = if let Some(axis) = axis {
                let dir_world = [Vec3::X, Vec3::Y, Vec3::Z][axis];
                let end = project_point(view_proj, pivot + dir_world, rect).unwrap_or(start);
                let start_projected = project_point(view_proj, pivot, rect).unwrap_or(start);
                let screen = end - start_projected;
                let len = screen.length().max(0.001);
                let amount = delta_px.dot(screen / len) * (1.0 / len);
                dir_world * amount
            } else if plane {
                let forward = (session.camera.target - session.camera.eye()).normalize_or_zero();
                let right = forward.cross(Vec3::Y).normalize_or_zero();
                let up = right.cross(forward).normalize_or_zero();
                (-right * delta_px.x + up * delta_px.y) * unit
            } else {
                return;
            };
            let world_delta = if !ctrl {
                snap_vector(world_delta, 1.0)
            } else {
                world_delta
            };
            translate_selection(model, &before, session, profile, world_delta);
            changed = world_delta.length_squared() > 0.000001;
        }
        DragAction::Pivot { axis, start, pivot } => {
            let delta_px = pointer_now - start;
            let world_delta = if let Some(axis) = axis {
                let dir_world = [Vec3::X, Vec3::Y, Vec3::Z][axis];
                let a = project_point(view_proj, pivot, rect).unwrap_or(start);
                let b = project_point(view_proj, pivot + dir_world, rect).unwrap_or(start);
                let screen = b - a;
                let len = screen.length().max(0.001);
                dir_world * (delta_px.dot(screen / len) * (1.0 / len))
            } else {
                let forward = (session.camera.target - session.camera.eye()).normalize_or_zero();
                let right = forward.cross(Vec3::Y).normalize_or_zero();
                let up = right.cross(forward).normalize_or_zero();
                (-right * delta_px.x + up * delta_px.y) * unit
            };
            let world_delta = if !ctrl {
                snap_vector(world_delta, 1.0)
            } else {
                world_delta
            };
            move_pivots(model, &before, session, profile, world_delta);
            changed = world_delta.length_squared() > 0.000001;
        }
        DragAction::Resize {
            node,
            axis,
            max_side,
            start,
        } => {
            let before_node = before.node(node);
            let Some(cube) = before_node.and_then(|node| node.kind.cube()) else {
                return;
            };
            let poses = PoseMap::new();
            let evaluator = ModelEvaluator::new(&before, profile, &poses);
            let matrix = evaluator.world_matrix(node);
            let min = Vec3::from_array(cube.from).min(Vec3::from_array(cube.to));
            let max = Vec3::from_array(cube.from).max(Vec3::from_array(cube.to));
            let center = (min + max) * 0.5;
            let mut edge = center;
            edge[axis] = if max_side { max[axis] } else { min[axis] };
            let edge_world = matrix.transform_point3(edge);
            let positive_world = matrix.transform_point3(
                center
                    + Vec3::from_array(match axis {
                        0 => [1.0, 0.0, 0.0],
                        1 => [0.0, 1.0, 0.0],
                        _ => [0.0, 0.0, 1.0],
                    }),
            );
            let positive_screen = project_point(view_proj, positive_world, rect).unwrap_or(start);
            let center_screen =
                project_point(view_proj, matrix.transform_point3(center), rect).unwrap_or(start);
            let edge_direction = (positive_screen - center_screen).normalized();
            let movement = (pointer_now - start).dot(edge_direction)
                * unit
                * (if max_side { 1.0 } else { -1.0 });
            let adjusted = if ctrl {
                movement
            } else {
                (movement / 1.0).round()
            };
            if let Some(cube) = model.node_mut(node).and_then(|node| node.kind.cube_mut()) {
                let old = [cube.from[axis], cube.to[axis]];
                let mut low = old[0].min(old[1]);
                let mut high = old[0].max(old[1]);
                if alt {
                    low -= adjusted;
                    high += adjusted;
                    if high - low < 0.1 {
                        let mid = (low + high) * 0.5;
                        low = mid - 0.05;
                        high = mid + 0.05;
                    }
                } else if max_side {
                    high += adjusted;
                    if high - low < 0.1 {
                        high = low + 0.1;
                    }
                } else {
                    low += adjusted;
                    if high - low < 0.1 {
                        low = high - 0.1;
                    }
                }
                // Keep the original ordering when the source had reversed corners.
                if cube.from[axis] <= cube.to[axis] {
                    cube.from[axis] = low;
                    cube.to[axis] = high;
                } else {
                    cube.from[axis] = high;
                    cube.to[axis] = low;
                }
                changed = (low - old[0].min(old[1])).abs() > 0.001
                    || (high - old[0].max(old[1])).abs() > 0.001;
            }
            let _ = edge_world;
        }
        DragAction::Rotate {
            node,
            axis,
            start_angle,
            start_rotation,
            ..
        } => {
            let Some(center) = project_point(view_proj, pivot, rect) else {
                return;
            };
            let current_delta = (pointer_now - center).angle() - start_angle;
            let mut delta =
                (current_delta - (pointer_now - center).angle() + (pointer_now - center).angle());
            // atan angle wraps around; use a continuous unwrapped delta by
            // storing only the start angle and normalising the difference.
            let raw = pointer_now - center;
            let _ = raw;
            let current = (pointer_now - center).angle();
            let mut difference = (current - start_angle) % std::f32::consts::TAU;
            if difference > std::f32::consts::PI {
                difference -= std::f32::consts::TAU;
            }
            if difference < -std::f32::consts::PI {
                difference += std::f32::consts::TAU;
            }
            let mut degrees = difference.to_degrees();
            if !ctrl {
                degrees = (degrees / 15.0).round() * 15.0;
            }
            // The camera looks from the positive side of an axis by default;
            // invert the screen angle when looking back along the axis so
            // dragging clockwise still rotates clockwise on screen.
            let view_dir = (session.camera.target - session.camera.eye()).normalize_or_zero();
            let sign = [Vec3::X, Vec3::Y, Vec3::Z][axis].dot(view_dir).signum();
            degrees *= if sign == 0.0 { 1.0 } else { sign };
            let mut rotation = start_rotation;
            if let Some(node_mut) = model.node_mut(node) {
                match &mut node_mut.kind {
                    NodeKind::Cube(cube) => {
                        let target = start_rotation[axis] + degrees;
                        let allowed = CUBE_ANGLES
                            .iter()
                            .copied()
                            .min_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()))
                            .unwrap_or(0.0);
                        rotation = [0.0; 3];
                        rotation[axis] = allowed;
                        cube.rotation = rotation;
                    }
                    NodeKind::Group(group) => {
                        rotation[axis] = start_rotation[axis] + degrees;
                        group.rotation = rotation;
                    }
                }
                changed = (rotation[axis] - start_rotation[axis]).abs() > 0.001;
            }
            let _ = delta;
            let _ = start_angle;
        }
        _ => {}
    }
    if let Some(gesture) = session.gesture.as_mut() {
        gesture.changed |= changed;
    }
}

fn snap_vector(value: Vec3, step: f32) -> Vec3 {
    Vec3::new(
        (value.x / step).round() * step,
        (value.y / step).round() * step,
        (value.z / step).round() * step,
    )
}

fn translate_selection(
    model: &mut ModelConfig,
    before: &ModelConfig,
    session: &Session,
    profile: ModelProfile,
    world_delta: Vec3,
) {
    let roots = top_level_selection(before, &session.selected);
    let poses = PoseMap::new();
    let evaluator = ModelEvaluator::new(before, profile, &poses);
    for id in roots {
        let Some(node_before) = before.node(id) else {
            continue;
        };
        if node_before.locked {
            continue;
        }
        let parent_inverse = evaluator.parent_world_matrix(id).inverse();
        let local = parent_inverse.transform_vector3(world_delta);
        let Some(node) = model.node_mut(id) else {
            continue;
        };
        match &mut node.kind {
            NodeKind::Cube(cube) => {
                for axis in 0..3 {
                    cube.from[axis] += local[axis];
                    cube.to[axis] += local[axis];
                    cube.origin[axis] += local[axis];
                }
            }
            NodeKind::Group(group) => {
                for axis in 0..3 {
                    group.origin[axis] += local[axis];
                }
            }
        }
    }
}

fn move_pivots(
    model: &mut ModelConfig,
    before: &ModelConfig,
    session: &Session,
    profile: ModelProfile,
    world_delta: Vec3,
) {
    let roots = top_level_selection(before, &session.selected);
    let poses = PoseMap::new();
    let evaluator = ModelEvaluator::new(before, profile, &poses);
    for id in roots {
        if let Some(node_before) = before.node(id) {
            if node_before.locked {
                continue;
            }
        }
        let parent_inverse = evaluator.parent_world_matrix(id).inverse();
        let local = parent_inverse.transform_vector3(world_delta);
        if let Some(node) = model.node_mut(id) {
            match &mut node.kind {
                NodeKind::Cube(cube) => {
                    for axis in 0..3 {
                        cube.origin[axis] += local[axis];
                    }
                }
                NodeKind::Group(group) => {
                    for axis in 0..3 {
                        group.origin[axis] += local[axis];
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_ring_is_grabbable_and_selects_an_axis() {
        let model = ModelConfig::default();
        let mut session = Session::default();
        session.selection_primary_for_test(&model);
        session.tool = Tool::Rotate;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0));
        let view_proj = session.camera.view_projection(rect.width() / rect.height());
        let pivot = selection_pivot(&model, &session).unwrap().0;
        let center = project_point(&view_proj, pivot, rect).unwrap();
        let unit = units_per_pixel(&session.camera, pivot, rect);
        let radius = unit * 63.0;
        let point = pivot + (Vec3::X * 0.3 + Vec3::Z * 0.95) * radius;
        let screen = project_point(&view_proj, point, rect).unwrap();
        let hit = hit_gizmo(
            screen,
            rect,
            &view_proj,
            &model,
            &session,
            ModelProfile::Static,
            false,
        );
        assert!(matches!(hit, Some(DragAction::Rotate { .. })));
        let _ = center;
    }

    #[test]
    fn cube_rotation_snaps_to_an_exportable_angle_and_cancel_restores_it() {
        let mut model = ModelConfig::default();
        let mut session = Session::default();
        session.selection_primary_for_test(&model);
        session.tool = Tool::Rotate;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0));
        let aspect = rect.width() / rect.height();
        let view_proj = session.camera.view_projection(aspect);
        let pivot = selection_pivot(&model, &session).unwrap().0;
        let center = project_point(&view_proj, pivot, rect).unwrap();
        let start = center + egui::vec2(70.0, 0.0);
        let now = center + egui::vec2(0.0, 70.0);
        let node = model.node(session.selection_primary().unwrap()).unwrap().id;
        let action = DragAction::Rotate {
            node,
            axis: 1,
            start,
            start_angle: (start - center).angle(),
            start_rotation: [0.0; 3],
            pivot,
        };
        session.begin_gesture("旋转部件", &model, GestureKind::Transform);
        session.gesture.as_mut().unwrap().drag = Some(action.clone());
        apply_transform_drag(
            &mut session,
            &mut model,
            ModelProfile::Static,
            rect,
            &view_proj,
            now,
            false,
            false,
            action,
        );
        let rotation = model.nodes[0].kind.cube().unwrap().rotation;
        assert!(
            rotation.iter().any(|value| value.abs() > 0.001),
            "rotation should change: {rotation:?}"
        );
        assert_eq!(
            rotation.iter().filter(|value| value.abs() > 0.001).count(),
            1
        );
        assert!(rotation
            .iter()
            .filter(|value| value.abs() > 0.001)
            .all(|value| CUBE_ANGLES.contains(value)));
        session.cancel_gesture(&mut model);
        assert_eq!(model.nodes[0].kind.cube().unwrap().rotation, [0.0; 3]);
    }

    #[test]
    fn multi_selection_translation_moves_each_unlocked_object_and_keeps_locked_pivots() {
        let mut model = ModelConfig::default();
        let mut second = model.nodes[0].clone();
        second.id = Uuid::new_v4();
        if let Some(cube) = second.kind.cube_mut() {
            cube.from = [2.0, 0.0, 2.0];
            cube.to = [6.0, 5.0, 6.0];
            cube.origin = [4.0, 2.5, 4.0];
        }
        model.nodes.push(second);
        model.nodes[0].locked = true;
        let before = model.clone();
        let mut session = Session::default();
        session.selected = model.nodes.iter().map(|node| node.id).collect();
        translate_selection(
            &mut model,
            &before,
            &session,
            ModelProfile::Static,
            Vec3::new(1.0, 0.0, 0.0),
        );
        let locked = model.nodes[0].kind.cube().unwrap();
        assert_eq!(locked.from, before.nodes[0].kind.cube().unwrap().from);
        assert_eq!(locked.origin, before.nodes[0].kind.cube().unwrap().origin);
        let moved = model.nodes[1].kind.cube().unwrap();
        assert_eq!(moved.from, [3.0, 0.0, 2.0]);
        assert_eq!(moved.to, [7.0, 5.0, 6.0]);
        assert_eq!(moved.origin, [5.0, 2.5, 4.0]);
    }
}

impl Session {
    #[cfg(test)]
    fn selection_primary_for_test(&mut self, model: &ModelConfig) {
        self.selected = model.nodes.iter().map(|node| node.id).collect();
    }
}
