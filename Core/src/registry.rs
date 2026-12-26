//! 会话与资源注册表：外壳调用的全部入口。
//!
//! 这是 core 对外壳暴露的**唯一 API 面**。签名固定，实现由各领域模块填充；
//! 外壳（GPUI / Tauri）只依赖这里的签名，不依赖内部实现。
//!
//! 与 Tauri2 版的职责划分：
//! - **core 负责**：连接管理、收发、帧组装与日志行生成、落盘与录制、历史文件、配置读写、编码、目录解析；
//! - **外壳负责**：文件对话框、窗口控制、打开文件夹、渲染与交互。
//!
//! 所有方法都是同步的；耗时的收发在 core 内部用线程处理，
//! 结果通过 [`crate::event::Notifier`] 异步回到外壳。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::codec::{encode_text_bytes, is_known_encoding};
use crate::config::{self, ConfigStore};
use crate::event::{ConnInfo, CoreEvent, Notifier, RxBatch};
use crate::lifecycle::{ActiveConnection, ActiveWork, ExitReport};
use crate::frame::FrameSource;
use crate::io::send_core;
use crate::logfile::{self, SessionLog};
use crate::net::open_net_core;
use crate::rawlog::{read_meta, RawLogStore, RawRecord, RecordingDb};
use crate::serial::{list_ports as enumerate_ports, open_serial_core};
use crate::state::{close_session, LockExt, SessionState, SharedSession};
use crate::types::{AppConfig, NetParams, RecvOptions, SerialParams};

/// 可用串口。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortItem {
    pub name: String,
    /// 可读名称，如 `USB-SERIAL CH340`
    pub desc: String,
    /// 悬停详情：VID/PID、厂商、序列号
    pub detail: String,
}

/// 历史文件（日志或录制）。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFile {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// 修改时间，毫秒时间戳
    pub modified: u64,
    /// `log` / `record`
    pub kind: String,
}

/// 默认目录。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Dirs {
    pub log_dir: String,
    pub record_dir: String,
}

/// 全局注册表：多会话的连接、日志句柄与配置。
///
/// 线程安全：内部用 `Mutex` 分片持有，外壳可以放在任意线程或 UI 状态里共享。
/// 单个会话的慢盘不会拖住其它会话。
#[derive(Default)]
pub struct Registry {
    /// 多会话：外壳每个选项卡一个 id，各自独立持有连接与接收流水线
    sessions: Mutex<HashMap<String, SharedSession>>,
    /// 每会话的落盘句柄；外层锁只用于查 / 建条目，写盘各自持有内层锁
    logs: Mutex<HashMap<String, Arc<Mutex<SessionLog>>>>,
    /// 权威配置存储（内存快照 + 原子落盘；退出收口时由 `prepare_exit` 统一刷盘）
    config: ConfigStore,
    /// 原始日志仓库（SQLite：自动日志/录制/区间水位线，全部在此串行化）
    raw: Arc<Mutex<RawLogStore>>,
}

/// 后台刷盘周期：把各会话缓冲的原始记录攒批写入 SQLite。
const RAW_FLUSH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(25);

impl Registry {
    pub fn new() -> Self {
        let reg = Self::default();
        Self::spawn_raw_flusher(&reg.raw);
        reg
    }

    /// 使用独立配置文件路径的注册表（仅单元测试，避免读写真实用户配置）。
    #[cfg(test)]
    pub(crate) fn with_config_path(path: PathBuf) -> Self {
        let reg = Self {
            config: ConfigStore::at(path),
            ..Self::default()
        };
        Self::spawn_raw_flusher(&reg.raw);
        reg
    }

    // ── 串口 ────────────────────────────────────────────────────────────

    /// 枚举可用串口，识别常见 USB 转串口芯片。
    pub fn list_ports() -> Result<Vec<PortItem>, String> {
        enumerate_ports()
    }

