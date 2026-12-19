//! 试玩：把项目里的世界复制成一份临时存档，再用原版 1.19.4 客户端启动。
//!
//! 项目里的世界文件永远交给游戏去改动：每次启动都会在系统临时目录里新建一个
//! `voxel-atlas-play/<时间戳>-<随机串>` 目录，只把世界的副本放进去，所以每次
//! 试玩都从一个干净的存档开始，也不会把试玩时的破坏写回项目。

use crate::{
    project,
    terrain::client::{
        client_path, download_file, ensure_client, file_ok, game_root, ClientProgress, VERSION,
    },
};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use uuid::Uuid;

/// 启动器需要在系统里认出的平台名，和版本 JSON 里的 `os.name` 对应。
const WINDOWS: &str = "windows";
/// 离线启动用的固定 UUID：单机试玩不需要真实账号，但客户端要求这个参数合法。
const OFFLINE_UUID: &str = "7d2c1f4b-9a3e-4c58-b6d0-2f8e1a5c9b73";
/// 临时游戏目录的根，每次启动都会在里面新建一个独立子目录。
const TEMP_ROOT: &str = "voxel-atlas-play";
/// 递归查找 java 时的深度上限，避免在异常目录结构里一直往下走。
const MAX_DEPTH: u32 = 8;
/// Mojang 官方版本清单：用来找到 1.19.4 的版本 JSON。
const VERSION_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
/// Mojang 官方 Java 运行时清单（没有本机 Java 时下载 Java 17）。
const RUNTIME_API: &str =
    "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
/// 1.19.4 使用的官方 Java 运行时名称。
const RUNTIME_NAME: &str = "java-runtime-gamma";
/// 试玩用的固定界面缩放：自动点“单人游戏”时要靠它换算按钮坐标。
const PLAY_OPTIONS: &str = "guiScale:2\nfullscreen:false\n";
const WORLD_RESOURCE_PACK: &str = "voxel_atlas.zip";

/// 一次试玩启动所需的信息（纯数据，便于测试）。
#[derive(Debug, Clone)]
pub struct Launch {
    pub program: std::path::PathBuf,
    pub args: Vec<String>,
    pub directory: std::path::PathBuf, // 临时的游戏目录（含 saves/<世界>）
    pub world: std::path::PathBuf,     // 复制进去的世界目录
}

/// 在 `<game_dir>` 指向的 .minecraft 目录里准备一次试玩：
/// 把 `world` 复制到全新的临时游戏目录的 `saves/<name>`，并算出启动 java 的参数。
pub fn prepare(game_dir: &Path, world: &Path, name: &str) -> Result<Launch> {
    prepare_with_client(game_dir, world, name, &client_path(game_dir))
}

fn prepare_with_client(
    game_dir: &Path,
    world: &Path,
    name: &str,
    client_jar: &Path,
) -> Result<Launch> {
    let version_dir = game_dir.join("versions").join(VERSION);
    let version_json = version_dir.join(format!("{VERSION}.json"));

    if !version_json.is_file() {
        bail!(
            "找不到 {}，请运行一次试玩自动下载，或用 VOXEL_ATLAS_MINECRAFT_DIR 指定已有的游戏目录",
            text(&version_json)
        );
    }
    if !client_jar.is_file() {
        bail!(
            "找不到 {}，请运行一次试玩自动下载，或用 VOXEL_ATLAS_MINECRAFT_DIR 指定已有的游戏目录",
            text(&client_jar)
        );
    }
    if !world.is_dir() {
        bail!("找不到项目里的世界目录 {}，请先保存项目再试玩", text(world));
    }

    let version: Value = serde_json::from_slice(
        &fs::read(&version_json).with_context(|| format!("无法读取 {}", text(&version_json)))?,
    )
    .with_context(|| format!("{} 不是有效的版本 JSON", text(&version_json)))?;

    let main_class = version
        .get("mainClass")
        .and_then(Value::as_str)
        .unwrap_or("net.minecraft.client.main.Main")
        .to_owned();
    let assets = version
        .get("assets")
        .and_then(Value::as_str)
        .unwrap_or(VERSION)
        .to_owned();
    // 1.19.4 的资源索引名是「3」（版本 JSON 的 assets 字段），不是版本号。
    let assets_dir = game_dir.join("assets");
    let assets_index = assets_dir.join("indexes").join(format!("{assets}.json"));
    if !assets_index.is_file() {
        bail!(
            "找不到资源索引 {}，请运行一次试玩自动下载",
            text(&assets_index)
        );
    }
    let classpath = classpath(game_dir, &version, client_jar);
    let java = locate_java(game_dir)
        .context("找不到 Java 运行时，请安装 Java 17 或设置 VOXEL_ATLAS_JAVA")?;

    let directory = create_game_directory()?;
    let folder = project::filename(name);
    let copied = match copy_world(&directory, world, &folder) {
        Ok(copied) => copied,
        Err(error) => {
            // 复制失败就把这个半成品目录删掉，免得临时目录里越堆越多。
            let _ = fs::remove_dir_all(&directory);
            return Err(error);
        }
    };
    let resource_pack_enabled = install_world_resource_pack(&directory, &copied)?;

    let natives = directory.join("natives");
    fs::create_dir_all(&natives).with_context(|| format!("无法创建 {}", text(&natives)))?;

    let args = vec![
        "-Xmx2G".to_owned(),
        format!("-Djava.library.path={}", text(&natives)),
        "-cp".to_owned(),
        classpath,
        main_class,
        "--username".to_owned(),
        "Player".to_owned(),
        "--version".to_owned(),
        VERSION.to_owned(),
        "--gameDir".to_owned(),
        text(&directory),
        "--assetsDir".to_owned(),
        text(&assets_dir),
        "--assetIndex".to_owned(),
        assets,
        "--uuid".to_owned(),
        OFFLINE_UUID.to_owned(),
        "--accessToken".to_owned(),
        "0".to_owned(),
        "--userType".to_owned(),
        "legacy".to_owned(),
        "--versionType".to_owned(),
        "release".to_owned(),
    ];

    // 1.19.4 没有可以直接跳进存档的命令行参数，所以留一份说明让玩家自己点。
    let label = project::plain(name);
    let label = label.trim();
    let label = if label.is_empty() { &folder } else { label };
    let notes = format!(
        "Voxel Atlas 试玩\n\
         \n\
         这次试玩在临时目录里运行：\n{}\n\
         \n\
         启动后会自动点进存档「{}」（文件夹 saves/{}）；\n\
         如果没自动进去，点“单人游戏”在列表里选择它即可。\n\
         这里的存档只是副本：玩完直接关掉游戏即可，临时目录可以随手删除，\n\
         不会影响项目里的世界。再点一次“试玩”会得到一份全新的副本，\n\
         所以每次都从存档开头开始。\n",
        text(&directory),
        label,
        folder
    );
    fs::write(directory.join("launcher-notes.txt"), notes)
        .context("无法写入试玩说明 launcher-notes.txt")?;
    // 固定界面缩放，启动后自动点“单人游戏”时靠它换算按钮坐标。
    let options = if resource_pack_enabled {
        format!(
            "{PLAY_OPTIONS}resourcePacks:[\"vanilla\",\"file/{WORLD_RESOURCE_PACK}\"]\nincompatibleResourcePacks:[]\n"
        )
    } else {
        PLAY_OPTIONS.to_owned()
    };
    fs::write(directory.join("options.txt"), options).context("无法写入试玩选项 options.txt")?;

    Ok(Launch {
        program: java,
        args,
        directory,
        world: copied,
    })
}

