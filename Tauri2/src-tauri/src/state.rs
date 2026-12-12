//! 全局状态与会话生命周期。
//!
//! 所有可变状态集中在这里：会话表、配置、每会话的落盘句柄。
//! 其它模块通过 `session_of` / `log_of` 只拿到自己那一份锁，
//! 不直接共享裸 `Mutex`，也避免一个会话的慢盘拖住其它会话。

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

/// 获取锁并忽略「中毒」：某个持锁线程 panic 后，锁会进入中毒状态，
/// 若继续用 `lock().unwrap()`，之后每次加锁都会再次 panic，导致整个应用连锁崩溃。
/// 这里统一取回内部数据继续用——串口工具的状态即使某一刻不一致，也远好过直接崩掉。
pub(crate) trait LockExt<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) type Writer = Arc<Mutex<Box<dyn Write + Send>>>;
pub(crate) type SharedSession = Arc<Mutex<Session>>;

pub(crate) const READ_TIMEOUT_MS: u64 = 50;
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Serialize)]
pub(crate) struct ConnInfo {
    pub(crate) kind: String,
    pub(crate) label: String,
    /// TCP 服务端：已监听但尚无客户端接入
    #[serde(default)]
    pub(crate) waiting: bool,
    /// 实际绑定的本地地址（端口填 0 时由系统分配，需要回显真实端口）
    #[serde(default)]
    pub(crate) local: Option<String>,
}

#[derive(Default)]
pub(crate) struct Session {
    pub(crate) writer: Option<Writer>,
    /// 当前数据通道（串口 / TCP 连接 / UDP）的读取线程停止标志
    pub(crate) stop: Option<Arc<AtomicBool>>,
    /// TCP 服务端监听线程的停止标志，与数据通道互不影响
    pub(crate) listener_stop: Option<Arc<AtomicBool>>,
    pub(crate) info: Option<ConnInfo>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(crate) struct ExtCommand {
    pub(crate) id: String,
    pub(crate) group: String,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) hex: bool,
    pub(crate) checked: bool,
    pub(crate) eol: String,
}

impl Default for ExtCommand {
    fn default() -> Self {
        ExtCommand {
            id: String::new(),
            group: "默认".into(),
            name: String::new(),
            text: String::new(),
            hex: false,
            checked: true,
            eol: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub(crate) struct AppConfig {
    pub(crate) commands: Vec<ExtCommand>,
    pub(crate) settings: serde_json::Value,
}

pub(crate) struct AppState {
    /// 多会话：前端每个选项卡一个 id，各自独立持有连接、日志与计数
    pub(crate) sessions: Mutex<HashMap<String, SharedSession>>,
    pub(crate) config: Mutex<AppConfig>,
    pub(crate) config_path: Mutex<Option<PathBuf>>,
    /// 每会话的落盘日志句柄：auto 为随连接自动记录的文件（重开串口时重建），
    /// record 为「录制」产生的独立文件。
    /// 外层锁只用于查/建条目，实际写盘各自持有内层锁，避免一个会话的慢盘拖住其他会话。
    pub(crate) logs: Mutex<HashMap<String, Arc<Mutex<SessionLog>>>>,
}

#[derive(Default)]
pub(crate) struct SessionLog {
    pub(crate) auto: Option<std::fs::File>,
    pub(crate) auto_path: Option<PathBuf>,
    pub(crate) record: Option<std::fs::File>,
    pub(crate) record_path: Option<PathBuf>,
}

pub(crate) fn session_of(state: &AppState, id: &str) -> SharedSession {
    let mut map = state.sessions.lock_ok();
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(Session::default())))
        .clone()
}

/// 取（必要时创建）某会话的日志条目。外层锁只持有到 clone 完成，
/// 写盘时只锁该会话自己的内层锁，不同会话之间互不阻塞。
pub(crate) fn log_of(state: &AppState, id: &str) -> Arc<Mutex<SessionLog>> {
    let mut map = state.logs.lock_ok();
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(SessionLog::default())))
        .clone()
}

/// 只读取已存在的日志条目（不创建），用于导出/定位这类不该产生副作用的操作。
pub(crate) fn existing_log(state: &AppState, id: &str) -> Option<Arc<Mutex<SessionLog>>> {
    state.logs.lock_ok().get(id).cloned()
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 断开该会话的数据通道与监听线程；保留会话条目本身（前端可能还要读状态）。
pub(crate) fn close_session(session: &SharedSession) {
    let mut s = session.lock_ok();
    if let Some(stop) = s.stop.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(stop) = s.listener_stop.take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    s.writer = None;
    s.info = None;
}

/// 正在连接/监听中的会话数（info 在打开后置位、close 后清空）。
pub(crate) fn open_session_count(app: &AppHandle) -> usize {
    let state = app.state::<AppState>();
    let count = state
        .sessions
        .lock_ok()
        .values()
        .filter(|s| s.lock_ok().info.is_some())
        .count();
    count
}

#[tauri::command]
pub fn close_conn(state: State<AppState>, id: String) {
    let session = session_of(&state, &id);
    close_session(&session);
}

/// 关闭选项卡：断开连接并彻底释放该会话。
#[tauri::command]
pub fn drop_session(state: State<AppState>, id: String) {
    if let Some(session) = state.sessions.lock_ok().remove(&id) {
        close_session(&session);
    }
    // 关掉该会话的落盘句柄；auto 文件保留在磁盘上，重新打开会重建
    state.logs.lock_ok().remove(&id);
}

#[tauri::command]
pub fn get_status(state: State<AppState>, id: String) -> Option<ConnInfo> {
    session_of(&state, &id).lock_ok().info.clone()
}