    /// 打开串口。`params` 里的数值字段是字符串，非法值回退到默认档位。
    ///
    /// 打开前会先断开该会话已有的连接。接收线程通过 `notifier` 投递事件。
    pub fn open_serial(
        &self,
        id: &str,
        params: &SerialParams,
        notifier: Notifier,
    ) -> Result<ConnInfo, String> {
        let session = self.session_of(id);
        open_serial_core(&session, notifier, params)
    }

    // ── 网络 ────────────────────────────────────────────────────────────

    /// 建立网络连接：TCP 客户端 / TCP 服务端 / UDP。
    ///
    /// TCP 服务端先返回「监听中」（`waiting: true`），有客户端接入后
    /// 通过 [`crate::event::CoreEvent::Opened`] 通知。
    pub fn open_net(
        &self,
        id: &str,
        params: &NetParams,
        notifier: Notifier,
    ) -> Result<ConnInfo, String> {
        let session = self.session_of(id);
        open_net_core(&session, notifier, params)
    }

    // ── 连接生命周期 ────────────────────────────────────────────────────

    /// 断开数据通道与监听线程；保留会话条目本身。
    pub fn close(&self, id: &str) {
        let Some(session) = self.existing_session(id) else {
            return;
        };
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        // 先把未成帧的残余字节收成一帧并投出去，避免主动关闭时丢数据
        let (sid, lines, raw, notifier) = {
            let mut guard = session.lock_ok();
            let s = &mut *guard;
            let mut lines = Vec::new();
            let mut raw = Vec::new();
            s.rx.flush_residue_raw(&s.recv, FrameSource::Close, &mut lines, &mut raw);
            s.rx.reset();
            (s.id.clone(), lines, raw, s.notifier.clone())
        };
        if !lines.is_empty() || !raw.is_empty() {
            if let Some(n) = notifier {
                n(CoreEvent::Rx(RxBatch {
                    session: sid,
                    lines,
                    bytes: 0,
                    raw,
                }));
            }
        }
        close_session(&session);
    }

    /// 关闭选项卡：断开连接并彻底释放该会话与它的落盘句柄。
    pub fn drop_session(&self, id: &str) {
        self.close(id);
        if let Some(session) = self.sessions.lock_ok().remove(id) {
            close_session(&session);
        }
        // 关掉该会话的落盘句柄；auto 文件保留在磁盘上，重新打开会重建
        self.logs.lock_ok().remove(id);
    }

    /// 当前连接状态；未连接时返回 `None`。
    pub fn status(&self, id: &str) -> Option<ConnInfo> {
        self.existing_session(id)
            .and_then(|s| s.lock_ok().info.clone())
    }

    /// 正在连接 / 监听中的会话数。
    pub fn open_count(&self) -> usize {
        self.sessions
            .lock_ok()
            .values()
            .filter(|s| s.lock_ok().info.is_some())
            .count()
    }

    /// 退出 / 更新重启前需要确认的活动工作：活动连接 + 未停止的录制任务。
    ///
    /// 这是两个外壳共用的唯一判定口径，不再由 UI 状态各自推导。
    pub fn active_work(&self) -> ActiveWork {
        let mut connections: Vec<ActiveConnection> = {
            let sessions = self.sessions.lock_ok();
            sessions
                .iter()
                .filter_map(|(id, session)| {
                    let guard = session.lock_ok();
                    guard.info.as_ref().map(|info| ActiveConnection {
                        id: id.clone(),
                        kind: info.kind.clone(),
                        label: info.label.clone(),
                        waiting: info.waiting,
                    })
                })
                .collect()
        };
        connections.sort_by(|a, b| a.id.cmp(&b.id));
        let recordings = self.raw.lock_ok().active_recordings();
        ActiveWork {
            connections,
            recordings,
        }
    }

