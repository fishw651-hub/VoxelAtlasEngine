use super::{cache_dir, client_jar_candidates, BLOCKS};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, io::Read, path::Path};

// minecraft/lang/zh_cn.json in the Java 1.19.4 (3.json) Mojang asset index.
const HASH: &str = "de1ae476a280886cd270351333c1f05e4ee9c5a5";
const SIZE: usize = 572722;
const URL: &str =
    "https://resources.download.minecraft.net/de/de1ae476a280886cd270351333c1f05e4ee9c5a5";

fn read_names(path: &Path) -> Option<HashMap<String, String>> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() != SIZE || format!("{:x}", Sha1::digest(&bytes)) != HASH {
        return None;
    }
    serde_json::from_slice(&bytes)
        .ok()
        .map(only_minecraft_names)
}

fn cache_path() -> Option<std::path::PathBuf> {
    Some(cache_dir()?.join("zh_cn-1.19.4.json"))
}

pub(super) fn discover() -> HashMap<String, String> {
    if let Some(names) = cache_path().and_then(|path| read_names(&path)) {
        return names;
    }
    for jar in client_jar_candidates() {
        let Some(root) = jar.ancestors().nth(3) else {
            continue;
        };
        if let Some(names) = read_names(&root.join("assets/objects/de").join(HASH)) {
            return names;
        }
    }
    HashMap::new()
}

pub fn cache_official_names() -> Option<()> {
    let path = cache_path()?;
    let mut bytes = Vec::with_capacity(SIZE);
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .get(URL)
        .call()
        .ok()?
        .into_reader()
        .take(SIZE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() != SIZE || format!("{:x}", Sha1::digest(&bytes)) != HASH {
        return None;
    }
    crate::minecraft::atomic_write(&path, &bytes).ok()
}

pub(super) fn only_minecraft_names(entries: HashMap<String, String>) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for prefix in ["item.minecraft.", "block.minecraft."] {
        for (key, value) in &entries {
            if let Some(id) = key.strip_prefix(prefix) {
                names.insert(id.to_owned(), value.clone());
            }
        }
    }
    names
}

pub(super) fn translated_name<'a>(names: &'a HashMap<String, String>, id: &str) -> Option<&'a str> {
    if let Some(name) = names.get(id) {
        return Some(name);
    }
    // Wall-mounted and crop states often share the translation of their item.
    if id.contains("_wall_") {
        if let Some(name) = names.get(&id.replacen("_wall_", "_", 1)) {
            return Some(name);
        }
    }
    if let Some(plant) = id.strip_prefix("potted_") {
        if let Some(name) = names.get(plant) {
            return Some(name);
        }
    }
    BLOCKS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| *name)
        .or(match id {
            "air" | "cave_air" | "void_air" => Some("空气"),
            "cake" => Some("蛋糕"),
            "brewing_stand" => Some("酿造台"),
            "cobweb" => Some("蜘蛛网"),
            "ladder" => Some("梯子"),
            "enchanting_table" => Some("附魔台"),
            "end_portal_frame" => Some("末地传送门框架"),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::Atlas;

    #[test]
    fn chinese_names_are_searchable_in_the_palette() {
        let atlas = Atlas::fallback();
        assert!(atlas
            .matching_blocks("蜘蛛网")
            .iter()
            .any(|id| id == "cobweb"));
        assert!(atlas
            .matching_blocks("酿造台")
            .iter()
            .any(|id| id == "brewing_stand"));
        assert_eq!(atlas.block_name("minecraft:cake[bites=3]"), "蛋糕");
        if atlas.has_chinese_names() {
            let names = discover();
            assert!(atlas
                .blocks
                .iter()
                .all(|id| translated_name(&names, id).is_some()));
            assert_eq!(atlas.block_name("minecraft:blue_wall_banner"), "蓝色旗帜");
        }
    }
}
