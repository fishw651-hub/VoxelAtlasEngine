use super::{App, Atlas, BLOCK_GREEN, CONTROL_HOVER, INSET, LINE, MUTED, TEXT};
use crate::{
    minecraft,
    terrain::{self, client},
};
use anyhow::{Context as _, Result};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, Stroke, StrokeKind, Ui,
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

pub(super) const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);
pub(super) type ClientReceiver = Receiver<ClientEvent>;

pub(super) enum ClientEvent {
    Progress(client::ClientProgress),
    Ready(Result<PathBuf, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    About,
    Editor,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub(super) materials: Option<PathBuf>,
    autosave: bool,
    first_used_ms: i64,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            materials: None,
            autosave: true,
            first_used_ms: 0,
        }
    }
}

impl Preferences {
    pub(super) fn initialize() -> (Self, Option<String>) {
        match Self::path().and_then(|path| Self::load(&path, minecraft::now())) {
            Ok(preferences) => (preferences, None),
            Err(error) => (
                Self {
                    first_used_ms: minecraft::now(),
                    ..Self::default()
                },
                Some(format!("{error:#}")),
            ),
        }
    }

    fn path() -> Result<PathBuf> {
        Ok(terrain::cache_dir()
            .context("无法确定 Voxel Atlas 设置目录")?
            .join("settings.json"))
    }

    fn load(path: &Path, now: i64) -> Result<Self> {
        let mut preferences: Self = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("无法读取应用设置")?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error).context("无法读取应用设置"),
        };
        if preferences.first_used_ms <= 0 {
            preferences.first_used_ms = now;
            preferences.write(path)?;
        }
        Ok(preferences)
    }

    fn write(&self, path: &Path) -> Result<()> {
        minecraft::atomic_write(path, &serde_json::to_vec_pretty(self)?).context("无法保存应用设置")
    }
}

impl App {
    pub(super) fn start_client(&mut self, ctx: &Context) {
        if self.jar_rx.is_some() || self.client_jar.is_some() {
            return;
        }
        self.client_error = None;
        self.message(Ok(()), "正在准备 Minecraft Java 1.19.4 客户端…");
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        let fetch_names = !self.atlas.has_chinese_names();
        std::thread::spawn(move || {
            let result = client::prepare_client(&|progress| {
                if sender.send(ClientEvent::Progress(progress)).is_ok() {
                    ctx.request_repaint();
                }
            })
            .map_err(|error| format!("{error:#}"));
            if fetch_names {
                terrain::cache_official_names();
            }
            let _ = sender.send(ClientEvent::Ready(result));
            ctx.request_repaint();
        });
        self.jar_rx = Some(receiver);
    }

    pub(super) fn poll_client(&mut self, ctx: &Context) {
        let Some(receiver) = &self.jar_rx else { return };
        let result = loop {
            match receiver.try_recv() {
                Ok(ClientEvent::Progress(progress)) => {
                    self.client_download = download_status(progress);
                }
                Ok(ClientEvent::Ready(result)) => break result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break Err("客户端准备任务已中断".into()),
            }
        };
        self.jar_rx = None;
        self.client_download = None;
        match result {
            Ok(path) => {
                self.client_jar = Some(path);
                let custom = self.settings.materials.clone();
                if let Err(error) = self.load_materials(ctx, custom.as_deref()) {
                    if custom.is_some() {
                        self.settings_error =
                            Some(format!("无法载入自定义材质，已使用默认材质。{error:#}"));
                    }
                    if let Err(error) = self.load_materials(ctx, None) {
                        self.report_client_error(format!("无法读取默认材质。{error:#}"));
                        return;
                    }
                }
                self.message(Ok(()), "Minecraft Java 1.19.4 客户端已就绪");
            }
            Err(error) => {
                if let Some(atlas) = std::sync::Arc::get_mut(&mut self.atlas) {
                    atlas.reload_chinese_names();
                }
                self.report_client_error(error);
            }
        }
    }

    fn report_client_error(&mut self, error: String) {
        self.status = (format!("准备 1.19.4 客户端失败。{error}"), true);
        self.client_error = Some(error);
    }

    pub(super) fn load_materials(&mut self, ctx: &Context, custom: Option<&Path>) -> Result<()> {
        let (atlas, entities) = Atlas::load_materials(self.client_jar.as_deref(), custom)?;
        self.replace_atlases(ctx, atlas, entities);
        Ok(())
    }

    pub(super) fn change_atlas(&mut self, ctx: &Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("选择 Minecraft 材质文件")
            .add_filter("客户端 JAR 或资源包 ZIP", &["jar", "zip"])
            .pick_file()
        {
            self.set_materials(ctx, Some(path));
        }
    }