    /// 发送数据。写不进去（对端不收）时最多等 5 秒，避免界面无限期挂起。
    ///
    /// TCP 服务端尚无客户端接入时返回错误。
    pub fn send(&self, id: &str, data: &[u8]) -> Result<usize, String> {
        let session = self.session_of(id);
        send_core(&session, data.to_vec())
    }

    // ── 接收配置 ────────────────────────────────────────────────────────

    /// 更新接收选项。断帧规则、编码、hex/时间戳开关在下一次收到字节时生效。
    ///
    /// 调用方应同时把已缓冲的未成帧字节按新规则重算（core 内部处理）。
    pub fn set_recv_options(&self, id: &str, opts: RecvOptions) {
        let session = self.session_of(id);
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        let (sid, lines, raw, notifier) = {
            let mut guard = session.lock_ok();
            let s = &mut *guard;
            let paused_changed = s.recv.paused != opts.paused;
            s.recv = opts;
            let mut lines = Vec::new();
            let mut raw = Vec::new();
            if paused_changed {
                // 暂停期间不显示、恢复不补发；残余字节只收进原始库
                s.rx.on_pause_changed(&s.recv, &mut lines, &mut raw);
            }
            // 规则变更：先按旧规则把残余字节收成一帧，再切到新规则
            s.rx.apply_options_raw(&s.recv, &mut lines, &mut raw);
            (s.id.clone(), lines, raw, s.notifier.clone())
        };
        if !lines.is_empty() || !raw.is_empty() {
            if let Some(n) = notifier {
                n(CoreEvent::Rx(RxBatch {
                    session: sid,
                    lines,
                    bytes: 0,
                    raw,
                }));
            }
        }
    }

    /// 暂停 / 继续显示。暂停只是停止显示，原始数据仍照常记录；恢复后不补发暂停期间的数据。
    pub fn set_paused(&self, id: &str, paused: bool) {
        let opts = {
            let session = self.session_of(id);
            let mut recv = session.lock_ok().recv.clone();
            recv.paused = paused;
            recv
        };
        self.set_recv_options(id, opts);
    }

    /// 外壳追加 TX/SYS 时同步 RX 续写关系，避免后续接收行因末尾已是本地行而被丢弃。
    pub fn note_local_line(&self, id: &str) {
        let session = self.session_of(id);
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        let mut guard = session.lock_ok();
        guard.rx.note_local_line();
    }

    /// 在同一个 RX 顺序锁内执行外壳清理。
    ///
    /// 读线程从组装批次到调用 notifier 都持有该锁；因此 `then` 完成前不会有
    /// 新的 RX 批次插入，避免「core 已清、面板收件箱尚未清」之间旧批次复活。
    pub fn clear_then<R>(&self, id: &str, then: impl FnOnce() -> R) -> R {
        let session = self.session_of(id);
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        then()
    }

    // ── 原始日志（SQLite） ──────────────────────────────────────────────

    /// 为某会话开启新的自动原始日志库（每次连接调用）：`logs/auto-{stamp}-{id}.db`。
    pub fn raw_open_auto(
        &self,
        id: &str,
        session_name: &str,
        stamp: &str,
        ts_ms: u64,
    ) -> Result<String, String> {
        let dir = self.log_dir()?;
        let path = dir.join(format!("auto-{}-{}.db", logfile::safe_stamp(stamp), id));
        let path_text = self
            .raw
            .lock_ok()
            .open_auto(id, session_name, &path, ts_ms)?;
        Ok(path_text)
    }

    /// 把原始记录追加到该会话当前的自动日志库（连接未打开时忽略）。
    pub fn raw_append(&self, id: &str, records: &[RawRecord]) -> Result<(), String> {
        self.raw.lock_ok().append(id, records)
    }

    /// 立即刷掉某会话缓冲中的原始记录（导出/打开前调用，避免漏掉最近一批）。
    pub fn raw_flush(&self, id: &str) {
        if let Err(e) = self.raw.lock_ok().flush_sid(id) {
            eprintln!("[serialtools] 原始日志刷盘失败：{e}");
        }
    }

