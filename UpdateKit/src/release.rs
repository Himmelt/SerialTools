//! Release 查询与解析：只查询当前选中的更新源，不做跨源自动回退。
//!
//! 同一更新源内：latest 接口失败时回退到该源的 Release 列表，按语义化版本挑选最新稳定版。

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::spec::{UpdateSource, UpdateSpec};
use crate::version::parse_version;

const USER_AGENT: &str = "serialtools-update/0.1";

/// 一次更新检查的结果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// 当前版本（如 `0.1.0`）。
    pub current: String,
    /// 最新版本（去掉 tag 前缀 `v`）。
    pub latest: String,
    /// 是否有比当前更新的版本。
    pub available: bool,
    /// Release 说明。
    pub notes: String,
    /// 适配当前外壳的附件名；无对应安装包时为空。
    pub asset_name: Option<String>,
    /// 适配当前外壳的附件下载地址；无可用附件时为空。
    pub download_url: Option<String>,
    /// 附件大小（字节）；未知时为 0。
    pub size: u64,
    /// 该版本对应的 Release 页面地址（直达具体 tag）。
    #[serde(default)]
    pub release_url: String,
    /// 发布时间（ISO-8601 原文，可能为空）。
    #[serde(default)]
    pub published_at: String,
    /// 实际命中的更新源。
    #[serde(default)]
    pub source: UpdateSource,
    /// 同一 Release 的 `SHA256SUMS.txt` 下载地址。
    #[serde(default)]
    pub checksum_url: Option<String>,
    /// 期望的 SHA-256。
    #[serde(default)]
    pub sha256: Option<String>,
}

impl UpdateInfo {
    /// 是否有可下载的安装包。
    pub fn has_asset(&self) -> bool {
        self.download_url.as_deref().is_some_and(|u| !u.is_empty())
    }
}

fn build_client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

/// 检查当前选中更新源上的最新 Release。
///
/// 只请求 `source` 对应的源，不自动回退另一个源。
pub fn check_update(spec: &UpdateSpec, source: UpdateSource) -> Result<UpdateInfo, String> {
    let client = build_client(Duration::from_secs(20))?;
    let body = fetch_latest_release_json(&client, spec, source)?;
    let mut info = parse_latest_release(spec, &body, source)?;
    resolve_relative_urls(&mut info, source);
    resolve_checksum(&client, &mut info);
    Ok(info)
}