fn install_world_resource_pack(directory: &Path, world: &Path) -> Result<bool> {
    let source = world.join("resources.zip");
    if !source.is_file() {
        return Ok(false);
    }
    let resource_packs = directory.join("resourcepacks");
    fs::create_dir_all(&resource_packs)
        .with_context(|| format!("无法创建 {}", text(&resource_packs)))?;
    let destination = resource_packs.join(WORLD_RESOURCE_PACK);
    fs::copy(&source, &destination)
        .with_context(|| format!("无法启用世界材质包 {}", text(&source)))?;
    Ok(true)
}

/// 保存并准备一份全新的试玩存档，然后真正启动游戏进程。返回启动信息。
/// 第一次运行时会把 1.19.4 需要的版本信息、客户端、运行库、资源索引和 Java 下载到本地。
pub fn play(
    store: &project::Store,
    meta: &project::Meta,
    trace: bool,
    progress: &(dyn Fn(&str) + Sync),
    client_progress: &dyn Fn(ClientProgress),
) -> Result<Launch> {
    let world = store.world(meta.id);
    let root = game_root()?;
    let client_jar = ensure_runtime(&root, progress, client_progress)?;
    let launch = prepare_with_client(
        &root,
        &world,
        &project::plain(&meta.details.name),
        &client_jar,
    )?;
    if trace {
        project::write_logic_trace(meta, &launch.world)?;
    }
    let child = Command::new(&launch.program)
        .args(&launch.args)
        .current_dir(&launch.directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 Minecraft")?;
    // 不等待游戏退出：试玩进程独立运行，编辑器和游戏可以同时开着。
    let directory = launch.directory.clone();
    let pid = child.id();
    std::thread::spawn(move || auto_enter_world(&directory, pid));
    Ok(launch)
}

/// 1.19.4 没有“直接打开某个存档”的命令行参数，所以等主菜单加载完后自动点：
/// “单人游戏” → 世界列表第一行（刚复制进来的项目存档）→ “进入选中的世界”。
fn auto_enter_world(game_dir: &Path, pid: u32) {
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};
        // 等主菜单出来：1.19.4 启动日志里最后建好的图集是 mob_effects，之后加载遮罩消失。
        let log = game_dir.join("logs").join("latest.log");
        let start = Instant::now();
        loop {
            if start.elapsed() > Duration::from_secs(240) {
                return;
            }
            if fs::read_to_string(&log).is_ok_and(|text| text.contains("mob_effects.png-atlas")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let Some(window) = win::find_window(pid) else {
            return;
        };
        let (width, height) = win::client_size(window);
        if width < 400 || height < 300 {
            return;
        }
        win::focus(window);
        std::thread::sleep(Duration::from_millis(400));
        // 界面缩放固定为 2（options.txt 里的 guiScale:2），按 1.19.4 的界面布局换算坐标。
        win::click_client(window, width / 2, height / 4 + 116);
        std::thread::sleep(Duration::from_millis(3500));
        win::click_client(window, width / 2, 108);
        std::thread::sleep(Duration::from_millis(800));
        win::click_client(window, width / 2 - 158, height - 84);
    }
    #[cfg(not(windows))]
    {
        let _ = (game_dir, pid);
    }
}

/// 官方启动器的 .minecraft 目录：只用来复用已经下载好的 JAR / 运行库 / Java。
fn official_game_dir() -> Option<PathBuf> {
    for variable in ["APPDATA", "HOME"] {
        let Some(root) = std::env::var_os(variable) else {
            continue;
        };
        let candidate = PathBuf::from(root).join(".minecraft");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// 准备运行 1.19.4 需要的文件：版本 JSON、客户端 JAR、运行库、资源索引、Java。
fn ensure_runtime(
    root: &Path,
    progress: &(dyn Fn(&str) + Sync),
    client_progress: &dyn Fn(ClientProgress),
) -> Result<PathBuf> {
    let client_jar = ensure_client(root, client_progress)?;
    let version = ensure_version(root, progress)?;
    ensure_libraries(root, &version, progress)?;
    ensure_assets(root, &version, progress)?;
    if locate_java(root).is_none() {
        progress("没有找到 Java，正在下载官方 Java 17 运行时…");
        if download_runtime(root, progress).is_none() {
            bail!(
                "找不到 Java 运行时，也无法下载官方 Java 17；请安装 Java 17，\
                 或用 VOXEL_ATLAS_JAVA 指定 java.exe"
            );
        }
    }
    Ok(client_jar)
}

/// 从 Mojang 官方版本清单拿到 1.19.4 的版本 JSON；本地已有就直接用。
fn ensure_version(root: &Path, progress: &(dyn Fn(&str) + Sync)) -> Result<Value> {
    let dir = root.join("versions").join(VERSION);
    let path = dir.join(format!("{VERSION}.json"));
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(version) = serde_json::from_str::<Value>(&text) {
            if version["downloads"]["client"]["url"].is_string() && version["libraries"].is_array()
            {
                return Ok(version);
            }
        }
    }
    progress(&format!("正在下载 Minecraft {VERSION} 版本信息…"));
    let manifest = fetch_json(VERSION_MANIFEST).context("无法获取 Minecraft 版本清单")?;
    let url = manifest["versions"]
        .as_array()
        .and_then(|versions| {
            versions
                .iter()
                .find(|entry| entry["id"].as_str() == Some(VERSION))
        })
        .and_then(|entry| entry["url"].as_str())
        .with_context(|| format!("官方版本清单里找不到 {VERSION}"))?
        .to_owned();
    let body = ureq::get(&url)
        .call()
        .with_context(|| format!("无法下载 {url}"))?
        .into_string()
        .context("版本 JSON 读取失败")?;
    let version: Value = serde_json::from_str(&body).context("版本 JSON 格式无效")?;
    crate::minecraft::atomic_write(&path, body.as_bytes())?;
    Ok(version)
}

/// 运行库（含 LWJGL 的 Windows 本地库）：缺的从官方下载，官方的 .minecraft 里已有也可以复用。
fn ensure_libraries(root: &Path, version: &Value, progress: &(dyn Fn(&str) + Sync)) -> Result<()> {
    let libraries = root.join("libraries");
    let official = official_game_dir().map(|dir| dir.join("libraries"));
    let mut artifacts: Vec<&Value> = Vec::new();
    if let Some(entries) = version["libraries"].as_array() {
        for library in entries {
            if !library_allowed(library) {
                continue;
            }
            let artifact = &library["downloads"]["artifact"];
            if artifact["path"].is_string() && artifact["url"].is_string() {
                artifacts.push(artifact);
            }
        }
    }
    let total = artifacts.len();
    for (index, artifact) in artifacts.into_iter().enumerate() {
        let (Some(relative), Some(url)) = (artifact["path"].as_str(), artifact["url"].as_str())
        else {
            continue;
        };
        let sha1 = artifact["sha1"].as_str().unwrap_or("");
        let size = artifact["size"].as_u64().unwrap_or(0);
        let target = libraries.join(relative);
        if file_ok(&target, size, sha1) {
            continue;
        }
        if let Some(source) = official
            .as_ref()
            .map(|dir| dir.join(relative))
            .filter(|source| file_ok(source, size, sha1))
        {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).ok();
            }
            if fs::copy(&source, &target).is_ok() {
                continue;
            }
        }
        progress(&format!("正在下载 Minecraft 运行库 {}/{total}…", index + 1));
        download_file(url, &target, sha1, size)?;
    }
    Ok(())
}