    /// 退出 / 更新重启前的统一收口（纯逻辑，与 UI 无关）：
    ///
    /// 1. 保存配置：`config = Some(snapshot)` 时提交快照；`None` 时把权威缓存落盘
    /// 2. 刷写所有原始日志缓冲
    /// 3. 为仍在录制的会话写入结束水位线
    ///
    /// 幂等、尽力而为：任一步失败不阻止其它步骤，错误汇总在 [`ExitReport::errors`]。
    /// 外壳只需调用一次，再决定「退出」还是「替换 exe 后退出」。
    pub fn prepare_exit(&self, config: Option<&AppConfig>, ts_ms: u64) -> ExitReport {
        let mut report = ExitReport::default();
        let config_result = match config {
            Some(cfg) => self.config.replace(cfg).map(|_| true),
            None => self.config.flush(),
        };
        match config_result {
            Ok(saved) => report.config_saved = saved,
            Err(e) => report.errors.push(format!("保存配置失败：{e}")),
        }
        let raw = self.raw.lock_ok().prepare_exit(ts_ms);
        report.flushed_sessions = raw.flushed_sessions;
        report.ended_recordings = raw.ended_recordings;
        report.errors.extend(raw.errors);
        report
    }

    /// 丢弃连接失败/被取消时创建的自动日志库（关闭并删除文件）。
    pub fn raw_discard_auto(&self, id: &str, ts_ms: u64) -> Option<String> {
        self.raw.lock_ok().discard_auto(id, ts_ms)
    }

