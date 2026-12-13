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
use crate::config;
use crate::event::{ConnInfo, CoreEvent, Notifier, RxBatch};
use crate::frame::FrameSource;
use crate::io::send_core;
use crate::logfile::{self, SessionLog};
use crate::net::open_net_core;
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
    /// 最近一次读到的配置（`None` 表示还没读过盘）
    config: Mutex<Option<AppConfig>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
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
        let (sid, lines, notifier) = {
            let mut guard = session.lock_ok();
            let s = &mut *guard;
            let mut lines = Vec::new();
            s.rx.flush_residue(&s.recv, FrameSource::Close, &mut lines);
            s.rx.reset();
            (s.id.clone(), lines, s.notifier.clone())
        };
        if !lines.is_empty() {
            if let Some(n) = notifier {
                n(CoreEvent::Rx(RxBatch {
                    session: sid,
                    lines,
                    bytes: 0,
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

    /// 正在连接 / 监听中的会话数，用于退出前确认。
    pub fn open_count(&self) -> usize {
        self.sessions
            .lock_ok()
            .values()
            .filter(|s| s.lock_ok().info.is_some())
            .count()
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
        let (sid, lines, notifier) = {
            let mut guard = session.lock_ok();
            let s = &mut *guard;
            let was_paused = s.recv.paused;
            let resuming = was_paused && !opts.paused;
            s.recv = opts;
            let mut lines = Vec::new();
            // 先补发更早的暂停队列，再处理本次规则变更冲出的残帧，保持接收顺序。
            if resuming {
                lines.extend(s.rx.take_pending(&s.recv));
            }
            // 规则变更：先按旧规则把残余字节收成一帧，再切到新规则
            s.rx.apply_options(&s.recv, &mut lines);
            (s.id.clone(), lines, s.notifier.clone())
        };
        if !lines.is_empty() {
            if let Some(n) = notifier {
                n(CoreEvent::Rx(RxBatch {
                    session: sid,
                    lines,
                    bytes: 0,
                }));
            }
        }
    }

    /// 暂停 / 继续显示。暂停时保留接收内容，继续时把待显示行一次性补发。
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
        let paused = guard.recv.paused;
        guard.rx.note_local_line(paused);
    }

    /// 暂停期间尚未显示的行数（同一续写行只计最后一版）。
    pub fn pending_count(&self, id: &str) -> u64 {
        let session = self.session_of(id);
        let n = session.lock_ok().rx.pending();
        n
    }

    /// 丢弃暂停期间尚未显示的行（清空日志时调用）。
    pub fn clear_pending(&self, id: &str) {
        self.clear_pending_then(id, || {});
    }

    /// 在同一个 RX 顺序锁内清空暂停队列并执行外壳清理。
    ///
    /// 读线程从组装批次到调用 notifier 都持有该锁；因此 `then` 完成前不会有
    /// 新的 RX 批次插入，避免「core 已清、面板收件箱尚未清」之间旧批次复活。
    pub fn clear_pending_then<R>(&self, id: &str, then: impl FnOnce() -> R) -> R {
        let session = self.session_of(id);
        let rx_order = session.lock_ok().rx_order.clone();
        let _rx_guard = rx_order.lock_ok();
        {
            let mut guard = session.lock_ok();
            guard.rx.clear_pending();
        }
        then()
    }

    // ── 日志落盘与录制 ──────────────────────────────────────────────────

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

    /// 当前自动记录文件路径；还没连接过（或没写过）时返回 `None`。
    pub fn log_path(&self, id: &str) -> Option<String> {
        self.existing_log(id).and_then(|log| {
            log.lock_ok()
                .auto_path
                .clone()
                .map(|path| path.to_string_lossy().into_owned())
        })
    }

    /// 把自动记录文件复制到 `dest`，返回字节数（界面「导出日志」）。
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

    // ── 历史文件 ────────────────────────────────────────────────────────

    /// 列出日志目录与录制目录下的文件。
    pub fn history_list(&self) -> Result<Vec<HistoryFile>, String> {
        let logs = self.log_dir()?;
        let records = self.record_dir()?;
        let mut items = logfile::list_dir(&logs, "log");
        items.extend(logfile::list_dir(&records, "record"));
        items.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(items)
    }

    /// 删除单个历史文件。路径必须在日志 / 录制目录内，否则拒绝。
    pub fn history_delete(&self, path: &str) -> Result<(), String> {
        let dirs = [self.log_dir()?, self.record_dir()?];
        let target = logfile::ensure_history_file(path, &dirs)?;
        std::fs::remove_file(target).map_err(|e| e.to_string())
    }

    /// 清空全部历史文件，返回删除数量。
    pub fn history_clear(&self) -> Result<usize, String> {
        let dirs = [self.log_dir()?, self.record_dir()?];
        let mut removed = 0usize;
        for dir in dirs {
            removed += logfile::clear_dir(&dir);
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
        let cfg = config::read_config();
        *self.config.lock_ok() = Some(cfg.clone());
        cfg
    }

    /// 写入配置。格式与 Tauri2 版完全一致，两个外壳共用同一份文件。
    pub fn save_config(&self, cfg: &AppConfig) -> Result<(), String> {
        config::write_config(cfg)?;
        *self.config.lock_ok() = Some(cfg.clone());
        Ok(())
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
        let mut guard = self.config.lock_ok();
        if guard.is_none() {
            *guard = Some(config::read_config());
        }
        guard.clone().unwrap_or_default()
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
