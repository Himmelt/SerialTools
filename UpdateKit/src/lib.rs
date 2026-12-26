//! 通用自更新库：Release 检查、语义化版本、SHA-256 校验、下载缓存、状态机与安全替换。
//!
//! 与任何具体应用解耦：仓库、应用名、当前版本、外壳后缀、缓存目录都由 [`UpdateSpec`]
//! 注入；不做 UI、线程或应用配置存储。

mod download;
mod release;
mod replace;
mod sha256;
mod spec;
mod state;
mod version;

pub use download::{
    download_path, download_update, restore_cached_update, CachedUpdate, DownloadError,
    DownloadedUpdate,
};
pub use release::{
    check_update, parse_latest_release, parse_sha256sums, select_latest_release_from_list,
    UpdateInfo,
};
pub use replace::{apply_update_and_restart, preflight_replace, preflight_replace_current};
pub use sha256::sha256_hex;
pub use spec::{UpdateSource, UpdateSpec};
pub use state::{
    CheckRequest, DownloadRequest, UpdateErrorFrom, UpdateMachine, UpdatePhase, UpdatePrefs,
    UPDATE_STALE_MS,
};
pub use version::{parse_version, Version};
