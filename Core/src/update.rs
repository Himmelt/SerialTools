//! 在线更新：检查 GitHub Release、下载新版本并在重启时替换当前 exe。
//!
//! 网络请求使用阻塞的 `reqwest`，由外壳放到后台线程执行，避免卡住界面；
//! 下载完成后由 Windows 上的 PowerShell 助手等待当前进程退出，再替换 exe 并重启。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 项目仓库地址（标题栏 GitHub 按钮与更新信息共用）。
pub const REPO_URL: &str = "https://github.com/Himmelt/SerialTools";
/// AtomGit 镜像仓库地址（更新源选择与仓库页共用）。
pub const ATOMGIT_REPO_URL: &str = "https://atomgit.com/Himmelt/SerialTools";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/Himmelt/SerialTools/releases/latest";
const ATOMGIT_LATEST_RELEASE_API: &str =
    "https://api.atomgit.com/api/v5/repos/Himmelt/SerialTools/releases/latest?type=latest";
const ATOMGIT_RELEASES_API: &str =
    "https://api.atomgit.com/api/v5/repos/Himmelt/SerialTools/releases?per_page=100";
const USER_AGENT: &str = concat!("SerialTools/", env!("CARGO_PKG_VERSION"));

/// 在线更新源：GitHub 主仓库或 AtomGit 镜像仓库。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    #[default]
    GitHub,
    AtomGit,
}

impl UpdateSource {
    pub const ALL: [UpdateSource; 2] = [Self::GitHub, Self::AtomGit];

    /// 配置与前端持久化使用的取值（小写）。
    pub fn id(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::AtomGit => "atomgit",
        }
    }

    /// 界面显示名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::AtomGit => "AtomGit",
        }
    }

    /// 仓库页面 / 克隆地址。
    pub fn repo_url(self) -> &'static str {
        match self {
            Self::GitHub => REPO_URL,
            Self::AtomGit => ATOMGIT_REPO_URL,
        }
    }

    /// 对应更新源的 Release 列表页（「打开下载页」按钮）。
    pub fn releases_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/Himmelt/SerialTools/releases",
            Self::AtomGit => "https://atomgit.com/Himmelt/SerialTools/releases",
        }
    }

    /// 从配置字符串解析；未知值回退为 GitHub。
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "atomgit" => Self::AtomGit,
            _ => Self::GitHub,
        }
    }
}

/// 当前运行的是哪一个外壳；Release 附件按后缀区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellVariant {
    Tauri,
    Gpui,
}

impl ShellVariant {
    /// Release 附件名 `SerialTools-<version>-win-x64-<suffix>.exe` 的后缀。
    pub fn asset_suffix(self) -> &'static str {
        match self {
            Self::Tauri => "tauri",
            Self::Gpui => "gpui",
        }
    }
}

/// 一次更新检查的结果。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// 当前版本（Cargo 包版本，如 `0.1.0`）。
    pub current: String,
    /// 最新版本（去掉 tag 前缀 `v`，如 `0.2.0`）。
    pub latest: String,
    /// 是否有比当前更新的版本。
    pub available: bool,
    /// Release 说明（来自 GitHub Release body）。
    pub notes: String,
    /// 适配当前外壳的附件名。
    pub asset_name: Option<String>,
    /// 适配当前外壳的附件下载地址。
    pub download_url: Option<String>,
    /// 附件大小（字节）；未知时为 0。
    pub size: u64,
}

/// 检查更新源上的最新 Release 是否比当前版本新。
pub fn check_update(variant: ShellVariant, source: UpdateSource) -> Result<UpdateInfo, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))?;
    let body = fetch_latest_release_json(&client, source)?;
    let mut info = parse_latest_release(&body, variant, env!("CARGO_PKG_VERSION"))?;
    if let Some(url) = info.download_url.as_mut() {
        if url.starts_with('/') {
            let base = match source {
                UpdateSource::GitHub => "https://github.com",
                UpdateSource::AtomGit => "https://atomgit.com",
            };
            *url = format!("{base}{url}");
        }
    }
    Ok(info)
}

