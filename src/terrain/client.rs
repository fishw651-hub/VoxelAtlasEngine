use anyhow::{bail, Context, Result};
use sha1::{Digest, Sha1};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

/// 目标版本，同时是版本 JSON、客户端 JAR 和资源索引的文件名。
pub const VERSION: &str = "1.19.4";
const CLIENT_SHA1: &str = "958928a560c9167687bea0cefeb7375da1e552a8";
const CLIENT_SIZE: u64 = 23_476_620;
const CLIENT_SOURCES: [(&str, &str); 3] = [
    ("BMCLAPI", "https://bmclapi2.bangbang93.com/version/1.19.4/client"),
    ("MCBBS 下载镜像", "https://download.mcbbs.net/version/1.19.4/client"),
    ("Mojang 官方", "https://piston-data.mojang.com/v1/objects/958928a560c9167687bea0cefeb7375da1e552a8/client.jar"),
];
static CLIENT_INSTALL: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy)]
pub(crate) struct DownloadProgress {
    pub source: &'static str,
    pub received: u64,
    pub total: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum ClientProgress {
    Downloading(DownloadProgress),
    Finished,
}

/// 本地运行 1.19.4 的根目录：默认 `%APPDATA%\Voxel Atlas\minecraft`，
/// `VOXEL_ATLAS_MINECRAFT_DIR` 可以指定已有的游戏目录（例如官方 .minecraft）。
pub(crate) fn game_root() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("VOXEL_ATLAS_MINECRAFT_DIR") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    let cache = super::cache_dir()
        .context("无法确定缓存目录，请设置 VOXEL_ATLAS_CACHE 或 VOXEL_ATLAS_MINECRAFT_DIR")?;
    Ok(cache.join("minecraft"))
}

pub(crate) fn client_path(root: &Path) -> PathBuf {
    root.join("versions")
        .join(VERSION)
        .join(format!("{VERSION}.jar"))
}

pub(crate) fn prepare_client(progress: &dyn Fn(ClientProgress)) -> Result<PathBuf> {
    ensure_client(&game_root()?, progress)
}

/// 找到并直接使用已有的 1.19.4 客户端 JAR。
pub(crate) fn discover_installed_client() -> Option<PathBuf> {
    installed_client_candidates()
        .into_iter()
        .find(|path| file_ok(path, CLIENT_SIZE, CLIENT_SHA1))
}