    /// 删除一个已被会话移除的自动日志库文件（含 `-wal`/`-shm`），仅限历史目录内。
    pub fn raw_remove_file(&self, path: &str) {
        let dirs = [
            self.log_dir().unwrap_or_default(),
            self.record_dir().unwrap_or_default(),
        ];
        let Ok(target) = logfile::ensure_history_file(path, &dirs) else {
            return;
        };
        for suffix in ["", "-wal", "-shm"] {
            let mut p = target.as_os_str().to_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(p));
        }
    }

    /// 连接结束：收口录制区间并关闭自动日志库（路径保留供导出/打开）。
    pub fn raw_close_auto(&self, id: &str, ts_ms: u64) {
        self.raw.lock_ok().close_auto(id, ts_ms);
    }

    /// 本地行（TX/SYS）落到原始日志：与 RX 走同一把 RX 顺序锁，保证落盘顺序与显示一致。
    pub fn log_local_raw(&self, id: &str, records: &[RawRecord]) -> Result<(), String> {
        let session = self.session_of(id);
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        {
            let mut guard = session.lock_ok();
            guard.rx.note_local_line();
        }
        self.raw.lock_ok().append(id, records)
    }

    /// 开始录制：`path` 为空时写到默认录制目录 `records/record-{stamp}-{id}.db`。
    pub fn raw_record_start(
        &self,
        id: &str,
        session_name: &str,
        stamp: &str,
        path: Option<&str>,
        ts_ms: u64,
    ) -> Result<String, String> {
        let path = match path.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => {
                let dir = self.record_dir()?;
                dir.join(format!("record-{}-{}.db", logfile::safe_stamp(stamp), id))
            }
        };
        self.raw
            .lock_ok()
            .record_start(id, session_name, &path, ts_ms)
    }

    /// 暂停录制（收口当前区间，不再双写数据）。
    pub fn raw_record_pause(&self, id: &str, ts_ms: u64) -> Result<bool, String> {
        self.raw.lock_ok().record_pause(id, ts_ms)
    }

    /// 继续录制（在当前自动库上开新区间）。
    pub fn raw_record_resume(&self, id: &str, ts_ms: u64) -> Result<bool, String> {
        self.raw.lock_ok().record_resume(id, ts_ms)
    }

    /// 停止录制：返回尚未物化的录制库句柄，由调用方后台 `materialize()`。
    pub fn raw_record_stop(&self, id: &str, ts_ms: u64) -> Result<Option<RecordingDb>, String> {
        self.raw.lock_ok().record_stop(id, ts_ms)
    }

    /// 会话关闭：关闭自动库并停止/返回录制库句柄（若有）。
    pub fn raw_drop_session(&self, id: &str, ts_ms: u64) -> Result<Option<RecordingDb>, String> {
        self.raw.lock_ok().drop_session(id, ts_ms)
    }

    /// 当前自动原始日志库路径；还没连接过时返回 `None`。
    pub fn log_path(&self, id: &str) -> Option<String> {
        self.raw.lock_ok().auto_path(id)
    }

    // ── 旧文本落盘 API（保留给历史测试/兼容，不再被外壳使用） ────────────

    /// 按时间戳重建该会话的自动记录文件，返回路径。
    pub fn log_reset(&self, id: &str, stamp: &str) -> Result<String, String> {
        let dir = self.log_dir()?;
        let path = dir.join(format!("auto-{}-{}.log", logfile::safe_stamp(stamp), id));
        let file = logfile::open_append(&path)?;
        let log = self.log_of(id);
        let mut entry = log.lock_ok();
        entry.auto = Some(file);
        entry.auto_path = Some(path.clone());
        Ok(path.to_string_lossy().into_owned())
    }

    /// 追加文本到自动记录文件。
    pub fn log_append(&self, id: &str, text: &str) -> Result<(), String> {
        let log = self.log_of(id);
        let mut entry = log.lock_ok();
        logfile::append_text(&mut entry, text)
    }

    /// 开始录制。`path` 为空时写入默认录制目录。返回实际路径。
    pub fn record_start(
        &self,
        id: &str,
        stamp: &str,
        path: Option<&str>,
    ) -> Result<String, String> {
        let path = match path.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => {
                let dir = self.record_dir()?;
                dir.join(format!("record-{}-{}.log", logfile::safe_stamp(stamp), id))
            }
        };
        let file = logfile::open_append(&path)?;
        let log = self.log_of(id);
        let mut entry = log.lock_ok();
        entry.record = Some(file);
        entry.record_path = Some(path.clone());
        Ok(path.to_string_lossy().into_owned())
    }

    /// 停止录制，返回录制文件路径；未在录制时返回 `None`。
    pub fn record_stop(&self, id: &str) -> Result<Option<String>, String> {
        let log = self.log_of(id);
        let mut entry = log.lock_ok();
        let _ = entry.record.take();
        Ok(entry
            .record_path
            .take()
            .map(|p| p.to_string_lossy().into_owned()))
    }

    /// 把录制内容复制到 `dest`，返回复制的字节数。
    pub fn record_export(&self, id: &str, dest: &str) -> Result<u64, String> {
        let src = self
            .existing_log(id)
            .and_then(|log| {
                let entry = log.lock_ok();
                entry
                    .record_path
                    .clone()
                    .or_else(|| entry.auto_path.clone())
            })
            .ok_or("该会话还没有打开过连接，暂无记录可导出")?;
        std::fs::copy(&src, dest).map_err(|e| format!("复制失败：{e}"))
    }

    /// 把自动记录文件复制到 `dest`，返回字节数（旧文本格式，保留兼容）。
    pub fn log_export(&self, id: &str, dest: &str) -> Result<u64, String> {
        let src = self
            .existing_log(id)
            .and_then(|log| log.lock_ok().auto_path.clone())
            .ok_or("该会话还没有打开过连接，暂无可导出的日志")?;
        std::fs::copy(&src, dest).map_err(|e| format!("复制失败：{e}"))
    }

    /// 把文本写到指定路径（手动导出日志）。
    pub fn save_log(&self, path: &str, content: &str) -> Result<(), String> {
        std::fs::write(path, content).map_err(|e| format!("写入 {} 失败: {}", path, e))
    }

    /// 默认的日志文件名（含时间戳）。
    pub fn default_log_path(&self, stamp: &str) -> String {
        let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
        let name = if stamp.trim().is_empty() {
            "serial-log.txt".to_string()
        } else {
            format!("serial-log-{}.txt", logfile::safe_stamp(stamp))
        };
        std::path::Path::new(&base)
            .join("Documents")
            .join(name)
            .to_string_lossy()
            .into_owned()
    }

    // ── 历史文件（只识别新的原始日志库 .db） ────────────────────────────

    /// 列出日志目录与录制目录下的原始日志库；旧 `.log/.txt` 不再识别。
    pub fn history_list(&self) -> Result<Vec<HistoryFile>, String> {
        let logs = self.log_dir()?;
        let records = self.record_dir()?;
        let mut items = scan_raw_dir(&logs);
        items.extend(scan_raw_dir(&records));
        items.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(items)
    }

    /// 删除单个历史原始日志库（连同 `-wal`/`-shm`）。
    /// 路径必须在日志 / 录制目录内；正在录制引用的源库拒绝删除。
    pub fn history_delete(&self, path: &str) -> Result<(), String> {
        let dirs = [self.log_dir()?, self.record_dir()?];
        let target = logfile::ensure_history_file(path, &dirs)?;
        let key = fs_canonical(&target);
        if self.raw.lock_ok().referenced_sources().contains(&key) {
            return Err("该日志正被录制引用，停止录制后再删除".into());
        }
        std::fs::remove_file(&target).map_err(|e| e.to_string())?;
        remove_sidecars(&target);
        Ok(())
    }

    /// 清空全部历史原始日志库，返回删除数量；旧格式文件与活动录制引用的库不动。
    pub fn history_clear(&self) -> Result<usize, String> {
        let dirs = [self.log_dir()?, self.record_dir()?];
        let referenced = self.raw.lock_ok().referenced_sources();
        let mut removed = 0usize;
        for dir in dirs {
            for item in scan_raw_dir(&dir) {
                let path = PathBuf::from(&item.path);
                let key = fs_canonical(&path);
                if referenced.contains(&key) {
                    continue;
                }
                if std::fs::remove_file(&path).is_ok() {
                    remove_sidecars(&path);
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    // ── 配置与目录 ──────────────────────────────────────────────────────

    /// 应用数据根目录：Windows 下固定 `%APPDATA%\SerialTools`。
    pub fn app_data_dir() -> Result<PathBuf, String> {
        config::app_data_dir()
    }

    /// 读取配置；文件不存在或损坏时回退到默认值。
    pub fn load_config(&self) -> AppConfig {
        self.config.load()
    }

    /// 提交配置：原子写盘并更新权威快照。格式与 Tauri2 版完全一致，两个外壳共用同一份文件。
    pub fn save_config(&self, cfg: &AppConfig) -> Result<(), String> {
        self.config.replace(cfg)
    }

    /// 当前权威配置快照（尚未加载时先读一次盘）。
    pub fn config_snapshot(&self) -> AppConfig {
        self.config.snapshot()
    }

    /// 把权威快照落盘（不接收新值）；返回是否确实写入。
    pub fn flush_config(&self) -> Result<bool, String> {
        self.config.flush()
    }

    /// 日志与录制目录：设置里留空时回退到应用数据目录下的 `logs` / `records`。
    pub fn default_dirs(&self) -> Dirs {
        let cfg = self.cached_config();
        let base = config::app_data_dir().unwrap_or_else(|_| PathBuf::from("."));
        let pick = |configured: &str, fallback: &str| {
            let configured = configured.trim();
            if configured.is_empty() {
                base.join(fallback)
            } else {
                PathBuf::from(configured)
            }
        };
        Dirs {
            log_dir: pick(&cfg.settings.log_dir, "logs")
                .to_string_lossy()
                .into_owned(),
            record_dir: pick(&cfg.settings.record_dir, "records")
                .to_string_lossy()
                .into_owned(),
        }
    }

    // ── 编码 ────────────────────────────────────────────────────────────

    /// 按指定编码把文本转成字节。`enc` 取 `UTF-8` / `GBK` / `GB18030` 等。
    pub fn encode_text(text: &str, enc: &str) -> Result<Vec<u8>, String> {
        if !is_known_encoding(enc) {
            return Err(format!("不支持的编码: {enc}"));
        }
        Ok(encode_text_bytes(enc, text))
    }

    // ── 内部辅助 ────────────────────────────────────────────────────────

    /// 启动后台刷盘线程；`RawLogStore` 随 `Registry` 一起释放后线程自动退出。
    fn spawn_raw_flusher(raw: &Arc<Mutex<RawLogStore>>) {
        let weak = Arc::downgrade(raw);
        let spawned = std::thread::Builder::new()
            .name("serialtools-raw-flush".into())
            .spawn(move || loop {
                std::thread::sleep(RAW_FLUSH_INTERVAL);
                let Some(store) = weak.upgrade() else {
                    break;
                };
                let mut guard = match store.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if let Err(e) = guard.flush_pending() {
                    eprintln!("[serialtools] 原始日志刷盘失败：{e}");
                }
            });
        if let Err(e) = spawned {
            eprintln!("[serialtools] 启动原始日志刷盘线程失败：{e}");
        }
    }

    /// 取（必要时创建）某会话的状态条目。
    fn session_of(&self, id: &str) -> SharedSession {
        let mut map = self.sessions.lock_ok();
        map.entry(id.to_string())
            .or_insert_with(|| {
                Arc::new(Mutex::new(SessionState {
                    id: id.to_string(),
                    ..SessionState::default()
                }))
            })
            .clone()
    }

    /// 只读取已存在的会话条目（不创建），用于关闭 / 查询这类不该产生副作用的操作。
    fn existing_session(&self, id: &str) -> Option<SharedSession> {
        self.sessions.lock_ok().get(id).cloned()
    }

    /// 取（必要时创建）某会话的日志条目。外层锁只持有到 clone 完成。
    fn log_of(&self, id: &str) -> Arc<Mutex<SessionLog>> {
        let mut map = self.logs.lock_ok();
        map.entry(id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(SessionLog::default())))
            .clone()
    }

    /// 只读取已存在的日志条目（不创建）。
    fn existing_log(&self, id: &str) -> Option<Arc<Mutex<SessionLog>>> {
        self.logs.lock_ok().get(id).cloned()
    }

    /// 缓存的配置；还没读过盘时先读一次。
    fn cached_config(&self) -> AppConfig {
        self.config.snapshot()
    }

    fn log_dir(&self) -> Result<PathBuf, String> {
        let dir = PathBuf::from(self.default_dirs().log_dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    fn record_dir(&self) -> Result<PathBuf, String> {
        let dir = PathBuf::from(self.default_dirs().record_dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }
}

fn fs_canonical(path: &std::path::Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn remove_sidecars(path: &std::path::Path) {
    for suffix in ["-wal", "-shm"] {
        let mut p = path.as_os_str().to_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(p));
    }
}

/// 只收新的原始日志库：`.db` 且 `meta` 可读（自动/录制）。
fn scan_raw_dir(dir: &std::path::Path) -> Vec<HistoryFile> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "db" {
            continue;
        }
        let Ok(meta) = read_meta(&path) else {
            continue;
        };
        if meta.kind != "auto" && meta.kind != "record" {
            continue;
        }
        let file_meta = entry.metadata().ok();
        out.push(HistoryFile {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            size: file_meta.as_ref().map(|m| m.len()).unwrap_or(0),
            modified: file_meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(meta.started_ms),
            kind: if meta.kind == "record" {
                "record".into()
            } else {
                "log".into()
            },
        });
    }
    out
}
