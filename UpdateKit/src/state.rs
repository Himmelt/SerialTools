//! 与 UI 无关的更新状态机：阶段、偏好、检查/下载令牌与全部流转规则。
//!
//! 状态机只做纯逻辑决策，不碰网络、线程、文件或界面：
//! - 外壳把用户操作 / 异步结果转成方法调用；
//! - 状态机返回当前阶段、需要启动的检查/下载请求，以及偏好是否变更（供外壳持久化）。

use serde::{Deserialize, Serialize};

use crate::download::{CachedUpdate, DownloadError, DownloadedUpdate};
use crate::release::UpdateInfo;
use crate::spec::UpdateSource;

/// 打开更新中心时，距上次成功检查超过该时长就自动重查一次。
pub const UPDATE_STALE_MS: i64 = 6 * 60 * 60 * 1000;

/// 错误来自哪个阶段（用于界面选择标题/提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateErrorFrom {
    Check,
    Download,
    Install,
}

/// 更新流程阶段（UI 无关；外壳按它渲染）。
#[derive(Clone, Debug, PartialEq)]
pub enum UpdatePhase {
    Idle,
    Checking { source: UpdateSource },
    Available(UpdateInfo),
    Downloading {
        info: UpdateInfo,
        downloaded: u64,
        total: u64,
    },
    Verifying {
        info: UpdateInfo,
    },
    Ready {
        info: UpdateInfo,
        path: String,
        sha256: String,
    },
    Latest(UpdateInfo),
    Ignored(UpdateInfo),
    Error {
        message: String,
        from: UpdateErrorFrom,
    },
}

impl UpdatePhase {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking { .. } => "checking",
            Self::Available(_) => "available",
            Self::Downloading { .. } => "downloading",
            Self::Verifying { .. } => "verifying",
            Self::Ready { .. } => "ready",
            Self::Latest(_) => "latest",
            Self::Ignored(_) => "ignored",
            Self::Error { .. } => "error",
        }
    }

    /// 下载 / 校验 / 已就绪阶段不允许切换更新源或重复检查。
    pub fn locked(&self) -> bool {
        matches!(
            self,
            Self::Downloading { .. } | Self::Verifying { .. } | Self::Ready { .. }
        )
    }

    pub fn info(&self) -> Option<&UpdateInfo> {
        match self {
            Self::Available(info)
            | Self::Latest(info)
            | Self::Downloading { info, .. }
            | Self::Verifying { info }
            | Self::Ready { info, .. }
            | Self::Ignored(info) => Some(info),
            _ => None,
        }
    }

    pub fn is_background_download(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Verifying { .. })
    }

    /// 标题栏红点：发现可用更新 / 后台下载 / 已就绪（已跳过不算）。
    pub fn has_update_signal(&self) -> bool {
        matches!(
            self,
            Self::Available(_)
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Ready { .. }
        )
    }
}

/// 持久化的更新偏好（由外壳落到应用配置里）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePrefs {
    /// 更新源：默认 GitHub，可选 AtomGit。
    #[serde(default)]
    pub source: UpdateSource,
    /// 启动时自动检查更新。
    #[serde(default = "default_true")]
    pub auto_check: bool,
    /// 已跳过的版本号（空表示未忽略）。
    #[serde(default)]
    pub ignored_version: String,
    /// 上次成功完成检查的时间（Unix 毫秒，0 表示从未检查）。
    #[serde(default)]
    pub last_checked_at: i64,
}

fn default_true() -> bool {
    true
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            source: UpdateSource::GitHub,
            auto_check: true,
            ignored_version: String::new(),
            last_checked_at: 0,
        }
    }
}

/// 一次检查请求：外壳拿到后用 `token` 回传结果，过期结果会被状态机丢弃。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckRequest {
    pub token: u64,
    pub source: UpdateSource,
}

/// 一次下载请求：外壳拿到后用 `attempt` 领取进度 / 结果。
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadRequest {
    pub attempt: u64,
    pub info: UpdateInfo,
}

/// 更新状态机。
#[derive(Clone, Debug)]
pub struct UpdateMachine {
    prefs: UpdatePrefs,
    phase: UpdatePhase,
    dialog_open: bool,
    cancelling: bool,
    check_token: u64,
    download_attempt: u64,
    prefs_dirty: bool,
}

