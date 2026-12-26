//! 下载、SHA-256 校验与本地缓存（与 UI 无关）。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::release::{parse_sha256sums, UpdateInfo};
use crate::sha256::{hex_encode, Sha256};
use crate::spec::UpdateSpec;
use crate::version::parse_version;

const USER_AGENT: &str = "serialtools-update/0.1";

/// 新版本下载 + 校验成功后的结果。
#[derive(Clone, Debug)]
pub struct DownloadedUpdate {
    pub path: PathBuf,
    pub sha256: String,
}

/// 下载失败原因：用户主动取消，或真实错误。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    Failed(String),
}

impl DownloadError {
    pub fn message(&self) -> String {
        match self {
            Self::Cancelled => "已取消下载".to_string(),
            Self::Failed(msg) => msg.clone(),
        }
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// 已下载并校验通过的安装包缓存元数据（与 exe 同目录，文件名 `<exe>.json`）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedUpdate {
    pub info: UpdateInfo,
    pub path: String,
    pub sha256: String,
    /// 缓存时间（Unix 毫秒）。
    #[serde(default)]
    pub cached_at: u64,
    /// 外壳后缀：与应用注入的 `asset_suffix` 对应。
    #[serde(default)]
    pub variant: String,
}

impl CachedUpdate {
    /// 是否与当前外壳 / 指定版本匹配（不检查文件）。
    pub fn matches(&self, spec: &UpdateSpec, version: &str) -> bool {
        self.variant == spec.asset_suffix && self.info.latest == version
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn build_client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

/// 新版本在缓存目录中的路径。
pub fn download_path(spec: &UpdateSpec, info: &UpdateInfo) -> PathBuf {
    spec.cache_dir.join(spec.cache_file_name(&info.latest))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_encode(&h.finalize()))
}

/// 下载并校验新版本到缓存目录。`progress(已下载字节, 总字节)`（总字节未知时为 0）。
///
/// 读循环会检查 `cancel`，取消或失败时清理 `.part` 临时文件；下载完成后必须通过
/// SHA-256 校验才会落入缓存并写入元数据，只有校验通过才返回 `Ok`。
pub fn download_update(
    spec: &UpdateSpec,
    info: &UpdateInfo,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DownloadedUpdate, DownloadError> {
    let url = info
        .download_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .ok_or_else(|| DownloadError::Failed("没有可用的下载地址".to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    let dir = &spec.cache_dir;
    fs::create_dir_all(dir).map_err(|e| DownloadError::Failed(format!("创建更新缓存目录失败：{e}")))?;
    let dest = spec.cache_dir.join(spec.cache_file_name(&info.latest));
    let part = dest.with_extension("part");
    let _ = fs::remove_file(&part);

    let client = build_client(Duration::from_secs(600)).map_err(DownloadError::Failed)?;
    let mut resp = client
        .get(url)
        .header("Accept-Encoding", "identity")
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| DownloadError::Failed(format!("下载更新失败：{e}")))?;
    let total = resp
        .content_length()
        .filter(|v| *v > 0)
        .unwrap_or(info.size);
    progress(0, total);

    let cleanup = |part: &Path| {
        let _ = fs::remove_file(part);
    };

    let mut file = File::create(&part).map_err(|e| {
        DownloadError::Failed(format!("创建临时文件失败：{e}"))
    })?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut last_report = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            cleanup(&part);
            return Err(DownloadError::Cancelled);
        }
        let n = match resp.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(file);
                cleanup(&part);
                return Err(if cancel.load(Ordering::Relaxed) {
                    DownloadError::Cancelled
                } else {
                    DownloadError::Failed(format!("下载中断：{e}"))
                });
            }
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if let Err(e) = file.write_all(&buf[..n]) {
            drop(file);
            cleanup(&part);
            return Err(DownloadError::Failed(format!("写入临时文件失败：{e}")));
        }
        downloaded += n as u64;
        if downloaded - last_report >= 128 * 1024 || (total > 0 && downloaded >= total) {
            progress(downloaded, total);
            last_report = downloaded;
        }
    }
    if let Err(e) = file.flush().and_then(|_| file.sync_all()) {
        drop(file);
        cleanup(&part);
        return Err(DownloadError::Failed(format!("写入临时文件失败：{e}")));
    }
    drop(file);