/// 资源索引和资源文件：1.19.4 的索引名是版本 JSON 里的 `assets`（“3”），不是版本号。
/// 资源文件（声音、语言等，约 570 MB）按索引里的 SHA1 从 Mojang 官方并行下载，已存在的直接跳过。
fn ensure_assets(root: &Path, version: &Value, progress: &(dyn Fn(&str) + Sync)) -> Result<()> {
    let id = version["assets"].as_str().unwrap_or(VERSION);
    let path = root
        .join("assets")
        .join("indexes")
        .join(format!("{id}.json"));
    let index = &version["assetIndex"];
    let url = index["url"]
        .as_str()
        .context("版本 JSON 缺少资源索引地址")?;
    let sha1 = index["sha1"].as_str().unwrap_or("");
    let size = index["size"].as_u64().unwrap_or(0);
    if !file_ok(&path, size, sha1) {
        progress("正在下载 Minecraft 资源索引…");
        download_file(url, &path, sha1, size)?;
    }
    let body = fs::read_to_string(&path).with_context(|| format!("无法读取 {}", text(&path)))?;
    let index: Value = serde_json::from_str(&body).context("资源索引格式无效")?;
    let Some(entries) = index["objects"].as_object() else {
        return Ok(());
    };
    let objects_dir = root.join("assets").join("objects");
    let official = official_game_dir().map(|dir| dir.join("assets").join("objects"));
    let mut missing: Vec<(String, String, u64)> = Vec::new();
    let mut total_bytes = 0_u64;
    for (name, info) in entries {
        let Some(hash) = info["hash"].as_str() else {
            continue;
        };
        let size = info["size"].as_u64().unwrap_or(0);
        if hash.len() < 2 {
            continue;
        }
        let target = objects_dir.join(&hash[..2]).join(hash);
        if file_ok(&target, size, "") {
            continue;
        }
        total_bytes += size;
        missing.push((name.clone(), hash.to_owned(), size));
    }
    if missing.is_empty() {
        return Ok(());
    }
    let total = missing.len();
    progress(&format!(
        "正在下载 Minecraft 资源文件（{total} 个，约 {} MB）…",
        total_bytes / (1024 * 1024)
    ));
    let done = std::sync::atomic::AtomicUsize::new(0);
    let failure: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let threads = 12;
    std::thread::scope(|scope| {
        for worker in 0..threads {
            let missing = &missing;
            let objects_dir = &objects_dir;
            let official = &official;
            let done = &done;
            let failure = &failure;
            let progress = &progress;
            scope.spawn(move || {
                for item in missing.iter().skip(worker).step_by(threads) {
                    if failure.lock().map(|guard| guard.is_some()).unwrap_or(true) {
                        return;
                    }
                    let (name, hash, size) = item;
                    let target = objects_dir.join(&hash[..2]).join(hash);
                    if file_ok(&target, *size, "") {
                        continue;
                    }
                    if let Some(source) = official
                        .as_ref()
                        .map(|dir| dir.join(&hash[..2]).join(hash))
                        .filter(|source| file_ok(source, *size, ""))
                    {
                        if let Some(parent) = target.parent() {
                            fs::create_dir_all(parent).ok();
                        }
                        if fs::copy(&source, &target).is_ok() {
                            continue;
                        }
                    }
                    let url = format!(
                        "https://resources.download.minecraft.net/{}/{}",
                        &hash[..2],
                        hash
                    );
                    if let Err(error) = download_file(&url, &target, hash, *size) {
                        if let Ok(mut guard) = failure.lock() {
                            *guard = Some(format!("{name}: {error:#}"));
                        }
                        return;
                    }
                    let finished = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if finished % 32 == 0 || finished == total {
                        progress(&format!("正在下载 Minecraft 资源文件 {finished}/{total}…"));
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().ok().flatten() {
        bail!("资源文件下载失败：{message}");
    }
    Ok(())
}

/// 没有本机 Java 时下载 Mojang 官方的 Java 17 运行时。
fn download_runtime(root: &Path, progress: &(dyn Fn(&str) + Sync)) -> Option<PathBuf> {
    let all = fetch_json(RUNTIME_API)?;
    let entry = all["windows-x64"][RUNTIME_NAME]
        .as_array()?
        .first()?
        .clone();
    let manifest_url = entry["manifest"]["url"].as_str()?;
    let manifest = fetch_json(manifest_url)?;
    let target = root
        .join("runtime")
        .join(RUNTIME_NAME)
        .join("windows-x64")
        .join(RUNTIME_NAME);
    let files = manifest["files"].as_object()?;
    let total = files.len();
    for (index, (relative, info)) in files.iter().enumerate() {
        let dest = target.join(relative);
        if info["type"].as_str() == Some("directory") {
            let _ = fs::create_dir_all(&dest);
            continue;
        }
        let Some(raw) = info["downloads"]["raw"].as_object() else {
            continue;
        };
        let url = raw["url"].as_str()?;
        let sha1 = raw["sha1"].as_str().unwrap_or("");
        let size = raw["size"].as_u64().unwrap_or(0);
        if file_ok(&dest, size, sha1) {
            continue;
        }
        if index % 8 == 0 || index + 1 == total {
            progress(&format!(
                "正在下载官方 Java 17 运行时（{}/{total}）…",
                index + 1
            ));
        }
        if download_file(url, &dest, sha1, size).is_err() {
            return None;
        }
    }
    let java = target.join("bin").join("javaw.exe");
    java.is_file().then_some(java)
}

fn fetch_json(url: &str) -> Option<Value> {
    let text = ureq::get(url).call().ok()?.into_string().ok()?;
    serde_json::from_str(&text).ok()
}

/// 校验文件是否存在且大小 / SHA1 匹配（SHA1 为空时只检查大小，大小为 0 时只检查存在）。
/// 按版本 JSON 里的 `libraries` 拼出 `-cp` 参数，客户端 JAR 放在最后。
fn classpath(game_dir: &Path, version: &Value, client_jar: &Path) -> String {
    let libraries = game_dir.join("libraries");
    let mut jars: Vec<PathBuf> = Vec::new();
    if let Some(entries) = version.get("libraries").and_then(Value::as_array) {
        for library in entries {
            if !library_allowed(library) {
                continue;
            }
            let Some(path) = library
                .get("downloads")
                .and_then(|downloads| downloads.get("artifact"))
                .and_then(|artifact| artifact.get("path"))
                .and_then(Value::as_str)
            else {
                // 只有 natives 分类的库没有 artifact，这里不需要它们。
                continue;
            };
            // JSON 里的路径永远用 `/` 分隔，Windows 的 join 可以直接接受。
            let jar = libraries.join(path);
            if jar.is_file() {
                jars.push(jar);
            }
        }
    }
    jars.push(client_jar.to_path_buf());
    jars.iter()
        .map(|jar| text(jar))
        .collect::<Vec<_>>()
        .join(";")
}

/// 版本 JSON 的规则：没有 `rules` 就是所有系统都能用，有 `rules` 时默认不通过，
/// 然后按顺序应用匹配到的 allow / disallow。
fn library_allowed(library: &Value) -> bool {
    let Some(rules) = library.get("rules").and_then(Value::as_array) else {
        return true;
    };
    let mut allowed = false;
    for rule in rules {
        if !rule_matches(rule) {
            continue;
        }
        match rule.get("action").and_then(Value::as_str) {
            Some("allow") => allowed = true,
            Some("disallow") => allowed = false,
            _ => {}
        }
    }
    allowed
}

/// 我们只在这台 Windows 机器上启动游戏，所以 `os` 判断直接按本机平台来。
fn rule_matches(rule: &Value) -> bool {
    if let Some(os) = rule.get("os") {
        if let Some(name) = os.get("name").and_then(Value::as_str) {
            if name != WINDOWS {
                return false;
            }
        }
        if let Some(arch) = os.get("arch").and_then(Value::as_str) {
            if arch != current_arch() {
                return false;
            }
        }
    }
    if let Some(features) = rule.get("features").and_then(Value::as_object) {
        // 我们不附加任何启动器特性，所以要求某个特性的规则一律不匹配。
        for wanted in features.values() {
            if wanted.as_bool().unwrap_or(true) {
                return false;
            }
        }
    }
    true
}

fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    }
}

/// 找一个能启动游戏的 Java：环境变量指定 > 本体运行时 > 官方 .minecraft 的运行时 > JAVA_HOME > PATH。
fn locate_java(game_dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("VOXEL_ATLAS_JAVA") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(java) = runtime_java(game_dir) {
        candidates.push(java);
    }
    if let Some(dir) = official_game_dir() {
        if let Some(java) = runtime_java(&dir) {
            candidates.push(java);
        }
    }
    if let Some(java) = java_home_java() {
        candidates.push(java);
    }
    for name in ["javaw.exe", "javaw", "java.exe", "java"] {
        if let Some(java) = path_lookup(name) {
            candidates.push(java);
        }
    }
    candidates
        .into_iter()
        .find(|java| java.is_file() && java_supports_game(java))
}

/// 检查 Java 版本是否足够运行 1.19.4（需要 Java 17 及以上）。
fn java_supports_game(java: &Path) -> bool {
    // javaw 没有控制台输出，版本号用同目录的 java 来探测。
    let probe = match java.file_name().and_then(|name| name.to_str()) {
        Some("javaw.exe") => java.with_file_name("java.exe"),
        Some("javaw") => java.with_file_name("java"),
        _ => java.to_path_buf(),
    };
    let probe = if probe.is_file() {
        probe
    } else {
        java.to_path_buf()
    };
    let Ok(output) = Command::new(&probe).arg("-version").output() else {
        return false;
    };
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    text.split("version \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .and_then(|version| version.split('.').next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 17)
}
/// 官方启动器会把运行时解压在 `runtime/` 下，结构是 `runtime/<名字>/<平台>/<名字>/bin/javaw.exe`。
fn runtime_java(game_dir: &Path) -> Option<PathBuf> {
    let mut found = Vec::new();
    collect_javaw(&game_dir.join("runtime"), 0, &mut found);
    found.sort();
    found.into_iter().next()
}

fn collect_javaw(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || found.len() > 64 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    items.sort();
    for item in items {
        if !item.is_dir() {
            continue;
        }
        let javaw = item.join("bin").join("javaw.exe");
        if javaw.is_file() {
            found.push(javaw);
        } else {
            collect_javaw(&item, depth + 1, found);
        }
    }
}

fn java_home_java() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("JAVA_HOME")?);
    if home.as_os_str().is_empty() {
        return None;
    }
    for name in ["javaw.exe", "java.exe", "javaw", "java"] {
        let candidate = home.join("bin").join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 在 PATH 里按顺序找第一个存在的可执行文件。
fn path_lookup(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 每次都新建一个空的临时游戏目录：时间戳 + 随机串，已存在就换名字重试，
/// 所以不会复用上一次试玩留下的存档。
fn create_game_directory() -> Result<PathBuf> {
    let root = std::env::temp_dir().join(TEMP_ROOT);
    fs::create_dir_all(&root).with_context(|| format!("无法创建 {}", text(&root)))?;
    let stamp = unix_millis();
    let tag: String = Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(8)
        .collect();
    for attempt in 0..64u32 {
        let name = if attempt == 0 {
            format!("{stamp}-{tag}")
        } else {
            format!("{stamp}-{tag}-{attempt}")
        };
        let directory = root.join(name);
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(anyhow!("无法创建 {}：{error}", text(&directory))),
        }
    }
    bail!(
        "无法在 {} 里创建新的试玩目录，请清理系统临时目录后重试",
        text(&root)
    )
}

fn unix_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default()
}

/// 把世界复制到 `<目录>/saves/<folder>`，返回复制后的世界目录。
fn copy_world(directory: &Path, source: &Path, folder: &str) -> Result<PathBuf> {
    let saves = directory.join("saves");
    let target = saves.join(folder);
    fs::create_dir_all(&saves).with_context(|| format!("无法创建 {}", text(&saves)))?;
    copy_tree(source, &target)?;
    Ok(target)
}

/// 递归复制世界目录。`session.lock` 是游戏运行时的锁文件，副本里不需要，也复制不出来。
fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target).with_context(|| format!("无法创建 {}", text(target)))?;
    let entries =
        fs::read_dir(source).with_context(|| format!("无法读取世界目录 {}", text(source)))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("无法读取世界目录 {}", text(source)))?;
        let file_name = entry.file_name();
        if file_name == "session.lock" {
            continue;
        }
        let from = entry.path();
        let to = target.join(&file_name);
        let file_type = entry
            .file_type()
            .with_context(|| format!("无法读取 {}", text(&from)))?;
        if file_type.is_dir() {
            copy_tree(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to).with_context(|| format!("无法复制 {}", text(&from)))?;
        }
    }
    Ok(())
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 启动后自动点进存档用的最少量 Win32 调用。
#[cfg(windows)]
mod win {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, TRUE};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClientRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        SetCursorPos, SetForegroundWindow,
    };

    static FOUND: AtomicIsize = AtomicIsize::new(0);

    /// 找到属于 `pid` 的游戏窗口（标题包含 Minecraft）。
    pub fn find_window(pid: u32) -> Option<HWND> {
        FOUND.store(0, Ordering::SeqCst);
        unsafe {
            EnumWindows(Some(callback), pid as LPARAM);
        }
        let value = FOUND.load(Ordering::SeqCst);
        (value != 0).then_some(value as HWND)
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let pid = lparam as u32;
        let mut window_pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut window_pid);
        if window_pid != pid || IsWindowVisible(hwnd) == 0 {
            return TRUE;
        }
        let mut title = [0u16; 256];
        let length = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if length <= 0 {
            return TRUE;
        }
        let title = String::from_utf16_lossy(&title[..length as usize]);
        if title.contains("Minecraft") {
            FOUND.store(hwnd as isize, Ordering::SeqCst);
            return 0;
        }
        TRUE
    }

    /// 窗口客户区（游戏画面）的大小，单位物理像素。
    pub fn client_size(hwnd: HWND) -> (i32, i32) {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(hwnd, &mut rect);
        }
        (rect.right - rect.left, rect.bottom - rect.top)
    }

    pub fn focus(hwnd: HWND) {
        unsafe {
            SetForegroundWindow(hwnd);
        }
    }

    /// 在游戏画面（客户区）的 (x, y) 处点一下鼠标左键。
    pub fn click_client(hwnd: HWND, x: i32, y: i32) {
        let mut point = POINT { x, y };
        unsafe {
            ClientToScreen(hwnd, &mut point);
            SetCursorPos(point.x, point.y);
            std::thread::sleep(std::time::Duration::from_millis(250));
            mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
            std::thread::sleep(std::time::Duration::from_millis(80));
            mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fake {
        game: PathBuf,
        world: PathBuf,
        _root: tempfile::TempDir,
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建目录");
        }
        fs::write(path, []).expect("写入文件");
    }

    fn fake_minecraft() -> Fake {
        let root = tempfile::tempdir().expect("临时目录");
        let game = root.path().join(".minecraft");
        let version = game.join("versions").join("1.19.4");

        let libraries = json!([
            {
                "name": "org.lwjgl:lwjgl:3.3.1",
                "downloads": {
                    "artifact": { "path": "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar" }
                }
            },
            {
                "name": "org.lwjgl:lwjgl-glfw:3.3.1",
                "rules": [{ "action": "allow", "os": { "name": "windows" } }],
                "downloads": {
                    "artifact": {
                        "path": "org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1.jar"
                    }
                }
            },
            {
                "name": "ca.weblite:java-objc-bridge:1.1",
                "rules": [{ "action": "disallow", "os": { "name": "windows" } }],
                "downloads": {
                    "artifact": {
                        "path": "ca/weblite/java-objc-bridge/1.1/java-objc-bridge-1.1.jar"
                    }
                }
            }
        ]);
        let manifest = json!({
            "mainClass": "net.minecraft.client.main.Main",
            "assets": "1.19.4",
            "libraries": libraries
        });
        fs::create_dir_all(&version).expect("创建版本目录");
        fs::write(
            version.join("1.19.4.json"),
            serde_json::to_vec_pretty(&manifest).expect("序列化版本 JSON"),
        )
        .expect("写入版本 JSON");
        touch(&version.join("1.19.4.jar"));
        touch(&game.join("assets").join("indexes").join("1.19.4.json"));

        for path in [
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar",
            "org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1.jar",
            "ca/weblite/java-objc-bridge/1.1/java-objc-bridge-1.1.jar",
        ] {
            touch(&game.join("libraries").join(path));
        }
        touch(
            &game
                .join("runtime")
                .join("java-runtime-gamma")
                .join("windows-x64")
                .join("java-runtime-gamma")
                .join("bin")
                .join("javaw.exe"),
        );
        touch(
            &game
                .join("assets")
                .join("objects")
                .join("a1")
                .join("a1b2c3"),
        );

        let world = root.path().join("project").join("world");
        fs::create_dir_all(world.join("region")).expect("创建世界目录");
        fs::write(world.join("level.dat"), b"level").expect("写入 level.dat");
        fs::write(world.join("session.lock"), b"lock").expect("写入 session.lock");
        fs::write(world.join("region").join("r.0.0.mca"), b"chunks").expect("写入区块");

        Fake {
            game,
            world,
            _root: root,
        }
    }

    #[test]
    fn prepare_builds_a_launch() {
        let fake = fake_minecraft();
        if locate_java(&fake.game).is_none() {
            // 这台机器没有找到能跑 1.19.4 的 Java（17+），跳过启动参数检查。
            return;
        }
        let launch = prepare(&fake.game, &fake.world, "我的 地图").expect("准备试玩");

        // 假运行时里的 javaw 不是真的 Java，会回退到 PATH 里可用的 Java。
        assert!(launch.program.is_file(), "{}", launch.program.display());
        assert!(launch.directory.is_dir());
        assert_ne!(launch.directory, fake.game);
        assert!(launch.directory.join("natives").is_dir());
        assert!(launch.directory.join("launcher-notes.txt").is_file());
        // 复制进去的存档是临时游戏目录里的 saves/<名字>，名字保留空格。
        assert_eq!(
            launch.world,
            launch.directory.join("saves").join("我的 地图")
        );
        assert!(launch.world.join("level.dat").is_file());
        assert!(launch.world.join("region").join("r.0.0.mca").is_file());
        assert!(!launch.world.join("session.lock").exists());

        let pair = |flag: &str| {
            launch
                .args
                .windows(2)
                .find(|window| window[0] == flag)
                .map(|window| window[1].clone())
        };
        assert!(launch.args.iter().any(|arg| arg == "-cp"));
        assert!(launch.args.iter().any(|arg| arg == "-Xmx2G"));
        assert!(launch
            .args
            .iter()
            .any(|arg| arg == "net.minecraft.client.main.Main"));
        assert_eq!(
            pair("--gameDir"),
            Some(launch.directory.to_string_lossy().into_owned())
        );
        assert_eq!(
            pair("--assetsDir"),
            Some(fake.game.join("assets").to_string_lossy().into_owned())
        );
        assert_eq!(pair("--assetIndex"), Some("1.19.4".to_owned()));
        assert_eq!(pair("--version"), Some("1.19.4".to_owned()));
        assert_eq!(pair("--username"), Some("Player".to_owned()));
        assert!(!launch
            .args
            .iter()
            .any(|arg| arg == "--quickPlaySingleplayer"));

        let classpath = launch.args[3].clone();
        assert!(classpath.contains("lwjgl-3.3.1.jar"));
        assert!(classpath.contains("lwjgl-glfw-3.3.1.jar"));
        assert!(classpath.contains("1.19.4.jar"));
        assert!(!classpath.contains("java-objc-bridge-1.1.jar"));
        assert!(classpath.contains(';'));
        assert!(classpath.ends_with("1.19.4.jar"));

        let _ = fs::remove_dir_all(&launch.directory);
    }

    #[test]
    fn playtest_classpath_uses_the_discovered_client_path() {
        let fake = fake_minecraft();
        if locate_java(&fake.game).is_none() {
            return;
        }
        let external_jar = fake
            ._root
            .path()
            .join("launcher-cache/versions/1.19.4/1.19.4.jar");
        touch(&external_jar);
        let launch = prepare_with_client(&fake.game, &fake.world, "测试", &external_jar)
            .expect("使用已安装客户端");
        let classpath = &launch.args[3];
        assert!(classpath.ends_with(&external_jar.to_string_lossy().to_string()));
        assert!(!classpath.ends_with(&client_path(&fake.game).to_string_lossy().to_string()));
        let _ = fs::remove_dir_all(&launch.directory);
    }

    #[test]
    fn missing_version_json_is_reported() {
        let fake = fake_minecraft();
        fs::remove_file(
            fake.game
                .join("versions")
                .join("1.19.4")
                .join("1.19.4.json"),
        )
        .expect("删除版本 JSON");
        let error = match prepare(&fake.game, &fake.world, "测试") {
            Ok(_) => panic!("缺少版本 JSON 时不应该成功"),
            Err(error) => error,
        };
        let message = format!("{error:#}");
        assert!(message.contains("1.19.4"), "{message}");
    }

    #[test]
    fn assets_index_uses_version_assets_field() {
        let fake = fake_minecraft();
        if locate_java(&fake.game).is_none() {
            return;
        }
        let version_path = fake
            .game
            .join("versions")
            .join("1.19.4")
            .join("1.19.4.json");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&version_path).expect("读取版本 JSON"))
                .expect("解析版本 JSON");
        manifest["assets"] = json!("3");
        fs::write(
            &version_path,
            serde_json::to_vec(&manifest).expect("序列化版本 JSON"),
        )
        .expect("写入版本 JSON");
        // 1.19.4 的资源索引名是版本 JSON 里的 assets 字段（3），不是版本号。
        let error = prepare(&fake.game, &fake.world, "测试").expect_err("缺少 3.json 应该报错");
        assert!(format!("{error:#}").contains("3.json"), "{error:#}");
        touch(&fake.game.join("assets").join("indexes").join("3.json"));
        let launch = prepare(&fake.game, &fake.world, "测试").expect("有 3.json 应该成功");
        assert!(launch
            .args
            .windows(2)
            .any(|window| window[0] == "--assetIndex" && window[1] == "3"));
        let _ = fs::remove_dir_all(&launch.directory);
    }

    /// 手动测试：把 1.19.4 的运行文件下载到指定目录（`VOXEL_ATLAS_TEST_MC`，默认临时目录）。
    #[test]
    #[ignore]
    fn runtime_files_can_be_prepared() {
        let root = std::env::var_os("VOXEL_ATLAS_TEST_MC")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("voxel-atlas-mc-test"));
        let progress = |message: &str| println!("{message}");
        let client = ensure_runtime(&root, &progress, &|_| {}).expect("准备 1.19.4 运行文件");
        assert!(client.is_file());
        assert!(root.join("versions/1.19.4/1.19.4.json").is_file());
        assert!(root.join("assets/indexes/3.json").is_file());
        assert!(root
            .join("libraries/org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar")
            .is_file());
        assert!(locate_java(&root).is_some(), "应该能找到 Java");
        // 资源索引里的每个资源文件都应该已经下载到 objects/<前两位>/<hash>。
        let index: Value = serde_json::from_slice(
            &fs::read(root.join("assets/indexes/3.json")).expect("读取资源索引"),
        )
        .expect("解析资源索引");
        let objects = index["objects"].as_object().expect("资源对象");
        let missing: Vec<&str> = objects
            .iter()
            .filter_map(|(name, info)| {
                let hash = info["hash"].as_str()?;
                let target = root.join("assets/objects").join(&hash[..2]).join(hash);
                (!target.is_file()).then_some(name.as_str())
            })
            .collect();
        assert!(
            missing.is_empty(),
            "还缺 {} 个资源文件，例如 {:?}",
            missing.len(),
            missing.first()
        );
    }

    /// 手动测试：用已有的项目真正启动一次 1.19.4（`VOXEL_ATLAS_SEED_DIR` 里要有项目）。
    #[test]
    #[ignore]
    fn play_launches_the_prepared_game() {
        let dir = std::env::var_os("VOXEL_ATLAS_SEED_DIR").expect("需要 VOXEL_ATLAS_SEED_DIR");
        let store = project::Store::new(dir.into()).expect("项目目录");
        let meta = store
            .list()
            .expect("列出项目")
            .into_iter()
            .next()
            .expect("至少一个项目");
        let launch = play(
            &store,
            &meta,
            false,
            &|message| println!("{message}"),
            &|_| {},
        )
        .expect("启动游戏");
        println!("launched: {}", launch.directory.display());
        assert!(launch.world.join("level.dat").is_file());
        assert!(launch.directory.join("natives").is_dir());
    }

    /// 手动测试：只重新保存指定隔离项目，不启动客户端。用于让运行时验收
    /// 加载当前源码实际生成的数据包，而不是项目里早先保存的旧世界。
    #[test]
    #[ignore]
    fn refresh_isolated_test_world() {
        let dir = std::env::var_os("VOXEL_ATLAS_SEED_DIR").expect("需要 VOXEL_ATLAS_SEED_DIR");
        let store = project::Store::new(dir.into()).expect("项目目录");
        let meta = store
            .list()
            .expect("列出项目")
            .into_iter()
            .next()
            .expect("至少一个项目");
        let mut doc = store.open(meta.clone()).expect("打开项目");
        store
            .save(&mut doc, &project::Cover::Keep)
            .expect("重新打包项目");
        println!("refreshed: {}", store.world(meta.id).display());
    }

    #[test]
    fn every_launch_starts_from_a_fresh_copy() {
        let fake = fake_minecraft();
        if locate_java(&fake.game).is_none() {
            return;
        }
        let first = prepare(&fake.game, &fake.world, "试玩").expect("第一次试玩");
        let second = prepare(&fake.game, &fake.world, "试玩").expect("第二次试玩");
        // 每次都是新的临时目录，上一次试玩的改动不会带到下一次。
        assert_ne!(first.directory, second.directory);
        assert_ne!(first.world, second.world);
        fs::write(first.world.join("level.dat"), b"modified").expect("改写副本");
        fs::write(first.world.join("session.lock"), b"lock").expect("写入锁文件");
        assert_eq!(
            fs::read(second.world.join("level.dat")).expect("读取副本"),
            b"level"
        );
        assert!(!second.world.join("session.lock").exists());
        assert_eq!(
            fs::read(fake.world.join("level.dat")).expect("读取项目世界"),
            b"level"
        );
        let _ = fs::remove_dir_all(&first.directory);
        let _ = fs::remove_dir_all(&second.directory);
    }
}