impl UpdateMachine {
    pub fn new(prefs: UpdatePrefs) -> Self {
        Self {
            prefs,
            phase: UpdatePhase::Idle,
            dialog_open: false,
            cancelling: false,
            check_token: 0,
            download_attempt: 0,
            prefs_dirty: false,
        }
    }

    pub fn prefs(&self) -> &UpdatePrefs {
        &self.prefs
    }

    pub fn phase(&self) -> &UpdatePhase {
        &self.phase
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog_open
    }

    pub fn cancelling(&self) -> bool {
        self.cancelling
    }

    /// 偏好是否发生过变更；读取后清零（外壳据此持久化）。
    pub fn take_prefs_dirty(&mut self) -> bool {
        std::mem::take(&mut self.prefs_dirty)
    }

    pub fn is_locked(&self) -> bool {
        self.phase.locked()
    }

    pub fn has_update_signal(&self) -> bool {
        self.phase.has_update_signal()
    }

    /// 当前已知的版本号（当前阶段的结果）。
    pub fn latest_known(&self) -> Option<String> {
        self.phase
            .info()
            .map(|i| i.latest.clone())
            .filter(|v| !v.is_empty())
    }

    /// 打开更新中心时是否需要自动重查（从未检查或上次成功检查已过期）。
    pub fn should_auto_recheck(&self, now_ms: i64) -> bool {
        match &self.phase {
            UpdatePhase::Idle => true,
            UpdatePhase::Available(_)
            | UpdatePhase::Latest(_)
            | UpdatePhase::Ignored(_)
            | UpdatePhase::Error { .. } => {
                now_ms.saturating_sub(self.prefs.last_checked_at) > UPDATE_STALE_MS
            }
            _ => false,
        }
    }

    fn start_check(&mut self, source: UpdateSource) -> CheckRequest {
        self.check_token = self.check_token.wrapping_add(1);
        self.phase = UpdatePhase::Checking { source };
        CheckRequest {
            token: self.check_token,
            source,
        }
    }

    /// 启动初始化：先尝试恢复已校验缓存；无可用缓存且开启自动检查时发起一次检查。
    ///
    /// 调用前外壳可自行用 `restore_cached_update` 读取缓存并传入；本方法只做决策。
    pub fn bootstrap(
        &mut self,
        cached: Option<CachedUpdate>,
        current_version: &str,
    ) -> Option<CheckRequest> {
        if let Some(c) = cached {
            if c.info.latest != self.prefs.ignored_version {
                let mut info = c.info;
                info.current = current_version.trim().trim_start_matches(['v', 'V']).to_string();
                self.phase = UpdatePhase::Ready {
                    info,
                    path: c.path,
                    sha256: c.sha256,
                };
                return None;
            }
        }
        if self.prefs.auto_check {
            Some(self.start_check(self.prefs.source))
        } else {
            None
        }
    }

    /// 仅打开更新中心，不自动发起检查（用于错误回显等场景）。
    pub fn show_dialog(&mut self) {
        self.dialog_open = true;
    }

    /// 打开更新中心：必要时自动发起检查（不改变已跳过版本）。
    pub fn open(&mut self, now_ms: i64) -> Option<CheckRequest> {
        self.dialog_open = true;
        if self.should_auto_recheck(now_ms) && !self.is_locked() {
            Some(self.start_check(self.prefs.source))
        } else {
            None
        }
    }

    /// 关闭更新中心；返回关闭前是否处于后台下载 / 校验（供外壳提示“后台继续”）。
    pub fn close_dialog(&mut self) -> bool {
        let background = self.phase.is_background_download();
        self.dialog_open = false;
        background
    }

    /// 手动检查 / 重试 / 重新检查：用户主动检查会清除已跳过版本，然后立即按当前源检查。
    pub fn check_now(&mut self) -> Option<CheckRequest> {
        if self.is_locked() {
            return None;
        }
        if !self.prefs.ignored_version.is_empty()
            && (self.latest_known().is_none()
                || self.latest_known().as_deref() == Some(self.prefs.ignored_version.as_str()))
        {
            self.prefs.ignored_version.clear();
            self.prefs_dirty = true;
        }
        Some(self.start_check(self.prefs.source))
    }