fn installed_client_candidates() -> Vec<PathBuf> {
    let suffix = Path::new("versions")
        .join(VERSION)
        .join(format!("{VERSION}.jar"));
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("VOXEL_ATLAS_MINECRAFT_JAR") {
        candidates.push(PathBuf::from(path));
    }
    for variable in ["VOXEL_ATLAS_MINECRAFT_DIR", "APPDATA", "HOME"] {
        let Some(root) = std::env::var_os(variable).filter(|root| !root.is_empty()) else {
            continue;
        };
        let root = PathBuf::from(root);
        if variable == "VOXEL_ATLAS_MINECRAFT_DIR" {
            candidates.push(root.join(&suffix));
        } else {
            candidates.push(root.join(".minecraft").join(&suffix));
            candidates.push(
                root.join("Library/Application Support/minecraft")
                    .join(&suffix),
            );
        }
    }
    let mut roots = Vec::new();
    if let Ok(current) = std::env::current_dir() {
        roots.extend(current.ancestors().map(Path::to_path_buf));
    }
    if let Ok(exe) = std::env::current_exe() {
        roots.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    candidates.extend(roots.iter().flat_map(|root| {
        root.ancestors()
            .map(|dir| dir.join(".minecraft").join(&suffix))
    }));
    if let Ok(root) = game_root() {
        candidates.push(client_path(&root));
    }
    let mut seen = HashSet::new();
    candidates.retain(|path| seen.insert(path.clone()));
    candidates
}

pub(crate) fn installed_client_paths() -> Vec<PathBuf> {
    installed_client_candidates()
}

/// 同一份校验过的客户端供编辑器和试玩使用。
pub(crate) fn ensure_client(root: &Path, progress: &dyn Fn(ClientProgress)) -> Result<PathBuf> {
    let _install = CLIENT_INSTALL
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let path = client_path(root);
    if file_ok(&path, CLIENT_SIZE, CLIENT_SHA1) {
        return Ok(path);
    }
    if let Some(installed) = installed_client_candidates()
        .into_iter()
        .chain(super::client_jar_candidates())
        .filter(|candidate| candidate != &path)
        .find(|candidate| file_ok(candidate, CLIENT_SIZE, CLIENT_SHA1))
    {
        return Ok(installed);
    }
    download_from_sources(&CLIENT_SOURCES, &path, CLIENT_SHA1, CLIENT_SIZE, progress)?;
    Ok(path)
}

fn download_from_sources(
    sources: &[(&'static str, &str)],
    target: &Path,
    sha1: &str,
    size: u64,
    progress: &dyn Fn(ClientProgress),
) -> Result<()> {
    let mut errors = Vec::new();
    for &(source, url) in sources {
        let report = |received| {
            progress(ClientProgress::Downloading(DownloadProgress {
                source,
                received,
                total: size,
            }));
        };
        report(0);
        let mut last_update = Instant::now();
        let result = download_file_with_progress(url, target, sha1, size, |received| {
            if received == size || last_update.elapsed() >= Duration::from_millis(80) {
                report(received);
                last_update = Instant::now();
            }
        });
        match result {
            Ok(()) => {
                progress(ClientProgress::Finished);
                return Ok(());
            }
            Err(error) => errors.push(format!("{source}：{error:#}")),
        }
    }
    progress(ClientProgress::Finished);
    bail!("无法下载 Minecraft {VERSION} 客户端\n{}", errors.join("\n"))
}

pub(crate) fn file_ok(path: &Path, size: u64, sha1: &str) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    if size != 0 && metadata.len() != size {
        return false;
    }
    if sha1.is_empty() {
        return true;
    }
    match fs::File::open(path) {
        Ok(mut file) => {
            let mut hasher = Sha1::new();
            io::copy(&mut file, &mut hasher).is_ok()
                && format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(sha1)
        }
        Err(_) => false,
    }
}

/// 下载到同目录临时文件，校验 SHA1 和大小后再替换目标。
pub(crate) fn download_file(url: &str, target: &Path, sha1: &str, size: u64) -> Result<()> {
    download_file_with_progress(url, target, sha1, size, |_| {})
}

fn download_file_with_progress(
    url: &str,
    target: &Path,
    sha1: &str,
    size: u64,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let parent = target.parent().context("下载目标缺少父目录")?;
    fs::create_dir_all(parent).with_context(|| format!("无法创建 {}", parent.display()))?;
    let mut reader = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .build()
        .get(url)
        .call()
        .with_context(|| format!("无法下载 {url}"))?
        .into_reader();
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut hasher = Sha1::new();
    let mut buffer = [0u8; 128 * 1024];
    let mut total = 0_u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .with_context(|| format!("下载中断：{url}"))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if size != 0 && total > size {
            bail!("{url} 下载校验失败（大小不匹配）");
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .with_context(|| format!("无法写入 {}", target.display()))?;
        progress(total);
    }
    let digest = format!("{:x}", hasher.finalize());
    if (!sha1.is_empty() && !sha1.eq_ignore_ascii_case(&digest)) || (size != 0 && total != size) {
        bail!("{url} 下载校验失败（SHA1 或大小不匹配）");
    }
    file.persist(target)
        .with_context(|| format!("无法保存 {}", target.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, net::TcpListener};

    #[test]
    fn domestic_mirrors_are_tried_before_mojang() {
        assert!(CLIENT_SOURCES[0].0.contains("BMCLAPI"));
        assert!(CLIENT_SOURCES[0].1.contains("bmclapi"));
        assert!(CLIENT_SOURCES[1].0.contains("MCBBS"));
        assert!(CLIENT_SOURCES[1].1.contains("mcbbs"));
        assert!(CLIENT_SOURCES[2].0.contains("Mojang"));
        assert!(CLIENT_SOURCES[2].1.contains("piston-data.mojang.com"));
    }

    #[test]
    fn retry_resets_byte_progress_and_installs_only_verified_download() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for body in [b"wrong", b"hello"] {
                let (mut stream, _) = server.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = io::BufReader::new(&mut stream);
                let mut line = String::new();
                loop {
                    use std::io::BufRead;
                    line.clear();
                    if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n")
                    .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let url = format!("http://{address}/client.jar");
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("client.jar");
        let events = RefCell::new(Vec::new());
        download_from_sources(
            &[("第一镜像", &url), ("备用镜像", &url)],
            &target,
            &format!("{:x}", Sha1::digest(b"hello")),
            5,
            &|event| events.borrow_mut().push(event),
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(fs::read(target).unwrap(), b"hello");
        let events = events.into_inner();
        assert!(matches!(events.last(), Some(ClientProgress::Finished)));
        let bytes: Vec<_> = events
            .into_iter()
            .filter_map(|event| match event {
                ClientProgress::Downloading(progress) => Some((progress.source, progress.received)),
                ClientProgress::Finished => None,
            })
            .collect();
        assert_eq!(
            bytes,
            [
                ("第一镜像", 0),
                ("第一镜像", 5),
                ("备用镜像", 0),
                ("备用镜像", 5)
            ]
        );
    }

    #[test]
    fn valid_installed_client_is_used_directly() {
        let Some(installed) = installed_client_candidates()
            .iter()
            .find(|path| file_ok(path, CLIENT_SIZE, CLIENT_SHA1))
            .cloned()
        else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let target = client_path(dir.path());
        crate::minecraft::atomic_write(&target, b"partial jar").unwrap();
        let reused =
            ensure_client(dir.path(), &|_| panic!("existing client should be reused")).unwrap();
        assert_eq!(reused, installed);
        assert_eq!(fs::read(target).unwrap(), b"partial jar");
        assert!(file_ok(&reused, CLIENT_SIZE, CLIENT_SHA1));
    }
}
