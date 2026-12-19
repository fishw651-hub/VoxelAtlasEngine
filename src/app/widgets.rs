use super::*;

/// 编辑器窗口里浮起内容使用的底色。它比侧栏略深，用来分开分组而不抢正文。
pub(super) const CARD: Color32 = Color32::from_rgb(14, 14, 18);
/// 选中项底色。强调色仍由文字、描边和形状一起表达，不能只靠颜色。
pub(super) const ACCENT_SOFT: Color32 = Color32::from_rgb(31, 42, 31);
pub(super) const ACCENT_LINE: Color32 = Color32::from_rgb(76, 110, 70);

/// 编辑器的分段切换。保持 egui 的按钮语义和键盘操作，只统一高度与选中反馈。
pub(super) fn segment(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let text = RichText::new(label)
        .size(13.)
        .color(if selected { BLOCK_GREEN } else { TEXT });
    let button = egui::Button::new(text)
        .selected(selected)
        .corner_radius(6.)
        .min_size(vec2(0., 29.));
    let button = if selected {
        button
            .fill(ACCENT_SOFT)
            .stroke(Stroke::new(1_f32, ACCENT_LINE))
    } else {
        button
    };
    ui.add(button)
}

/// 属性面板中的一组字段。标题、说明和内容在同一个轻量卡片里，和逻辑端口画布分开。
pub(super) fn inspector_card<R>(
    ui: &mut Ui,
    title: &str,
    hint: Option<&str>,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(8.)
        .inner_margin(Margin::same(11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(14.).strong().color(TEXT));
            if let Some(hint) = hint {
                ui.label(RichText::new(hint).size(11.).color(MUTED));
            }
            ui.add_space(5.);
            contents(ui)
        })
        .inner
}

/// 轻量的分区标题，用于不需要卡片边框的内容。
pub(super) fn section_header(ui: &mut Ui, title: &str, hint: Option<&str>) {
    ui.label(RichText::new(title).size(14.).strong().color(TEXT));
    if let Some(hint) = hint {
        ui.label(RichText::new(hint).size(11.).color(MUTED));
    }
}

/// 小范围状态说明。文字本身包含状态，颜色只是补充。
pub(super) fn status_badge(ui: &mut Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(6.)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(color));
        });
}

/// 空状态保持可读，也告诉使用者下一步在哪里。
pub(super) fn empty_state(ui: &mut Ui, title: &str, hint: &str) {
    ui.add_space(22.);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(14.).strong().color(TEXT));
        ui.add_space(4.);
        ui.label(RichText::new(hint).size(11.5).color(MUTED));
    });
    ui.add_space(18.);
}