    /// 切换更新源：保存选择并立即按新源重新检查；锁定阶段拒绝切换。
    pub fn set_source(&mut self, source: UpdateSource) -> Option<CheckRequest> {
        if self.is_locked() || self.prefs.source == source {
            return None;
        }
        self.prefs.source = source;
        self.prefs_dirty = true;
        Some(self.start_check(source))
    }

    /// 切换「启动时自动检查」开关；返回新值。
    pub fn toggle_auto_check(&mut self) -> bool {
        self.prefs.auto_check = !self.prefs.auto_check;
        self.prefs_dirty = true;
        self.prefs.auto_check
    }

    /// 检查完成（自动 / 手动 / 切源）。`token` 不匹配时丢弃过期结果。
    ///
    /// `cached` 为调用方在同版本检查成功后尝试恢复的已校验缓存；
    /// 若版本匹配则直接进入 `Ready` 而不是 `Available`。
    pub fn on_check_finished(
        &mut self,
        token: u64,
        now_ms: i64,
        result: Result<UpdateInfo, String>,
        cached: Option<CachedUpdate>,
        current_version: &str,
    ) {
        if token != self.check_token {
            return;
        }
        self.prefs.last_checked_at = now_ms;
        self.prefs_dirty = true;
        let current = current_version.trim().trim_start_matches(['v', 'V']).to_string();
        match result {
            Ok(mut info) if info.available => {
                if self.prefs.ignored_version == info.latest {
                    self.phase = UpdatePhase::Ignored(info);
                    return;
                }
                let cached = cached.filter(|c| c.info.latest == info.latest);
                if let Some(c) = cached {
                    info.current = current;
                    self.phase = UpdatePhase::Ready {
                        info,
                        path: c.path,
                        sha256: c.sha256,
                    };
                } else {
                    self.phase = UpdatePhase::Available(info);
                }
            }
            Ok(info) => {
                self.phase = UpdatePhase::Latest(info);
            }
            Err(e) => {
                self.phase = UpdatePhase::Error {
                    message: e,
                    from: UpdateErrorFrom::Check,
                };
            }
        }
    }

    /// 开始下载当前可用更新；返回下载请求（带 attempt），不满足条件时返回 `None`。
    pub fn start_download(&mut self) -> Option<DownloadRequest> {
        let UpdatePhase::Available(info) = &self.phase else {
            return None;
        };
        if !info.has_asset() {
            return None;
        }
        let info = info.clone();
        self.download_attempt = self.download_attempt.wrapping_add(1);
        self.cancelling = false;
        let total = info.size;
        self.phase = UpdatePhase::Downloading {
            info: info.clone(),
            downloaded: 0,
            total,
        };
        Some(DownloadRequest {
            attempt: self.download_attempt,
            info,
        })
    }

    /// 下载进度；下载字节达到总量后进入「校验中」。
    pub fn on_download_progress(&mut self, attempt: u64, downloaded: u64, total: u64) {
        if attempt != self.download_attempt {
            return;
        }
        let UpdatePhase::Downloading {
            info,
            downloaded: cur_downloaded,
            total: cur_total,
        } = &mut self.phase
        else {
            return;
        };
        *cur_downloaded = downloaded;
        if total > 0 {
            *cur_total = total;
        }
        let reached_end = total > 0 && downloaded >= total;
        if reached_end {
            let info = info.clone();
            self.phase = UpdatePhase::Verifying { info };
        }
    }

    /// 进入「校验中」阶段（下载线程在收到完整字节后、开始校验前通知）。
    pub fn mark_verifying(&mut self, attempt: u64) {
        if attempt != self.download_attempt {
            return;
        }
        if let UpdatePhase::Downloading { info, .. } = &self.phase {
            let info = info.clone();
            self.phase = UpdatePhase::Verifying { info };
        }
    }

    /// 请求取消当前下载 / 校验；返回是否确实有可取消的任务。
    pub fn request_cancel_download(&mut self) -> bool {
        if self.phase.is_background_download() {
            self.cancelling = true;
            true
        } else {
            false
        }
    }

