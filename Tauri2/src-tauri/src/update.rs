//! 在线更新命令：Tauri 侧只做 IPC 桥与线程调度。
//!
//! 全部业务规则在 `serialtools_core::update`（通用库 `UpdateKit`）的 `UpdateMachine`
//! 与下载/校验/缓存/替换函数里；这里持有后端状态机实例、把状态快照推给前端，
//! 并按状态机返回的请求启动后台检查 / 下载。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serialtools_core::update::{
    self, CheckRequest, DownloadError, DownloadRequest, ShellVariant, UpdateErrorFrom, UpdateInfo,
    UpdateMachine, UpdatePhase, UpdatePrefs, UpdateSource,
};
use serialtools_core::{AppConfig, Registry};
use tauri::{AppHandle, Emitter, Manager, State};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 前端消费的阶段 DTO（与 `UpdateCenter.tsx` 的 `Phase` 联合类型一致）。
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PhaseDto {
    Idle,
    Checking { source: UpdateSource },
    Available { info: UpdateInfo },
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
    Latest {
        info: UpdateInfo,
    },
    Ignored {
        info: UpdateInfo,
    },
    Error {
        message: String,
        from: UpdateErrorFrom,
    },
}

impl From<&UpdatePhase> for PhaseDto {
    fn from(phase: &UpdatePhase) -> Self {
        match phase {
            UpdatePhase::Idle => Self::Idle,
            UpdatePhase::Checking { source } => Self::Checking { source: *source },
            UpdatePhase::Available(info) => Self::Available { info: info.clone() },
            UpdatePhase::Downloading {
                info,
                downloaded,
                total,
            } => Self::Downloading {
                info: info.clone(),
                downloaded: *downloaded,
                total: *total,
            },
            UpdatePhase::Verifying { info } => Self::Verifying { info: info.clone() },
            UpdatePhase::Ready {
                info,
                path,
                sha256,
            } => Self::Ready {
                info: info.clone(),
                path: path.clone(),
                sha256: sha256.clone(),
            },
            UpdatePhase::Latest(info) => Self::Latest { info: info.clone() },
            UpdatePhase::Ignored(info) => Self::Ignored { info: info.clone() },
            UpdatePhase::Error { message, from } => Self::Error {
                message: message.clone(),
                from: *from,
            },
        }
    }
}

/// 推送给前端的完整更新快照。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnapshotDto {
    pub phase: PhaseDto,
    pub prefs: UpdatePrefs,
    pub dialog_open: bool,
    pub cancelling: bool,
    /// 本次下载开始时间（Unix 毫秒）；未下载时为 `None`
    pub download_started_at: Option<u64>,
}

struct UpdateInner {
    machine: UpdateMachine,
    download_cancel: Option<(u64, Arc<AtomicBool>)>,
    download_started_at: Option<u64>,
    initialized: bool,
}

/// 后端更新管理器：持有唯一的状态机实例（Tauri 的权威更新状态）。
pub struct UpdateManager {
    inner: Mutex<UpdateInner>,
}