    if cancel.load(Ordering::Relaxed) {
        cleanup(&part);
        return Err(DownloadError::Cancelled);
    }
    if downloaded == 0 {
        cleanup(&part);
        return Err(DownloadError::Failed("下载的文件为空".to_string()));
    }
    if total > 0 && downloaded != total {
        cleanup(&part);
        return Err(DownloadError::Failed(format!(
            "下载不完整：期望 {total} 字节，实际 {downloaded} 字节"
        )));
    }
    // 通知界面进入校验阶段（已下载字节 == 总字节）
    progress(downloaded, total.max(downloaded));

    let sha256 = hex_encode(&hasher.finalize());
    let expected = match info.sha256.clone() {
        Some(hash) => Some(hash),
        None => fetch_checksum_for_verify(&client, info),
    };
    let Some(expected) = expected else {
        cleanup(&part);
        return Err(DownloadError::Failed(
            "发布页未提供有效的 SHA-256 校验值，无法校验安装包".to_string(),
        ));
    };
    if cancel.load(Ordering::Relaxed) {
        cleanup(&part);
        return Err(DownloadError::Cancelled);
    }
    if !sha256.eq_ignore_ascii_case(&expected) {
        cleanup(&part);
        return Err(DownloadError::Failed(format!(
            "SHA-256 校验失败：安装包可能不完整或已被篡改（期望 {expected}，实际 {sha256}）"
        )));
    }

    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&part, &dest).map_err(|e| {
        cleanup(&part);
        DownloadError::Failed(format!("保存更新文件失败：{e}"))
    })?;

    let meta = CachedUpdate {
        info: info.clone(),
        path: dest.to_string_lossy().into_owned(),
        sha256: sha256.clone(),
        cached_at: now_ms(),
        variant: spec.asset_suffix.clone(),
    };
    let meta_path = UpdateSpec::cache_meta_path(&dest);
    if let Err(e) = fs::write(
        &meta_path,
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    ) {
        let _ = fs::remove_file(&dest);
        let _ = fs::remove_file(&meta_path);
        return Err(DownloadError::Failed(format!("写入更新缓存信息失败：{e}")));
    }
    cleanup_cache_dir(dir, spec, Some(&dest));
    Ok(DownloadedUpdate {
        path: dest,
        sha256,
    })
}

fn fetch_checksum_for_verify(
    client: &reqwest::blocking::Client,
    info: &UpdateInfo,
) -> Option<String> {
    let url = info.checksum_url.as_deref()?;
    let asset_name = info.asset_name.as_deref()?;
    let resp = client
        .get(url)
        .header("Accept-Encoding", "identity")
        .timeout(Duration::from_secs(15))
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().ok()?;
    parse_sha256sums(&text, asset_name)
}

/// 清理当前外壳在缓存目录中的旧包；只保留 `keep` 指向的 exe 及其元数据。
fn cleanup_cache_dir(dir: &Path, spec: &UpdateSpec, keep: Option<&Path>) {
    let keep_meta = keep.map(UpdateSpec::cache_meta_path);
    let suffix = spec.asset_suffix_tail();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(&spec.app_name) {
            continue;
        }
        if !name.contains(&suffix) {
            continue;
        }
        if keep.is_some_and(|k| k == path) || keep_meta.as_deref().is_some_and(|m| m == path) {
            continue;
        }
        let _ = fs::remove_file(&path);
    }
}

/// 启动时恢复已缓存且校验通过的更新包；过期、损坏或与当前版本不匹配的包会被清理。
pub fn restore_cached_update(spec: &UpdateSpec) -> Option<CachedUpdate> {
    restore_cached_from_dir(&spec.cache_dir, spec, &spec.current_version)
}