    /// 下载 / 校验结束（成功、取消或失败）；`attempt` 不匹配时丢弃。
    pub fn on_download_finished(
        &mut self,
        attempt: u64,
        result: Result<DownloadedUpdate, DownloadError>,
    ) {
        if attempt != self.download_attempt {
            return;
        }
        self.cancelling = false;
        let info = match &self.phase {
            UpdatePhase::Downloading { info, .. } | UpdatePhase::Verifying { info } => {
                Some(info.clone())
            }
            _ => None,
        };
        let Some(info) = info else {
            return;
        };
        match result {
            Ok(done) => {
                self.phase = UpdatePhase::Ready {
                    info,
                    path: done.path.to_string_lossy().into_owned(),
                    sha256: done.sha256,
                };
            }
            Err(DownloadError::Cancelled) => {
                self.phase = UpdatePhase::Available(info);
            }
            Err(DownloadError::Failed(message)) => {
                self.phase = UpdatePhase::Error {
                    message,
                    from: UpdateErrorFrom::Download,
                };
            }
        }
    }

    /// 跳过当前可用版本：持久化忽略版本并关闭更新中心。
    pub fn ignore_current(&mut self) -> bool {
        let UpdatePhase::Available(info) = &self.phase else {
            return false;
        };
        let info = info.clone();
        self.prefs.ignored_version = info.latest.clone();
        self.prefs_dirty = true;
        self.phase = UpdatePhase::Ignored(info);
        self.dialog_open = false;
        true
    }

    /// 恢复被跳过的版本提醒；若同版本缓存已就绪则直接进入 `Ready`。
    pub fn restore_ignored(
        &mut self,
        cached: Option<CachedUpdate>,
        current_version: &str,
    ) -> bool {
        let UpdatePhase::Ignored(info) = &self.phase else {
            return false;
        };
        let mut info = info.clone();
        self.prefs.ignored_version.clear();
        self.prefs_dirty = true;
        let cached = cached.filter(|c| c.info.latest == info.latest);
        if let Some(c) = cached {
            info.current = current_version.trim().trim_start_matches(['v', 'V']).to_string();
            self.phase = UpdatePhase::Ready {
                info,
                path: c.path,
                sha256: c.sha256,
            };
        } else {
            self.phase = UpdatePhase::Available(info);
        }
        true
    }