impl UpdateManager {
    pub fn new(prefs: UpdatePrefs) -> Self {
        Self {
            inner: Mutex::new(UpdateInner {
                machine: UpdateMachine::new(prefs),
                download_cancel: None,
                download_started_at: None,
                initialized: false,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, UpdateInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn snapshot(&self) -> UpdateSnapshotDto {
        snapshot_inner(&self.lock())
    }
}

fn snapshot_inner(inner: &UpdateInner) -> UpdateSnapshotDto {
    UpdateSnapshotDto {
        phase: PhaseDto::from(inner.machine.phase()),
        prefs: inner.machine.prefs().clone(),
        dialog_open: inner.machine.dialog_open(),
        cancelling: inner.machine.cancelling(),
        download_started_at: inner.download_started_at,
    }
}

fn emit_snapshot(app: &AppHandle, snapshot: &UpdateSnapshotDto) {
    let _ = app.emit("update-state", snapshot.clone());
}

/// 把状态机里发生变更的偏好写回应用配置。
fn persist_prefs(app: &AppHandle, manager: &Arc<UpdateManager>) {
    let prefs = manager.lock().machine.prefs().clone();
    let registry = app.state::<Arc<Registry>>();
    let mut cfg = registry.config_snapshot();
    update::apply_prefs_to_settings(&mut cfg.settings, &prefs);
    if let Err(e) = registry.save_config(&cfg) {
        eprintln!("[serialtools] 保存更新偏好失败：{e}");
    }
}

fn spawn_check(app: AppHandle, manager: Arc<UpdateManager>, req: CheckRequest) {
    tauri::async_runtime::spawn(async move {
        let result = tauri::async_runtime::spawn_blocking(move || {
            update::check_update(ShellVariant::Tauri, req.source)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let cached = if result.as_ref().is_ok_and(|i| i.available) {
            update::restore_cached_update(ShellVariant::Tauri, update::CURRENT_VERSION)
        } else {
            None
        };
        let (snapshot, dirty) = {
            let mut inner = manager.lock();
            inner.machine.on_check_finished(
                req.token,
                now_ms() as i64,
                result,
                cached,
                update::CURRENT_VERSION,
            );
            let dirty = inner.machine.take_prefs_dirty();
            (snapshot_inner(&inner), dirty)
        };
        if dirty {
            persist_prefs(&app, &manager);
        }
        emit_snapshot(&app, &snapshot);
    });
}

fn spawn_download(
    app: AppHandle,
    manager: Arc<UpdateManager>,
    req: DownloadRequest,
    cancel: Arc<AtomicBool>,
) {
    let attempt = req.attempt;
    let info = req.info;
    tauri::async_runtime::spawn(async move {
        let app_thread = app.clone();
        let manager_thread = manager.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            let mut verifying_sent = false;
            let mut progress = |downloaded: u64, total: u64| {
                let mut inner = manager_thread.lock();
                inner.machine.on_download_progress(attempt, downloaded, total);
                if !verifying_sent && total > 0 && downloaded >= total {
                    verifying_sent = true;
                    inner.machine.mark_verifying(attempt);
                }
                let snap = snapshot_inner(&inner);
                drop(inner);
                emit_snapshot(&app_thread, &snap);
            };
            update::download_update(&info, ShellVariant::Tauri, &cancel, &mut progress)
        })
        .await
        .unwrap_or_else(|e| Err(DownloadError::Failed(e.to_string())));
        let (snapshot, dirty) = {
            let mut inner = manager.lock();
            inner.machine.on_download_finished(attempt, result);
            if inner
                .download_cancel
                .as_ref()
                .is_some_and(|(a, _)| *a == attempt)
            {
                inner.download_cancel = None;
            }
            inner.download_started_at = None;
            let dirty = inner.machine.take_prefs_dirty();
            (snapshot_inner(&inner), dirty)
        };
        if dirty {
            persist_prefs(&app, &manager);
        }
        emit_snapshot(&app, &snapshot);
    });
}

/// 启动初始化：恢复缓存 → 按偏好自动检查；只会真正执行一次。
#[tauri::command]
pub fn update_init(app: AppHandle, manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (req, snapshot, dirty) = {
        let mut inner = m.lock();
        if inner.initialized {
            (None, snapshot_inner(&inner), false)
        } else {
            inner.initialized = true;
            let cached =
                update::restore_cached_update(ShellVariant::Tauri, update::CURRENT_VERSION);
            let req = inner.machine.bootstrap(cached, update::CURRENT_VERSION);
            let dirty = inner.machine.take_prefs_dirty();
            (req, snapshot_inner(&inner), dirty)
        }
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    if let Some(req) = req {
        spawn_check(app.clone(), m, req);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_snapshot(manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshotDto {
    manager.snapshot()
}

#[tauri::command]
pub fn update_open(app: AppHandle, manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (req, snapshot, dirty) = {
        let mut inner = m.lock();
        let req = inner.machine.open(now_ms() as i64);
        let dirty = inner.machine.take_prefs_dirty();
        (req, snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    if let Some(req) = req {
        spawn_check(app.clone(), m, req);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_close(app: AppHandle, manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshotDto {
    let snapshot = {
        let mut inner = manager.lock();
        let _ = inner.machine.close_dialog();
        snapshot_inner(&inner)
    };
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_check(app: AppHandle, manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (req, snapshot, dirty) = {
        let mut inner = m.lock();
        let req = inner.machine.check_now();
        let dirty = inner.machine.take_prefs_dirty();
        (req, snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    if let Some(req) = req {
        spawn_check(app.clone(), m, req);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_set_source(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
    source: UpdateSource,
) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (req, snapshot, dirty) = {
        let mut inner = m.lock();
        let req = inner.machine.set_source(source);
        let dirty = inner.machine.take_prefs_dirty();
        (req, snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    if let Some(req) = req {
        spawn_check(app.clone(), m, req);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_toggle_auto_check(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (snapshot, dirty) = {
        let mut inner = m.lock();
        inner.machine.toggle_auto_check();
        let dirty = inner.machine.take_prefs_dirty();
        (snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_start_download(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (req, cancel, snapshot) = {
        let mut inner = m.lock();
        let req = inner.machine.start_download();
        let cancel = req.as_ref().map(|r| {
            let flag = Arc::new(AtomicBool::new(false));
            inner.download_cancel = Some((r.attempt, flag.clone()));
            inner.download_started_at = Some(now_ms());
            flag
        });
        (req, cancel, snapshot_inner(&inner))
    };
    if let (Some(req), Some(cancel)) = (req, cancel) {
        spawn_download(app.clone(), m, req, cancel);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_cancel_download(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> UpdateSnapshotDto {
    let snapshot = {
        let mut inner = manager.lock();
        if inner.machine.request_cancel_download() {
            if let Some((_, flag)) = inner.download_cancel.as_ref() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        snapshot_inner(&inner)
    };
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_ignore(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (snapshot, dirty) = {
        let mut inner = m.lock();
        inner.machine.ignore_current();
        let dirty = inner.machine.take_prefs_dirty();
        (snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub fn update_restore(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> UpdateSnapshotDto {
    let m = manager.inner().clone();
    let (snapshot, dirty) = {
        let mut inner = m.lock();
        let cached = update::restore_cached_update(ShellVariant::Tauri, update::CURRENT_VERSION);
        inner
            .machine
            .restore_ignored(cached, update::CURRENT_VERSION);
        let dirty = inner.machine.take_prefs_dirty();
        (snapshot_inner(&inner), dirty)
    };
    if dirty {
        persist_prefs(&app, &m);
    }
    emit_snapshot(&app, &snapshot);
    snapshot
}

/// 更新安装：预检 → Core 统一安全退出收口（保存配置 + 刷写原始日志 + 结束录制区间）
/// → 启动极简替换助手 → 退出。任一收口 / 预检错误都会中止更新并返回前端。
#[tauri::command]
pub fn apply_update(
    app: AppHandle,
    registry: State<'_, Arc<Registry>>,
    manager: State<'_, Arc<UpdateManager>>,
    path: String,
    config: Option<AppConfig>,
) -> Result<(), String> {
    let fail = |message: String| -> Result<(), String> {
        let snapshot = {
            let mut inner = manager.lock();
            inner.machine.show_dialog();
            inner
                .machine
                .set_error(UpdateErrorFrom::Install, message.clone());
            snapshot_inner(&inner)
        };
        emit_snapshot(&app, &snapshot);
        Err(message)
    };
    if let Err(e) = update::preflight_replace(Path::new(&path)) {
        return fail(e);
    }
    let report = registry.prepare_exit(config.as_ref(), now_ms());
    if !report.ok() {
        return fail(format!(
            "保存配置或刷写数据失败，已取消更新：{}",
            report.errors.join("；")
        ));
    }
    if let Err(e) = update::apply_update_and_restart(Path::new(&path)) {
        return fail(format!("重启更新失败：{e}"));
    }
    app.exit(0);
    Ok(())
}