fn restore_cached_from_dir(
    dir: &Path,
    spec: &UpdateSpec,
    current: &str,
) -> Option<CachedUpdate> {
    let current_clean = current.trim().trim_start_matches(['v', 'V']);
    let current_version = parse_version(current_clean)?;
    let suffix = spec.asset_suffix.as_str();
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(crate::version::Version, CachedUpdate)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(&spec.app_name) || !name.ends_with(".exe.json") {
            continue;
        }
        let parsed = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<CachedUpdate>(&text).ok());
        let Some(mut cached) = parsed else {
            let _ = fs::remove_file(&path);
            continue;
        };
        let exe = PathBuf::from(&cached.path);
        let meta_name_ok = exe.file_name().and_then(|n| n.to_str()) == Some(&name[..name.len() - 5]);
        let version = parse_version(&cached.info.latest);
        let newer = version.as_ref().is_some_and(|v| v > &current_version);
        let valid = meta_name_ok
            && cached.variant == suffix
            && exe.is_file()
            && newer
            && sha256_file(&exe).is_ok_and(|h| h.eq_ignore_ascii_case(&cached.sha256));
        if !valid {
            let _ = fs::remove_file(&path);
            if meta_name_ok || cached.variant == suffix {
                let _ = fs::remove_file(&exe);
            }
            continue;
        }
        let version = version.unwrap();
        cached.info.current = current_clean.to_string();
        if best.as_ref().is_none_or(|(cur, _)| version > *cur) {
            best = Some((version, cached));
        }
    }

    let keep = best.as_ref().map(|(_, c)| PathBuf::from(&c.path));
    cleanup_cache_dir(dir, spec, keep.as_deref());
    best.map(|(_, cached)| cached)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::parse_latest_release;
    use crate::sha256::sha256_hex;
    use crate::spec::{test_spec, UpdateSource};

    fn release_json(tag: &str, assets: &[(&str, u64)]) -> String {
        let assets: Vec<serde_json::Value> = assets
            .iter()
            .map(|(name, size)| {
                serde_json::json!({
                    "name": name,
                    "size": size,
                    "browser_download_url": format!("https://example.com/{name}"),
                })
            })
            .collect();
        serde_json::json!({ "tag_name": tag, "body": "", "assets": assets }).to_string()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "serialtools-update-kit-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cache_round_trip_and_cleanup() {
        let dir = temp_dir("cache");
        let spec = UpdateSpec {
            cache_dir: dir.clone(),
            ..test_spec()
        };
        let exe = dir.join(spec.cache_file_name("0.2.0"));
        fs::write(&exe, b"new exe bytes").unwrap();
        let hash = sha256_hex(b"new exe bytes");
        let mut info = parse_latest_release(
            &spec,
            &release_json("v0.2.0", &[("DemoApp-0.2.0-win-x64-shell.exe", 100)]),
            UpdateSource::GitHub,
        )
        .unwrap();
        info.sha256 = Some(hash.clone());
        let cached = CachedUpdate {
            info,
            path: exe.to_string_lossy().into_owned(),
            sha256: hash.clone(),
            cached_at: 1,
            variant: "shell".into(),
        };
        fs::write(
            UpdateSpec::cache_meta_path(&exe),
            serde_json::to_string(&cached).unwrap(),
        )
        .unwrap();
        let other = dir.join("DemoApp-0.2.0-win-x64-other.exe");
        fs::write(&other, b"other").unwrap();

        let restored = restore_cached_from_dir(&dir, &spec, "0.1.0").unwrap();
        assert_eq!(restored.info.latest, "0.2.0");
        assert_eq!(restored.info.current, "0.1.0");
        assert_eq!(restored.sha256, hash);
        assert!(exe.is_file());
        assert!(other.is_file(), "不应清理另一个外壳的缓存");

        assert!(restore_cached_from_dir(&dir, &spec, "0.2.0").is_none());
        assert!(!exe.exists());
        assert!(!UpdateSpec::cache_meta_path(&exe).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_rejects_missing_url_and_respects_cancel() {
        let dir = temp_dir("cancel");
        let spec = UpdateSpec {
            cache_dir: dir.clone(),
            ..test_spec()
        };
        let info = parse_latest_release(
            &spec,
            &release_json("v0.2.0", &[("DemoApp-0.2.0-win-x64-shell.exe", 100)]),
            UpdateSource::GitHub,
        )
        .unwrap();
        let cancel = AtomicBool::new(true);
        let err = download_update(&spec, &info, &cancel, &mut |_, _| {}).unwrap_err();
        assert_eq!(err, DownloadError::Cancelled);

        let mut no_url = info.clone();
        no_url.download_url = None;
        let err = download_update(&spec, &no_url, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(matches!(err, DownloadError::Failed(msg) if msg.contains("没有可用的下载地址")));

        let _ = fs::remove_dir_all(&dir);
    }
}
