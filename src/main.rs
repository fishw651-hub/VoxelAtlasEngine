#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
pub(crate) mod game;
pub(crate) mod minecraft;
mod model;
mod project;
mod script;
mod terrain;

use anyhow::{Context, Result};
use eframe::egui;
use egui_wgpu::{wgpu, WgpuSetupCreateNew};
use std::path::PathBuf;

fn main() -> Result<()> {
    let projects = match std::env::var_os("VOXEL_ATLAS_PROJECTS") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_dir()?.join("projects"),
    };
    let store = project::Store::new(projects).context("无法打开本地项目目录")?;
    let setup = WgpuSetupCreateNew {
        instance_descriptor: wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        },
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320., 860.])
            .with_min_inner_size([960., 640.])
            // 主窗口也用自绘标题栏，和项目窗口保持一致。
            .with_decorations(false),
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            wgpu_setup: setup.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    eframe::run_native(
        "Voxel Atlas · Minecraft 地图编辑器",
        options,
        Box::new(move |cc| {
            let state = cc.wgpu_render_state.as_ref().context("无法初始化 Vulkan")?;
            terrain::init_gpu(state);
            Ok(Box::new(app::App::new(cc, store)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}
