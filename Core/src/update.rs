//! SerialTools 的更新适配层。
//!
//! 通用协议（Release 检查、语义化版本、SHA-256、下载缓存、状态机、安全替换）全部在
//! 独立 crate `serialtools-update`（`UpdateKit/`）里；本模块只负责注入 SerialTools
//! 的应用参数（仓库、应用名、外壳后缀、缓存目录、版本号）并转发调用。

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub use serialtools_update::{
    CachedUpdate, CheckRequest, DownloadError, DownloadRequest, DownloadedUpdate, UpdateErrorFrom,
    UpdateInfo, UpdateMachine, UpdatePhase, UpdatePrefs, UpdateSource, UpdateSpec,
    UPDATE_STALE_MS,
};

use crate::types::Settings;

/// 项目仓库地址（标题栏 GitHub 按钮与更新信息共用）。
pub const REPO_URL: &str = "https://github.com/Himmelt/SerialTools";
/// AtomGit 镜像仓库地址。
pub const ATOMGIT_REPO_URL: &str = "https://atomgit.com/Himmelt/SerialTools";
/// 两个更新源对应的仓库 slug（`owner/repo`）。
const REPO_SLUG: &str = "Himmelt/SerialTools";
const APP_NAME: &str = "SerialTools";
/// 当前版本（Cargo 包版本）。
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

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

/// 更新缓存目录：Windows 下为 `%LOCALAPPDATA%\SerialTools\updates`。
pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    base.join(APP_NAME).join("updates")
}

/// 构造当前外壳的更新参数。
pub fn spec(variant: ShellVariant) -> UpdateSpec {
    UpdateSpec {
        app_name: APP_NAME.to_string(),
        current_version: CURRENT_VERSION.trim().trim_start_matches(['v', 'V']).to_string(),
        asset_suffix: variant.asset_suffix().to_string(),
        github_repo: REPO_SLUG.to_string(),
        atomgit_repo: REPO_SLUG.to_string(),
        cache_dir: cache_dir(),
    }
}

/// 从应用设置提取更新偏好。
pub fn prefs_from_settings(settings: &Settings) -> UpdatePrefs {
    UpdatePrefs {
        source: settings.update_source,
        auto_check: settings.auto_check_update,
        ignored_version: settings.ignored_update_version.clone(),
        last_checked_at: settings.last_update_check_at,
    }
}

/// 把更新偏好写回应用设置。
pub fn apply_prefs_to_settings(settings: &mut Settings, prefs: &UpdatePrefs) {
    settings.update_source = prefs.source;
    settings.auto_check_update = prefs.auto_check;
    settings.ignored_update_version = prefs.ignored_version.clone();
    settings.last_update_check_at = prefs.last_checked_at;
}

/// 当前更新源对应的仓库页面地址。
pub fn repo_url(source: UpdateSource) -> String {
    spec(ShellVariant::Gpui).repo_url(source)
}

/// 当前更新源对应的 Release 列表页地址。
pub fn releases_url(source: UpdateSource) -> String {
    spec(ShellVariant::Gpui).releases_url(source)
}

/// 检查当前选中更新源上的最新 Release（不做跨源自动回退）。
pub fn check_update(variant: ShellVariant, source: UpdateSource) -> Result<UpdateInfo, String> {
    serialtools_update::check_update(&spec(variant), source)
}

/// 下载并校验新版本到缓存目录。
pub fn download_update(
    info: &UpdateInfo,
    variant: ShellVariant,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DownloadedUpdate, DownloadError> {
    serialtools_update::download_update(&spec(variant), info, cancel, progress)
}

/// 启动时恢复已缓存且校验通过的更新包。
pub fn restore_cached_update(variant: ShellVariant, current: &str) -> Option<CachedUpdate> {
    serialtools_update::restore_cached_update(&spec(variant).with_version(current))
}

/// 替换前预检当前运行程序与给定新 exe（此时应用仍存活）。
pub fn preflight_replace(new_exe: &Path) -> Result<(), String> {
    serialtools_update::preflight_replace_current(new_exe)
}

/// 启动极简替换助手并立即返回；调用方随后应退出当前进程。
pub fn apply_update_and_restart(new_exe: &Path) -> Result<(), String> {
    serialtools_update::apply_update_and_restart(new_exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_spec_keeps_serialtools_conventions() {
        let tauri = spec(ShellVariant::Tauri);
        assert_eq!(
            tauri.cache_file_name("0.2.0"),
            "SerialTools-0.2.0-win-x64-tauri.exe"
        );
        assert_eq!(tauri.asset_suffix, "tauri");
        let gpui = spec(ShellVariant::Gpui);
        assert_eq!(
            gpui.cache_file_name("0.2.0"),
            "SerialTools-0.2.0-win-x64-gpui.exe"
        );
        assert_eq!(tauri.repo_url(UpdateSource::GitHub), REPO_URL);
        assert_eq!(tauri.repo_url(UpdateSource::AtomGit), ATOMGIT_REPO_URL);
        assert_eq!(tauri.current_version, CURRENT_VERSION.trim_start_matches('v'));
    }

    #[test]
    fn update_prefs_round_trip_with_settings() {
        let mut settings = Settings {
            update_source: UpdateSource::AtomGit,
            auto_check_update: false,
            ignored_update_version: "0.2.0".into(),
            last_update_check_at: 12345,
            ..Settings::default()
        };
        let prefs = prefs_from_settings(&settings);
        assert_eq!(prefs.source, UpdateSource::AtomGit);
        assert!(!prefs.auto_check);
        assert_eq!(prefs.ignored_version, "0.2.0");
        assert_eq!(prefs.last_checked_at, 12345);

        apply_prefs_to_settings(
            &mut settings,
            &UpdatePrefs {
                source: UpdateSource::GitHub,
                auto_check: true,
                ignored_version: String::new(),
                last_checked_at: 99,
            },
        );
        assert_eq!(settings.update_source, UpdateSource::GitHub);
        assert!(settings.auto_check_update);
        assert!(settings.ignored_update_version.is_empty());
        assert_eq!(settings.last_update_check_at, 99);
    }

    #[test]
    fn default_update_source_is_github() {
        assert_eq!(UpdateSource::default(), UpdateSource::GitHub);
        assert_eq!(Settings::default().update_source, UpdateSource::GitHub);
        assert_eq!(UpdateSource::ALL.len(), 2);
        assert_eq!(UpdateSource::from_id("auto"), UpdateSource::GitHub);
        assert_eq!(UpdateSource::from_id("atomgit"), UpdateSource::AtomGit);
    }
}