    pub(super) fn set_materials(&mut self, ctx: &Context, path: Option<PathBuf>) {
        let result = (|| {
            let path = path
                .map(std::path::absolute)
                .transpose()
                .context("无法找到选中的材质文件")?;
            let mut preferences = self.settings.clone();
            preferences.materials = path;
            let (atlas, entities) = Atlas::load_materials(
                self.client_jar.as_deref(),
                preferences.materials.as_deref(),
            )?;
            self.save_preferences(preferences)?;
            self.replace_atlases(ctx, atlas, entities);
            Ok(())
        })();
        self.settings_error = result.as_ref().err().map(|error| format!("{error:#}"));
        self.message(result, "材质来源已更新");
    }

    fn save_preferences(&mut self, preferences: Preferences) -> Result<()> {
        preferences.write(&Preferences::path()?)?;
        self.settings = preferences;
        Ok(())
    }

    pub(super) fn autosave(&mut self, ctx: &Context) {
        if !self.settings.autosave || self.tabs.is_empty() {
            self.next_autosave = Instant::now() + AUTOSAVE_INTERVAL;
            return;
        }
        let now = Instant::now();
        if now >= self.next_autosave {
            let ids: Vec<_> = self
                .tabs
                .iter()
                .filter(|tab| tab.dirty() && !tab.history_in_progress())
                .map(|tab| tab.doc.meta.id)
                .collect();
            let mut last_error = None;
            for id in ids {
                if !self.save(id) {
                    last_error = Some(self.status.0.clone());
                } else if let Some(index) = self.tab(id) {
                    self.tabs[index].status.0 = "地图已自动保存".into();
                    self.status.0 = "地图已自动保存".into();
                }
            }
            if let Some(error) = last_error {
                self.status = (format!("地图自动保存失败。{error}"), true);
            }
            self.next_autosave = Instant::now() + AUTOSAVE_INTERVAL;
        }
        ctx.request_repaint_after(self.next_autosave.saturating_duration_since(Instant::now()));
    }

    pub(super) fn material_source(&self, ui: &mut Ui) {
        if let Some(path) = self
            .atlas
            .source
            .as_deref()
            .filter(|path| Some(*path) != self.client_jar.as_deref())
        {
            show_path(ui, "当前使用自定义材质", path);
        }
        if let Some(path) = &self.client_jar {
            show_path(ui, "默认材质 · Minecraft Java 1.19.4", path);
        } else {
            ui.label(
                RichText::new(if self.jar_rx.is_some() {
                    "正在准备默认 1.19.4 客户端…"
                } else {
                    "默认 1.19.4 客户端暂不可用"
                })
                .size(11.)
                .color(MUTED),
            );
        }
    }

    pub(super) fn settings_dialog(&mut self, ui: &mut Ui, ctx: &Context, page: &mut Page) -> bool {
        let mut keep = true;
        ui.horizontal(|ui| {
            ui.label(RichText::new("设置").size(22.).strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("关闭").clicked() {
                    keep = false;
                }
            });
        });
        ui.add_space(10.);
        ui.separator();
        ui.add_space(8.);
        let sidebar_width = 106.;
        let body_width =
            ui.available_width() - sidebar_width - 2. * ui.spacing().item_spacing.x - 9.;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(sidebar_width);
                for (target, label) in [(Page::About, "描述"), (Page::Editor, "地图编辑设置")]
                {
                    if ui
                        .add_sized(
                            [sidebar_width, 33.],
                            egui::Button::new(label).selected(*page == target),
                        )
                        .clicked()
                    {
                        *page = target;
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(body_width);
                ui.set_min_height(310.);
                egui::ScrollArea::vertical()
                    .max_height(345.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| match page {
                        Page::About => self.about_page(ui, ctx),
                        Page::Editor => self.editor_settings(ui, ctx),
                    });
            });
        });
        keep
    }

    fn about_page(&self, ui: &mut Ui, ctx: &Context) {
        brand(ui);
        ui.add_space(12.);
        stat(
            ui,
            ui.available_width(),
            "软件版本",
            env!("CARGO_PKG_VERSION"),
        );
        ui.add_space(6.);
        let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
        ui.horizontal(|ui| {
            stat(ui, half, "地图数量", &self.projects.len().to_string());
            stat(
                ui,
                half,
                "自首次使用",
                &elapsed(self.settings.first_used_ms, minecraft::now()),
            );
        });
        ctx.request_repaint_after(Duration::from_secs(60));
    }

    fn editor_settings(&mut self, ui: &mut Ui, ctx: &Context) {
        ui.label(RichText::new("加载材质").strong());
        self.material_source(ui);
        ui.horizontal(|ui| {
            if ui.button("选择 JAR 或 ZIP…").clicked() {
                self.change_atlas(ctx);
            }
            if ui
                .add_enabled(
                    self.settings.materials.is_some(),
                    egui::Button::new("恢复默认"),
                )
                .clicked()
            {
                self.set_materials(ctx, None);
            }
        });
        if let Some(error) = &self.client_error {
            ui.label(RichText::new(error).size(11.).color(super::RED));
            if ui.button("重试准备客户端").clicked() {
                self.start_client(ctx);
            }
        }
        ui.add_space(5.);
        ui.separator();
        fixed_option(
            ui,
            "地图版本",
            client::VERSION,
            "minecraft preferred version",
        );
        ui.separator();
        ui.horizontal(|ui| {
            let mut enabled = self.settings.autosave;
            if ui.checkbox(&mut enabled, "地图编辑自动保存").changed() {
                let mut preferences = self.settings.clone();
                preferences.autosave = enabled;
                self.settings_error = self
                    .save_preferences(preferences)
                    .err()
                    .map(|error| format!("{error:#}"));
                self.next_autosave = Instant::now() + AUTOSAVE_INTERVAL;
            }
        });
        ui.label(
            RichText::new("每 30 秒保存有改动的地图")
                .size(11.)
                .color(MUTED),
        );
        ui.separator();
        fixed_option(ui, "语言", "简体中文", "application language");
        if let Some(error) = &self.settings_error {
            ui.label(RichText::new(error).size(11.).color(super::RED));
        }
    }
}