fn fetch_latest_release_json(
    client: &reqwest::blocking::Client,
    source: UpdateSource,
) -> Result<String, String> {
    match source {
        UpdateSource::GitHub => fetch_text(client, LATEST_RELEASE_API),
        UpdateSource::AtomGit => match fetch_text(client, ATOMGIT_LATEST_RELEASE_API) {
            Ok(body) => Ok(body),
            Err(latest_err) => match fetch_text(client, ATOMGIT_RELEASES_API) {
                Ok(list) => select_latest_release_from_list(&list).ok_or_else(|| {
                    format!("获取最新版本失败：{} 仓库暂无可用 Release", source.label())
                }),
                Err(_) => Err(latest_err),
            },
        },
    }
}

fn fetch_text(client: &reqwest::blocking::Client, url: &str) -> Result<String, String> {
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| format!("获取最新版本失败：{e}"))?;
    let status = resp.status();
    let body = resp.text().map_err(|e| format!("读取版本信息失败：{e}"))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .or_else(|| v.get("error"))
                    .and_then(|m| m.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| body.trim().to_string());
        return Err(format!(
            "获取最新版本失败（HTTP {}）：{detail}",
            status.as_u16()
        ));
    }
    Ok(body)
}

/// AtomGit 的 latest 接口在部分情况下会失败，此时从 Release 列表中按语义化版本挑选最新正式版。
fn select_latest_release_from_list(body: &str) -> Option<String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(body).ok()?;
    let mut best: Option<((u64, u64, u64), &serde_json::Value)> = None;
    for item in &list {
        if item.get("prerelease").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        if item.get("release_status").and_then(|v| v.as_str()) == Some("pre") {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(version) = parse_version(tag) else {
            continue;
        };
        if best.is_none_or(|(best_version, _)| version > best_version) {
            best = Some((version, item));
        }
    }
    best.map(|(_, item)| item.to_string())
}

/// 解析 GitHub Release JSON（纯函数，便于单测）。
pub fn parse_latest_release(
    body: &str,
    variant: ShellVariant,
    current: &str,
) -> Result<UpdateInfo, String> {
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("解析版本信息失败：{e}"))?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "版本信息缺少 tag_name".to_string())?;
    let latest_tuple = parse_version(tag).ok_or_else(|| format!("无法解析最新版本号：{tag}"))?;
    let current_tuple =
        parse_version(current).ok_or_else(|| format!("无法解析当前版本号：{current}"))?;
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let available = latest_tuple > current_tuple;

    let asset = json
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|assets| {
            let suffix = format!("-{}.exe", variant.asset_suffix());
            assets.iter().find(|a| {
                let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let lower = name.to_ascii_lowercase();
                lower.ends_with(&suffix) && lower.contains("-win-")
            })
        });
    let asset_name = asset
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let download_url = asset
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let size = asset
        .and_then(|a| a.get("size"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    if available && download_url.is_none() {
        return Err(format!(
            "最新版本 v{latest} 未找到适用于当前版本的 Windows 安装包"
        ));
    }

    Ok(UpdateInfo {
        current: current.trim().trim_start_matches(['v', 'V']).to_string(),
        latest,
        available,
        notes,
        asset_name,
        download_url,
        size,
    })
}

fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 新版本下载到临时目录的路径。
pub fn download_path(info: &UpdateInfo, variant: ShellVariant) -> PathBuf {
    let version: String = info
        .latest
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir().join(format!(
        "SerialTools-{version}-win-x64-{}.exe",
        variant.asset_suffix()
    ))
}

/// 下载新版本到临时目录。`progress(已下载字节, 总字节)`（总字节未知时为 0）。
pub fn download_update(
    info: &UpdateInfo,
    variant: ShellVariant,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let url = info
        .download_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "没有可用的下载地址".to_string())?;
    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))?;
    let mut resp = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("下载更新失败：{e}"))?;
    let total = resp.content_length().unwrap_or(info.size);
    let dest = download_path(info, variant);
    let part = dest.with_extension("part");
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("创建临时目录失败：{e}"))?;
    }

    let write_result = (|| -> Result<u64, String> {
        let mut file = File::create(&part).map_err(|e| format!("创建临时文件失败：{e}"))?;
        let mut downloaded = 0u64;
        let mut last_report = 0u64;
        progress(0, total);
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = resp.read(&mut buf).map_err(|e| format!("下载中断：{e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入临时文件失败：{e}"))?;
            downloaded += n as u64;
            if downloaded - last_report >= 128 * 1024 || (total > 0 && downloaded >= total) {
                progress(downloaded, total);
                last_report = downloaded;
            }
        }
        file.flush().map_err(|e| format!("写入临时文件失败：{e}"))?;
        Ok(downloaded)
    })();

    let downloaded = match write_result {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
    };
    if downloaded == 0 {
        let _ = fs::remove_file(&part);
        return Err("下载的文件为空".to_string());
    }
    if total > 0 && downloaded != total {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "下载不完整：期望 {total} 字节，实际 {downloaded} 字节"
        ));
    }
    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&part, &dest).map_err(|e| {
        let _ = fs::remove_file(&part);
        format!("保存更新文件失败：{e}")
    })?;
    progress(downloaded, total);
    Ok(dest)
}

