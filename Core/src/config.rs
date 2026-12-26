//! 配置读写与应用数据目录。
//!
//! 配置落盘用「写临时文件再 rename」的原子替换：直接 write 若中途崩溃 / 断电
//! 会留下半截 JSON，导致下次启动配置全部读不出。
//!
//! 路径与格式与 Tauri2 版完全一致，两个外壳共用 `%APPDATA%\SerialTools\serialtools.json`。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::state::LockExt;
use crate::types::{default_shortcuts, AppConfig};

const CONFIG_FILE: &str = "serialtools.json";
#[cfg(windows)]
const LEGACY_DIR: &str = "com.serialtools.app";

/// 应用数据根目录：Windows 下固定用 `%APPDATA%\SerialTools`，
/// 避免按 bundle identifier 生成 `org.soraworld.serialtools` 之类的目录。
pub(crate) fn app_data_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(base) = std::env::var("APPDATA") {
            if !base.trim().is_empty() {
                return Ok(PathBuf::from(base).join("SerialTools"));
            }
        }
    }
    if let Ok(base) = std::env::var("XDG_CONFIG_HOME") {
        if !base.trim().is_empty() {
            return Ok(PathBuf::from(base).join("SerialTools"));
        }
    }
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        return Ok(PathBuf::from(home).join(".config").join("SerialTools"));
    }
    Err("无法确定应用数据目录（缺少 APPDATA / HOME 环境变量）".into())
}

/// 配置文件路径。
pub(crate) fn config_path() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join(CONFIG_FILE))
}

/// 解析配置文本；任何解析失败都回退默认值（与 Tauri2 的 `unwrap_or_default` 一致）。
pub(crate) fn parse_config(text: &str) -> AppConfig {
    let Ok(mut cfg) = serde_json::from_str::<AppConfig>(text) else {
        return AppConfig::default();
    };

    // 旧配置可能只保存部分快捷键：逐项补齐默认值，显式设为空串表示未设置。
    let shortcuts = std::mem::take(&mut cfg.settings.shortcuts);
    let mut merged = default_shortcuts();
    merged.extend(shortcuts);
    cfg.settings.shortcuts = merged;

    // 旧配置只有一份 invisTag 颜色：首次升级时 LF / CR 分别继承。
    // 必须依据原始 JSON 判断“字段缺失”，不能用默认值是否相等代替。
    if let Ok(root) = serde_json::from_str::<serde_json::Value>(text) {
        let settings = root.get("settings");
        let has = |key: &str| settings.and_then(|s| s.get(key)).is_some();
        let fg = cfg.settings.invis_tag_fg.clone();
        let bg = cfg.settings.invis_tag_bg.clone();
        if !has("lfFg") {
            cfg.settings.lf_fg = fg.clone();
        }
        if !has("lfBg") {
            cfg.settings.lf_bg = bg.clone();
        }
        if !has("crFg") {
            cfg.settings.cr_fg = fg;
        }
        if !has("crBg") {
            cfg.settings.cr_bg = bg;
        }
    }
    cfg
}

/// 旧版本配置在 `%APPDATA%\com.serialtools.app`，首次启动时迁移一次。
fn migrate_legacy(path: &Path) {
    if path.exists() {
        return;
    }
    #[cfg(windows)]
    if let Ok(base) = std::env::var("APPDATA") {
        let old = PathBuf::from(base).join(LEGACY_DIR).join(CONFIG_FILE);
        if old.exists() {
            let _ = std::fs::copy(&old, path);
        }
    }
}

/// 原子写：先写临时文件再 rename。
pub(crate) fn write_atomic(path: &Path, json: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// 配置的权威存储：内存快照 + 原子落盘。
///
/// 所有外壳共用同一个 `%APPDATA%\SerialTools\serialtools.json`；`ConfigStore`
/// 负责记住最近一次加载/提交的配置，使退出收口时无需外壳再单独执行保存。
pub(crate) struct ConfigStore {
    path: Option<PathBuf>,
    cached: Mutex<Option<AppConfig>>,
}

impl Default for ConfigStore {
    fn default() -> Self {
        Self::production()
    }
}

impl ConfigStore {
    pub(crate) fn production() -> Self {
        Self {
            path: config_path().ok(),
            cached: Mutex::new(None),
        }
    }

    /// 指定路径（单元测试用，避免读写真实用户配置）。
    #[cfg(test)]
    pub(crate) fn at(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            cached: Mutex::new(None),
        }
    }

    fn path(&self) -> Result<&Path, String> {
        self.path
            .as_deref()
            .ok_or_else(|| "无法确定应用配置目录（缺少 APPDATA / HOME 环境变量）".to_string())
    }

    /// 从磁盘读取并刷新缓存；文件缺失或损坏时回退默认值。
    pub(crate) fn load(&self) -> AppConfig {
        let Ok(path) = self.path() else {
            return AppConfig::default();
        };
        migrate_legacy(path);
        let cfg = std::fs::read_to_string(path)
            .ok()
            .map(|s| parse_config(&s))
            .unwrap_or_default();
        *self.cached.lock_ok() = Some(cfg.clone());
        cfg
    }

    /// 当前权威配置快照；尚未加载时先读一次盘。
    pub(crate) fn snapshot(&self) -> AppConfig {
        let guard = self.cached.lock_ok();
        if let Some(cfg) = guard.as_ref() {
            return cfg.clone();
        }
        drop(guard);
        self.load()
    }

    /// 提交新配置：原子写盘成功后更新内存快照。
    pub(crate) fn replace(&self, cfg: &AppConfig) -> Result<(), String> {
        let path = self.path()?;
        let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        write_atomic(path, &json)?;
        *self.cached.lock_ok() = Some(cfg.clone());
        Ok(())
    }

    /// 把当前缓存的配置落盘（不接收新值）；缓存为空时返回 `Ok(false)`。
    pub(crate) fn flush(&self) -> Result<bool, String> {
        let Some(cfg) = self.cached.lock_ok().clone() else {
            return Ok(false);
        };
        let path = self.path()?;
        let json = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
        write_atomic(path, &json)?;
        Ok(true)
    }
}