    /// 由外壳写入错误（如安装前预检 / 收口失败）。
    pub fn set_error(&mut self, from: UpdateErrorFrom, message: impl Into<String>) {
        self.phase = UpdatePhase::Error {
            message: message.into(),
            from,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(latest: &str, available: bool) -> UpdateInfo {
        UpdateInfo {
            current: "0.1.0".into(),
            latest: latest.into(),
            available,
            notes: String::new(),
            asset_name: Some(format!("DemoApp-{latest}-win-x64-shell.exe")),
            download_url: Some(format!("https://example.com/{latest}.exe")),
            size: 1024,
            release_url: String::new(),
            published_at: String::new(),
            source: UpdateSource::GitHub,
            checksum_url: None,
            sha256: None,
        }
    }

    fn cached(latest: &str) -> CachedUpdate {
        CachedUpdate {
            info: info(latest, true),
            path: format!("C:/cache/demo-{latest}.exe"),
            sha256: "abc".into(),
            cached_at: 1,
            variant: "shell".into(),
        }
    }

    #[test]
    fn bootstrap_prefers_ready_cache_over_auto_check() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        assert!(m.bootstrap(Some(cached("0.2.0")), "0.1.0").is_none());
        assert!(matches!(m.phase(), UpdatePhase::Ready { .. }));
        assert!(m.has_update_signal());

        let mut off = UpdateMachine::new(UpdatePrefs {
            auto_check: false,
            ..Default::default()
        });
        assert!(off.bootstrap(None, "0.1.0").is_none());
        assert!(matches!(off.phase(), UpdatePhase::Idle));

        let mut auto = UpdateMachine::new(UpdatePrefs::default());
        let req = auto.bootstrap(None, "0.1.0").expect("auto check");
        assert_eq!(req.source, UpdateSource::GitHub);
        assert_eq!(*auto.phase(), UpdatePhase::Checking { source: UpdateSource::GitHub });
    }

    #[test]
    fn open_auto_rechecks_only_when_idle_or_stale() {
        let now = 10_000_000_000i64;
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        assert!(m.open(now).is_some());
        assert!(m.dialog_open());
        assert!(m.open(now).is_none());

        m.on_check_finished(1, now, Ok(info("0.1.0", false)), None, "0.1.0");
        m.close_dialog();
        assert!(m.open(now + 60_000).is_none());
        assert!(matches!(m.phase(), UpdatePhase::Latest(_)));

        m.close_dialog();
        assert!(m.open(now + UPDATE_STALE_MS + 1).is_some());

        let mut ready = UpdateMachine::new(UpdatePrefs::default());
        ready.bootstrap(Some(cached("0.2.0")), "0.1.0");
        assert!(ready.open(now).is_none());
    }

    #[test]
    fn check_results_handle_ignored_cache_and_stale_tokens() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        let req = m.bootstrap(None, "0.1.0").unwrap();
        m.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");
        assert!(matches!(m.phase(), UpdatePhase::Available(_)));
        assert!(m.take_prefs_dirty());
        assert_eq!(m.prefs().last_checked_at, 100);

        // 开启新一轮检查后，上一轮的结果应被丢弃
        let newer = m.check_now().expect("new check");
        assert!(newer.token > req.token);
        m.on_check_finished(req.token, 200, Ok(info("0.9.0", true)), None, "0.1.0");
        assert!(matches!(m.phase(), UpdatePhase::Checking { .. }));
        assert_eq!(m.prefs().last_checked_at, 100);

        let mut m2 = UpdateMachine::new(UpdatePrefs::default());
        let req = m2.bootstrap(None, "0.1.0").unwrap();
        m2.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), Some(cached("0.2.0")), "0.1.0");
        assert!(matches!(m2.phase(), UpdatePhase::Ready { .. }));

        let mut m3 = UpdateMachine::new(UpdatePrefs {
            ignored_version: "0.2.0".into(),
            ..Default::default()
        });
        let req = m3.bootstrap(None, "0.1.0").unwrap();
        m3.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");
        assert!(matches!(m3.phase(), UpdatePhase::Ignored(_)));
        assert!(!m3.has_update_signal());

        let mut m4 = UpdateMachine::new(UpdatePrefs {
            ignored_version: "0.2.0".into(),
            ..Default::default()
        });
        let req = m4.bootstrap(None, "0.1.0").unwrap();
        m4.on_check_finished(req.token, 100, Ok(info("0.3.0", true)), None, "0.1.0");
        assert!(matches!(m4.phase(), UpdatePhase::Available(i) if i.latest == "0.3.0"));

        let mut m5 = UpdateMachine::new(UpdatePrefs::default());
        let req = m5.bootstrap(None, "0.1.0").unwrap();
        m5.on_check_finished(req.token, 100, Err("超时".into()), None, "0.1.0");
        assert!(matches!(m5.phase(), UpdatePhase::Error { from: UpdateErrorFrom::Check, .. }));
        assert!(!m5.has_update_signal());
    }

    #[test]
    fn source_switch_and_lock_rules() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        let req = m.bootstrap(None, "0.1.0").unwrap();
        assert_eq!(req.source, UpdateSource::GitHub);

        let req2 = m.set_source(UpdateSource::AtomGit).expect("switch triggers check");
        assert_eq!(req2.source, UpdateSource::AtomGit);
        assert_eq!(m.prefs().source, UpdateSource::AtomGit);
        assert!(m.take_prefs_dirty());
        assert!(m.set_source(UpdateSource::AtomGit).is_none());

        m.on_check_finished(req.token, 100, Ok(info("9.9.9", true)), None, "0.1.0");
        assert!(matches!(m.phase(), UpdatePhase::Checking { .. }));
        m.on_check_finished(req2.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");

        let dl = m.start_download().unwrap();
        assert!(m.set_source(UpdateSource::GitHub).is_none());
        assert!(m.check_now().is_none());
        m.on_download_finished(
            dl.attempt,
            Ok(DownloadedUpdate {
                path: "C:/cache/x.exe".into(),
                sha256: "f".repeat(64),
            }),
        );
        assert!(matches!(m.phase(), UpdatePhase::Ready { .. }));
        assert!(m.set_source(UpdateSource::GitHub).is_none());
        assert!(m.check_now().is_none());
    }

    #[test]
    fn manual_check_clears_ignored_version() {
        let mut m = UpdateMachine::new(UpdatePrefs {
            ignored_version: "0.2.0".into(),
            ..Default::default()
        });
        let req = m.bootstrap(None, "0.1.0").unwrap();
        m.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");
        assert!(matches!(m.phase(), UpdatePhase::Ignored(_)));
        assert!(m.take_prefs_dirty());

        let req = m.check_now().expect("manual check");
        assert_eq!(m.prefs().ignored_version, "");
        assert!(m.take_prefs_dirty());
        m.on_check_finished(req.token, 200, Ok(info("0.2.0", true)), None, "0.1.0");
        assert!(matches!(m.phase(), UpdatePhase::Available(_)));
    }

    #[test]
    fn download_lifecycle_progress_verify_ready_cancel_error() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        let req = m.bootstrap(None, "0.1.0").unwrap();
        m.on_check_finished(req.token, 100, Ok(info("0.3.0", true)), None, "0.1.0");
        let dl = m.start_download().unwrap();
        assert_eq!(dl.info.latest, "0.3.0");
        assert!(matches!(m.phase(), UpdatePhase::Downloading { .. }));
        assert!(m.has_update_signal());

        m.on_download_progress(dl.attempt + 1, 50, 100);
        assert!(matches!(m.phase(), UpdatePhase::Downloading { downloaded: 0, .. }));
        m.on_download_progress(dl.attempt, 50, 100);
        assert!(matches!(m.phase(), UpdatePhase::Downloading { downloaded: 50, .. }));
        m.on_download_progress(dl.attempt, 100, 100);
        assert!(matches!(m.phase(), UpdatePhase::Verifying { .. }));

        assert!(m.request_cancel_download());
        assert!(m.cancelling());
        m.on_download_finished(dl.attempt, Err(DownloadError::Cancelled));
        assert!(!m.cancelling());
        assert!(matches!(m.phase(), UpdatePhase::Available(_)));

        let dl = m.start_download().unwrap();
        m.on_download_finished(
            dl.attempt,
            Ok(DownloadedUpdate {
                path: "C:/cache/demo.exe".into(),
                sha256: "a".repeat(64),
            }),
        );
        match m.phase() {
            UpdatePhase::Ready { path, sha256, .. } => {
                assert_eq!(path, "C:/cache/demo.exe");
                assert_eq!(sha256.as_str(), "a".repeat(64).as_str());
            }
            other => panic!("expected ready, got {other:?}"),
        }

        let mut m2 = UpdateMachine::new(UpdatePrefs::default());
        let req = m2.bootstrap(None, "0.1.0").unwrap();
        m2.on_check_finished(req.token, 100, Ok(info("0.3.0", true)), None, "0.1.0");
        let dl = m2.start_download().unwrap();
        m2.on_download_finished(dl.attempt, Err(DownloadError::Failed("SHA-256 校验失败".into())));
        assert!(matches!(
            m2.phase(),
            UpdatePhase::Error { from: UpdateErrorFrom::Download, message } if message.contains("SHA-256")
        ));
        assert!(!m2.has_update_signal());
    }

    #[test]
    fn ignore_and_restore_use_cache_when_available() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        let req = m.bootstrap(None, "0.1.0").unwrap();
        m.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");
        m.dialog_open = true;
        assert!(m.ignore_current());
        assert_eq!(m.prefs().ignored_version, "0.2.0");
        assert!(m.take_prefs_dirty());
        assert!(!m.dialog_open());
        assert!(matches!(m.phase(), UpdatePhase::Ignored(_)));

        assert!(m.restore_ignored(Some(cached("0.2.0")), "0.1.0"));
        assert_eq!(m.prefs().ignored_version, "");
        assert!(matches!(m.phase(), UpdatePhase::Ready { .. }));

        let mut m2 = UpdateMachine::new(UpdatePrefs {
            ignored_version: "0.2.0".into(),
            ..Default::default()
        });
        let req = m2.bootstrap(None, "0.1.0").unwrap();
        m2.on_check_finished(req.token, 100, Ok(info("0.2.0", true)), None, "0.1.0");
        assert!(m2.restore_ignored(None, "0.1.0"));
        assert!(matches!(m2.phase(), UpdatePhase::Available(_)));
    }

    #[test]
    fn toggle_auto_and_set_error() {
        let mut m = UpdateMachine::new(UpdatePrefs::default());
        assert!(!m.toggle_auto_check());
        assert!(m.take_prefs_dirty());
        assert!(m.toggle_auto_check());
        m.set_error(UpdateErrorFrom::Install, "保存数据失败");
        assert!(matches!(
            m.phase(),
            UpdatePhase::Error { from: UpdateErrorFrom::Install, .. }
        ));
    }
}