fn fetch_latest_release_json(
    client: &reqwest::blocking::Client,
    spec: &UpdateSpec,
    source: UpdateSource,
) -> Result<String, String> {
    let latest_api = spec.latest_api_url(source);
    let list_api = spec.releases_api_url(source);
    match fetch_text(client, &latest_api) {
        Ok(body) => Ok(body),
        Err(latest_err) => match fetch_text(client, &list_api) {
            Ok(list) => select_latest_release_from_list(&list).ok_or_else(|| {
                format!(
                    "获取最新版本失败：{} 仓库暂无可用 Release",
                    source.label()
                )
            }),
            Err(_) => Err(latest_err),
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

/// 从 Release 列表中按语义化版本挑选最新正式版。
pub fn select_latest_release_from_list(body: &str) -> Option<String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(body).ok()?;
    let mut best: Option<(crate::version::Version, &serde_json::Value)> = None;
    for item in &list {
        if item.get("draft").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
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
        if version.is_prerelease() {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(best_version, _)| version > *best_version)
        {
            best = Some((version, item));
        }
    }
    best.map(|(_, item)| item.to_string())
}

/// 解析 Release JSON（纯函数）。
///
/// 若最新版本没有当前外壳对应的安装包，仍返回 `Ok`（`download_url` 为 `None`），
/// 由界面提示「暂无可下载安装包」并引导到 Release 页面。
pub fn parse_latest_release(
    spec: &UpdateSpec,
    body: &str,
    source: UpdateSource,
) -> Result<UpdateInfo, String> {
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("解析版本信息失败：{e}"))?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "版本信息缺少 tag_name".to_string())?;
    let latest_version = parse_version(tag).ok_or_else(|| format!("无法解析最新版本号：{tag}"))?;
    let current_clean = spec
        .current_version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let current_version =
        parse_version(&current_clean).ok_or_else(|| format!("无法解析当前版本号：{current_clean}"))?;
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let available = latest_version > current_version;

    let assets = json.get("assets").and_then(|v| v.as_array());
    let suffix = spec.asset_suffix_tail();
    let find_asset = |pred: &dyn Fn(&str) -> bool| -> Option<&serde_json::Value> {
        assets.and_then(|list| {
            list.iter().find(|a| {
                let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
                pred(name)
            })
        })
    };
    let asset = find_asset(&|name| {
        let lower = name.to_ascii_lowercase();
        lower.ends_with(&suffix) && lower.contains("-win-")
    });
    let asset_name = asset
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let download_url = asset
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|v| v.as_str())
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    let size = asset
        .and_then(|a| a.get("size"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let checksum_url = find_asset(&|name| name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|v| v.as_str())
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    // 部分源（AtomGit / 新版 GitHub）直接给出附件摘要 `sha256:<hex>`
    let sha256 = asset
        .and_then(|a| a.get("digest"))
        .and_then(|v| v.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| is_sha256_hex(h))
        .map(|h| h.to_ascii_lowercase());

    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}/tag/{tag}", spec.releases_url(source)));
    let published_at = json
        .get("published_at")
        .or_else(|| json.get("created_at"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(UpdateInfo {
        current: current_clean,
        latest,
        available,
        notes,
        asset_name,
        download_url,
        size,
        release_url: html_url,
        published_at,
        source,
        checksum_url,
        sha256,
    })
}

fn resolve_relative_urls(info: &mut UpdateInfo, source: UpdateSource) {
    let base = match source {
        UpdateSource::GitHub => "https://github.com",
        UpdateSource::AtomGit => "https://atomgit.com",
    };
    let fix = |url: &mut String| {
        if url.starts_with('/') {
            *url = format!("{base}{url}");
        }
    };
    if let Some(url) = info.download_url.as_mut() {
        fix(url);
    }
    if let Some(url) = info.checksum_url.as_mut() {
        fix(url);
    }
}

/// 拉取同一 Release 的 `SHA256SUMS.txt`，取出当前安装包的期望哈希（失败时静默保留已有值）。
fn resolve_checksum(client: &reqwest::blocking::Client, info: &mut UpdateInfo) {
    if info.sha256.is_some() {
        return;
    }
    let (Some(url), Some(asset_name)) = (info.checksum_url.as_deref(), info.asset_name.as_deref())
    else {
        return;
    };
    let Ok(resp) = client.get(url).send() else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    let Ok(text) = resp.text() else {
        return;
    };
    if let Some(hash) = parse_sha256sums(&text, asset_name) {
        info.sha256 = Some(hash);
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// 解析 `sha256sum` 风格的校验文件：`<64位hex>  [*]<文件名>`。
pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if !is_sha256_hex(hash) {
            continue;
        }
        let name = name.trim_start_matches('*');
        if name == filename || name.rsplit(['/', '\\']).next() == Some(filename) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::test_spec;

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
            "html_url": format!("https://example.com/releases/tag/{tag}"),
            "published_at": "2026-12-18T10:00:00Z",
            "assets": assets,
        })
        .to_string()
    }

    #[test]
    fn picks_asset_for_shell_suffix() {
        let spec = test_spec();
        let body = release_json(
            "v0.2.0",
            "## 更新内容\n- 修复问题",
            &[
                ("DemoApp-0.2.0-win-x64-shell.exe", 100),
                ("DemoApp-0.2.0-win-x64-other.exe", 200),
                ("SHA256SUMS.txt", 120),
            ],
        );
        let info = parse_latest_release(&spec, &body, UpdateSource::GitHub).unwrap();
        assert!(info.available);
        assert_eq!(info.current, "0.1.0");
        assert_eq!(info.latest, "0.2.0");
        assert_eq!(info.notes, "## 更新内容\n- 修复问题");
        assert_eq!(
            info.asset_name.as_deref(),
            Some("DemoApp-0.2.0-win-x64-shell.exe")
        );
        assert_eq!(info.size, 100);
        assert_eq!(
            info.download_url.as_deref(),
            Some("https://example.com/DemoApp-0.2.0-win-x64-shell.exe")
        );
        assert_eq!(info.release_url, "https://example.com/releases/tag/v0.2.0");
        assert_eq!(info.published_at, "2026-12-18T10:00:00Z");
        assert_eq!(info.source, UpdateSource::GitHub);
        assert_eq!(
            info.checksum_url.as_deref(),
            Some("https://example.com/SHA256SUMS.txt")
        );
        assert!(info.has_asset());
    }

    #[test]
    fn prerelease_latest_is_available_and_compares_semantically() {
        let spec = test_spec();
        let body = release_json(
            "v0.2.0-beta.2",
            "",
            &[("DemoApp-0.2.0-beta.2-win-x64-shell.exe", 100)],
        );
        let info = parse_latest_release(&spec, &body, UpdateSource::GitHub).unwrap();
        assert!(info.available);
        assert_eq!(info.latest, "0.2.0-beta.2");

        let stable_spec = spec.with_version("0.2.0-beta.2");
        let body = release_json("v0.2.0", "", &[("DemoApp-0.2.0-win-x64-shell.exe", 100)]);
        let info = parse_latest_release(&stable_spec, &body, UpdateSource::GitHub).unwrap();
        assert!(info.available);
    }

    #[test]
    fn same_or_older_version_not_available() {
        let spec = test_spec();
        let body = release_json("v0.1.0", "", &[("DemoApp-0.1.0-win-x64-shell.exe", 100)]);
        assert!(!parse_latest_release(&spec, &body, UpdateSource::GitHub)
            .unwrap()
            .available);
        let older = release_json("v0.0.9", "", &[("DemoApp-0.0.9-win-x64-shell.exe", 100)]);
        assert!(!parse_latest_release(&spec, &older, UpdateSource::GitHub)
            .unwrap()
            .available);
    }

    #[test]
    fn missing_asset_shows_version_without_download() {
        let spec = test_spec();
        let body = release_json("v0.2.0", "", &[("DemoApp-0.2.0-win-x64-other.exe", 200)]);
        let info = parse_latest_release(&spec, &body, UpdateSource::AtomGit).unwrap();
        assert!(info.available);
        assert!(!info.has_asset());
        assert!(info.download_url.is_none());
        assert!(info.asset_name.is_none());
    }

    #[test]
    fn invalid_release_json_is_error() {
        let spec = test_spec();
        assert!(parse_latest_release(&spec, "not json", UpdateSource::GitHub).is_err());
        assert!(parse_latest_release(&spec, "{}", UpdateSource::GitHub).is_err());
    }

    #[test]
    fn release_list_picks_highest_stable_version() {
        let spec = test_spec();
        let list = serde_json::json!([
            { "tag_name": "v0.3.0", "prerelease": true, "body": "pre", "assets": [] },
            { "tag_name": "v0.2.0", "prerelease": false, "body": "old", "assets": [] },
            {
                "tag_name": "v0.4.0",
                "prerelease": false,
                "body": "new",
                "assets": [{
                    "name": "DemoApp-0.4.0-win-x64-shell.exe",
                    "size": 123,
                    "browser_download_url": "https://example.com/DemoApp-0.4.0-win-x64-shell.exe"
                }]
            },
            { "tag_name": "v0.1.0", "prerelease": false, "body": "oldest", "assets": [] }
        ])
        .to_string();
        let picked = select_latest_release_from_list(&list).expect("应能选出最新版本");
        let info = parse_latest_release(&spec, &picked, UpdateSource::AtomGit).unwrap();
        assert_eq!(info.latest, "0.4.0");
        assert!(info.available);
        assert_eq!(info.notes, "new");
        assert_eq!(
            info.release_url,
            "https://atomgit.com/owner/demo/releases/tag/v0.4.0"
        );
        assert!(select_latest_release_from_list("[]").is_none());
        assert!(select_latest_release_from_list("not json").is_none());
    }

    #[test]
    fn parses_sha256sums() {
        let text = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  DemoApp-0.2.0-win-x64-shell.exe\n\
                    fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *DemoApp-0.2.0-win-x64-other.exe\n";
        assert_eq!(
            parse_sha256sums(text, "DemoApp-0.2.0-win-x64-shell.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_sha256sums(text, "DemoApp-0.2.0-win-x64-other.exe").as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert!(parse_sha256sums(text, "other.exe").is_none());
        assert!(parse_sha256sums("not a checksum", "x.exe").is_none());
    }
}