/// 启动替换程序并退出当前进程：等待当前 PID 退出 → 用新 exe 覆盖当前 exe → 重新启动。
///
/// 调用方在返回 `Ok` 后应立刻退出当前进程（并在此之前把配置落盘）。
#[cfg(windows)]
pub fn apply_update_and_restart(new_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !new_exe.is_file() {
        return Err(format!("更新文件不存在：{}", new_exe.display()));
    }
    let target = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
    if target == new_exe {
        return Err("更新文件与当前程序路径相同".to_string());
    }
    let ps_quote =
        |p: &Path| -> String { format!("'{}'", p.to_string_lossy().replace('\'', "''")) };
    let script_body = format!(
        r#"$ErrorActionPreference = 'Stop'
$oldPid = {old_pid}
$target = {target}
$source = {source}
$deadline = (Get-Date).AddSeconds(60)
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 200
}}
for ($i = 0; $i -lt 150; $i++) {{
    try {{
        Move-Item -LiteralPath $source -Destination $target -Force -ErrorAction Stop
        break
    }} catch {{
        Start-Sleep -Milliseconds 200
    }}
}}
try {{
    Start-Process -FilePath $target -WorkingDirectory (Split-Path -Parent $target)
}} catch {{}}
Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
"#,
        old_pid = std::process::id(),
        target = ps_quote(&target),
        source = ps_quote(new_exe),
    );
    let script_path =
        std::env::temp_dir().join(format!("serialtools-update-{}.ps1", std::process::id()));
    let mut bytes = Vec::with_capacity(script_body.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(script_body.as_bytes());
    fs::write(&script_path, bytes).map_err(|e| format!("写入更新脚本失败：{e}"))?;

    let spawned = Command::new("powershell.exe")
        .arg("-NoProfile")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-File")
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(e) = spawned {
        let _ = fs::remove_file(&script_path);
        return Err(format!("启动更新程序失败：{e}"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn apply_update_and_restart(_new_exe: &Path) -> Result<(), String> {
    Err("自动替换重启仅支持 Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release_json(tag: &str, notes: &str, assets: &[(&str, u64)]) -> String {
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
        serde_json::json!({
            "tag_name": tag,
            "body": notes,
            "assets": assets,
        })
        .to_string()
    }

    #[test]
    fn version_parse_and_compare() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.1.0"), Some((0, 1, 0)));
        assert!(parse_version("v1.2").is_none());
        assert!(parse_version("v1.2.3-beta.1").is_none());
        assert!(parse_version("v1.2.3.4").is_none());
    }

    #[test]
    fn picks_asset_for_variant() {
        let body = release_json(
            "v0.2.0",
            "## 更新内容\n- 修复问题",
            &[
                ("SerialTools-0.2.0-win-x64-tauri.exe", 100),
                ("SerialTools-0.2.0-win-x64-gpui.exe", 200),
            ],
        );
        let tauri = parse_latest_release(&body, ShellVariant::Tauri, "0.1.0").unwrap();
        assert!(tauri.available);
        assert_eq!(tauri.latest, "0.2.0");
        assert_eq!(tauri.notes, "## 更新内容\n- 修复问题");
        assert_eq!(
            tauri.asset_name.as_deref(),
            Some("SerialTools-0.2.0-win-x64-tauri.exe")
        );
        assert_eq!(tauri.size, 100);
        assert_eq!(
            tauri.download_url.as_deref(),
            Some("https://example.com/SerialTools-0.2.0-win-x64-tauri.exe")
        );

        let gpui = parse_latest_release(&body, ShellVariant::Gpui, "0.1.0").unwrap();
        assert_eq!(
            gpui.asset_name.as_deref(),
            Some("SerialTools-0.2.0-win-x64-gpui.exe")
        );
        assert_eq!(gpui.size, 200);
    }

    #[test]
    fn same_or_older_version_not_available() {
        let body = release_json(
            "v0.1.0",
            "",
            &[("SerialTools-0.1.0-win-x64-tauri.exe", 100)],
        );
        let info = parse_latest_release(&body, ShellVariant::Tauri, "0.1.0").unwrap();
        assert!(!info.available);

        let older = release_json(
            "v0.0.9",
            "",
            &[("SerialTools-0.0.9-win-x64-tauri.exe", 100)],
        );
        let info = parse_latest_release(&older, ShellVariant::Tauri, "0.1.0").unwrap();
        assert!(!info.available);
    }

    #[test]
    fn missing_asset_is_error_when_available() {
        let body = release_json("v0.2.0", "", &[("SerialTools-0.2.0-win-x64-gpui.exe", 200)]);
        let err = parse_latest_release(&body, ShellVariant::Tauri, "0.1.0").unwrap_err();
        assert!(
            err.contains("未找到适用于当前版本的 Windows 安装包"),
            "{err}"
        );
    }

    #[test]
    fn invalid_release_json_is_error() {
        assert!(parse_latest_release("not json", ShellVariant::Tauri, "0.1.0").is_err());
        assert!(parse_latest_release("{}", ShellVariant::Tauri, "0.1.0").is_err());
    }

    #[test]
    fn atomgit_release_list_picks_highest_stable_version() {
        let list = serde_json::json!([
            { "tag_name": "v0.3.0", "prerelease": true, "body": "pre", "assets": [] },
            { "tag_name": "v0.2.0", "prerelease": false, "body": "old", "assets": [] },
            {
                "tag_name": "v0.4.0",
                "prerelease": false,
                "body": "new",
                "assets": [{
                    "name": "SerialTools-0.4.0-win-x64-tauri.exe",
                    "size": 123,
                    "browser_download_url": "https://example.com/SerialTools-0.4.0-win-x64-tauri.exe"
                }]
            },
            { "tag_name": "v0.1.0", "prerelease": false, "body": "oldest", "assets": [] }
        ])
        .to_string();
        let picked = select_latest_release_from_list(&list).expect("应能选出最新版本");
        let info = parse_latest_release(&picked, ShellVariant::Tauri, "0.1.0").unwrap();
        assert_eq!(info.latest, "0.4.0");
        assert!(info.available);
        assert_eq!(info.notes, "new");
        assert!(select_latest_release_from_list("[]").is_none());
        assert!(select_latest_release_from_list("not json").is_none());
    }

    #[test]
    fn update_source_round_trips_lowercase_id() {
        assert_eq!(UpdateSource::default(), UpdateSource::GitHub);
        assert_eq!(UpdateSource::GitHub.id(), "github");
        assert_eq!(UpdateSource::AtomGit.id(), "atomgit");
        assert_eq!(UpdateSource::from_id("atomgit"), UpdateSource::AtomGit);
        assert_eq!(UpdateSource::from_id("unknown"), UpdateSource::GitHub);
        let json = serde_json::to_string(&UpdateSource::AtomGit).unwrap();
        assert_eq!(json, "\"atomgit\"");
        let parsed: UpdateSource = serde_json::from_str("\"github\"").unwrap();
        assert_eq!(parsed, UpdateSource::GitHub);
    }
}