pub(super) fn download_status(
    progress: client::ClientProgress,
) -> Option<client::DownloadProgress> {
    match progress {
        client::ClientProgress::Downloading(progress) => Some(progress),
        client::ClientProgress::Finished => None,
    }
}

pub(super) fn download_dialog(ctx: &Context, progress: client::DownloadProgress) -> Rect {
    egui::Modal::new(egui::Id::new("minecraft client download"))
        .frame(
            Frame::new()
                .fill(super::PANEL)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(12.)
                .inner_margin(Margin::same(22)),
        )
        .show(ctx, |ui| {
            ui.set_width(400.);
            let title = if progress.received == progress.total {
                "正在校验 Minecraft 客户端"
            } else {
                "正在下载 Minecraft 1.19.4"
            };
            super::heading(ui, title, 21.);
            ui.label(
                RichText::new(format!(
                    "Java 版 {}  ·  {}",
                    client::VERSION,
                    progress.source
                ))
                .size(12.)
                .color(MUTED),
            );
            ui.add_space(16.);
            let fraction = progress.received as f32 / progress.total as f32;
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_height(16.)
                    .fill(BLOCK_GREEN),
            );
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let mib = 1_048_576.0;
                ui.label(
                    RichText::new(format!(
                        "{:.1} / {:.1} MiB",
                        progress.received as f64 / mib,
                        progress.total as f64 / mib
                    ))
                    .size(11.)
                    .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.0}%", fraction * 100.))
                            .size(11.)
                            .color(TEXT),
                    );
                });
            });
        })
        .response
        .rect
}

fn fixed_option(ui: &mut Ui, name: &str, value: &str, id: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::ComboBox::from_id_salt(id)
                .width(116.)
                .selected_text(value)
                .show_ui(ui, |ui| {
                    let _ = ui.selectable_label(true, value);
                });
        });
    });
}

fn show_path(ui: &mut Ui, label: &str, path: &Path) {
    ui.label(RichText::new(label).size(11.).color(MUTED));
    let path = path.display().to_string();
    ui.add(egui::Label::new(RichText::new(&path).size(11.).color(TEXT)).truncate())
        .on_hover_text(path);
}

fn elapsed(first: i64, now: i64) -> String {
    let minutes = now.saturating_sub(first).max(0) / 60_000;
    match minutes {
        0 => "不足 1 分钟".into(),
        1..=59 => format!("{minutes} 分钟"),
        60..=1439 => format!("{} 小时 {} 分钟", minutes / 60, minutes % 60),
        _ => format!("{} 天 {} 小时", minutes / 1440, minutes % 1440 / 60),
    }
}

fn stat(ui: &mut Ui, width: f32, label: &str, value: &str) {
    Frame::new()
        .fill(INSET)
        .stroke(Stroke::new(1_f32, LINE))
        .inner_margin(Margin::same(11))
        .corner_radius(7.)
        .show(ui, |ui| {
            ui.set_width(width - 24.);
            ui.label(RichText::new(label).color(MUTED).size(12.));
            ui.label(RichText::new(value).size(19.).strong().color(TEXT));
        });
}

fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 131.), egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        8.,
        INSET,
        Stroke::new(1_f32, LINE),
        StrokeKind::Inside,
    );
    painter.text(
        rect.left_top() + vec2(16., 31.),
        Align2::LEFT_TOP,
        "VOXEL",
        FontId::proportional(38.),
        TEXT,
    );
    painter.line_segment(
        [
            rect.left_top() + vec2(17., 87.),
            rect.left_top() + vec2(54., 87.),
        ],
        Stroke::new(2_f32, BLOCK_GREEN),
    );

    let origin = pos2(rect.right() - 166., rect.top() + 31.);
    let point = |x, y| origin + vec2(x, y);
    let stone = Color32::from_rgb(178, 177, 168);
    let highlight = Color32::from_rgb(223, 218, 196);
    let shadow = Color32::from_rgb(112, 112, 106);
    let edge = Stroke::new(1_f32, shadow);
    let polygon = |points: Vec<Pos2>, fill| {
        painter.add(egui::Shape::convex_polygon(points, fill, edge));
    };
    polygon(vec![point(0., 33.), point(48., 8.), point(98., 33.)], stone);
    polygon(
        vec![
            point(48., 8.),
            point(68., 2.),
            point(122., 25.),
            point(98., 33.),
        ],
        shadow,
    );
    polygon(
        vec![
            point(1., 33.),
            point(98., 33.),
            point(121., 25.),
            point(121., 35.),
            point(98., 44.),
            point(1., 44.),
        ],
        highlight,
    );
    for x in [10., 32., 55., 77.] {
        painter.rect_filled(
            Rect::from_min_size(point(x, 45.), vec2(12., 42.)),
            1.,
            stone,
        );
        painter.line_segment([point(x + 3., 46.), point(x + 3., 85.)], edge);
        painter.line_segment(
            [point(x + 8., 46.), point(x + 8., 85.)],
            Stroke::new(1_f32, highlight),
        );
    }
    polygon(
        vec![
            point(101., 44.),
            point(118., 38.),
            point(118., 76.),
            point(101., 83.),
        ],
        shadow,
    );
    polygon(
        vec![
            point(4., 87.),
            point(100., 87.),
            point(122., 77.),
            point(122., 86.),
            point(100., 96.),
            point(4., 96.),
        ],
        stone,
    );
    painter.hline(
        (origin.x + 5.)..=(origin.x + 98.),
        origin.y + 91.,
        Stroke::new(1_f32, highlight),
    );

    let blueprint = Rect::from_min_size(rect.right_top() + vec2(-67., 13.), vec2(54., 47.));
    let blue = Color32::from_rgb(33, 68, 104);
    let grid = Stroke::new(1_f32, Color32::from_rgb(53, 90, 128));
    let ink = Stroke::new(1.1_f32, Color32::from_rgb(185, 219, 246));
    painter.rect(
        blueprint,
        4.,
        blue,
        Stroke::new(1_f32, CONTROL_HOVER),
        StrokeKind::Inside,
    );
    for x in [10., 18., 26., 34., 42.] {
        let x = blueprint.left() + x;
        painter.vline(x, (blueprint.top() + 5.)..=(blueprint.bottom() - 5.), grid);
    }
    for y in [8., 16., 24., 32., 40.] {
        painter.hline(
            (blueprint.left() + 5.)..=(blueprint.right() - 5.),
            blueprint.top() + y,
            grid,
        );
    }
    let p = |x, y| blueprint.left_top() + vec2(x, y);
    painter.add(egui::Shape::closed_line(
        vec![
            p(27., 9.),
            p(41., 17.),
            p(41., 32.),
            p(27., 40.),
            p(13., 32.),
            p(13., 17.),
        ],
        ink,
    ));
    painter.add(egui::Shape::line(
        vec![p(13., 17.), p(27., 25.), p(41., 17.)],
        ink,
    ));
    painter.line_segment([p(27., 25.), p(27., 40.)], ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_and_editor_preferences_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut prefs = Preferences::load(&path, 60_000).unwrap();
        assert!(prefs.autosave);
        assert!(prefs.materials.is_none());
        prefs.materials = Some("材质.zip".into());
        prefs.autosave = false;
        prefs.write(&path).unwrap();

        let mut restored = Preferences::load(&path, 180_000).unwrap();
        assert_eq!(restored.first_used_ms, 60_000);
        assert_eq!(elapsed(restored.first_used_ms, 180_000), "2 分钟");
        assert_eq!(restored.materials.as_deref(), Some(Path::new("材质.zip")));
        assert!(!restored.autosave);
        restored.materials = None;
        restored.write(&path).unwrap();
        assert!(Preferences::load(&path, 240_000)
            .unwrap()
            .materials
            .is_none());
    }
}
