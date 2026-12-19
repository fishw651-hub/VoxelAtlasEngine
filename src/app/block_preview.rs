use super::*;
use crate::terrain::BlockPreviewCamera;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn project_thumbnail(
    ctx: &Context,
    atlas: &Atlas,
    entry: &Entry,
) -> egui::TextureHandle {
    let state = entry.placement_block();
    if !entry.block.texture_enabled || entry.block.pixels.len() != 256 {
        return atlas.block_thumbnail(ctx, &state);
    }
    let key = egui::Id::new(("drawn block thumbnail", entry.id));
    let pixels = &entry.block.pixels;
    cached(ctx, key, revision(pixels), || {
        Some(atlas.block_preview(&state, Some(pixels), BlockPreviewCamera::default(), 48))
    })
    .expect("painted block has a texture")
}

pub(super) fn humanoid(ctx: &Context, entry: &Entry) -> Option<egui::TextureHandle> {
    let key = egui::Id::new(("humanoid thumbnail", entry.id));
    let skin = &entry.creature.skin;
    cached(ctx, key, revision((&skin.pixels, skin.slim)), || {
        terrain::skin_preview(&skin.pixels, skin.slim)
    })
}

pub(super) fn preset(ctx: &Context, preset: &str) -> Option<egui::TextureHandle> {
    let key = egui::Id::new(("preset skin thumbnail", preset));
    cached(ctx, key, 0, || {
        terrain::skin_preview(
            &project::default_skin(preset),
            project::skin_is_slim(preset),
        )
    })
}

fn revision(content: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

fn cached(
    ctx: &Context,
    key: egui::Id,
    revision: u64,
    render: impl FnOnce() -> Option<egui::ColorImage>,
) -> Option<egui::TextureHandle> {
    let previous = ctx.data(|data| data.get_temp::<(u64, egui::TextureHandle)>(key));
    let texture = if let Some((previous, mut texture)) = previous {
        if revision != previous {
            texture.set(render()?, egui::TextureOptions::NEAREST);
        }
        texture
    } else {
        ctx.load_texture("3D 模型缩略图", render()?, egui::TextureOptions::NEAREST)
    };
    ctx.data_mut(|data| data.insert_temp(key, (revision, texture.clone())));
    Some(texture)
}
