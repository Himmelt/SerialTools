//! 连接与会话命令：只做参数装配，领域逻辑全部委托给 `serialtools_core::Registry`。

use std::sync::Arc;

use serialtools_core::hex;
use serialtools_core::{
    next_line_id, ConnInfo, LineDir, LogLine, NetParams, PortItem, RawRecord, RecvOptions,
    RecordKind, Registry, SendItem, SerialParams,
};
use tauri::{AppHandle, Emitter, State};

use crate::event::notifier_for;
use crate::state::{now_ms, sys_line};

#[tauri::command]
pub fn list_ports() -> Result<Vec<PortItem>, String> {
    Registry::list_ports()
}

#[tauri::command]
pub fn list_local_ips() -> Vec<String> {
    serialtools_core::local_ips()
}

#[tauri::command]
pub async fn open_serial(
    app: AppHandle,
    state: State<'_, Arc<Registry>>,
    id: String,
    cfg: SerialParams,
    recv: RecvOptions,
    session_name: String,
    stamp: String,
) -> Result<ConnInfo, String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = registry.raw_open_auto(&id, &session_name, &stamp, now_ms()) {
            eprintln!("[serialtools] 打开原始日志失败：{e}");
        }
        registry.set_recv_options(&id, recv);
        let notifier = notifier_for(&app, registry.clone(), &id);
        match registry.open_serial(&id, &cfg, notifier) {
            Ok(info) => Ok(info),
            Err(e) => {
                registry.raw_discard_auto(&id, now_ms());
                Err(e)
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_net(
    app: AppHandle,
    state: State<'_, Arc<Registry>>,
    id: String,
    cfg: NetParams,
    recv: RecvOptions,
    session_name: String,
    stamp: String,
) -> Result<ConnInfo, String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = registry.raw_open_auto(&id, &session_name, &stamp, now_ms()) {
            eprintln!("[serialtools] 打开原始日志失败：{e}");
        }
        registry.set_recv_options(&id, recv);
        let notifier = notifier_for(&app, registry.clone(), &id);
        match registry.open_net(&id, &cfg, notifier) {
            Ok(info) => Ok(info),
            Err(e) => {
                registry.raw_discard_auto(&id, now_ms());
                Err(e)
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 断开连接：收口自动日志、补一条 SYS 行并关闭原始日志库。
#[tauri::command]
pub fn close_conn(state: State<'_, Arc<Registry>>, id: String) -> LogLine {
    state.close(&id);
    let line = sys_line(state.inner(), &id, "已关闭连接".to_string());
    state.raw_close_auto(&id, now_ms());
    line
}

/// 关闭选项卡：释放连接与原始日志；未停止的录制会在后台物化并提示。
#[tauri::command]
pub fn drop_session(
    app: AppHandle,
    state: State<'_, Arc<Registry>>,
    id: String,
    was_connecting: bool,
) -> Result<(), String> {
    let auto_path = if was_connecting {
        state.log_path(&id)
    } else {
        None
    };
    state.drop_session(&id);
    match state.raw_drop_session(&id, now_ms()) {
        Ok(Some(mut rec)) => {
            let path = rec.path().to_string_lossy().into_owned();
            let app_handle = app.clone();
            std::thread::spawn(move || {
                let msg = match rec.materialize() {
                    Ok(n) => format!("录制已保存：{path}（{n} 条）"),
                    Err(e) => format!("录制保存失败：{e}"),
                };
                let _ = app_handle.emit("toast-msg", msg);
            });
        }
        Ok(None) => {}
        Err(e) => {
            let _ = app.emit("toast-msg", format!("停止录制失败：{e}"));
        }
    }
    if let Some(path) = auto_path {
        // 连接尚未建立就被关闭：自动日志库只是空壳，一并删掉
        state.raw_remove_file(&path);
    }
    Ok(())
}

#[tauri::command]
pub fn get_status(state: State<'_, Arc<Registry>>, id: String) -> Option<ConnInfo> {
    state.status(&id)
}

#[tauri::command]
pub fn set_recv_options(state: State<'_, Arc<Registry>>, id: String, opts: RecvOptions) {
    state.set_recv_options(&id, opts);
}

/// 清屏时与 RX 顺序锁对齐，避免清理前已投递的旧批次又冒出来。
#[tauri::command]
pub fn clear_session(state: State<'_, Arc<Registry>>, id: String) {
    state.clear_then(&id, || {});
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendOutcome {
    pub line: LogLine,
    pub bytes: usize,
}

/// 发送一条内容：HEX 解析 / 文本编码 / 换行转换 / 结尾字节 / TX 行落盘都在这里完成，
/// 与 GPUI 的 `send_item` 行为一致。
#[tauri::command]
pub async fn send_item(
    state: State<'_, Arc<Registry>>,
    id: String,
    item: SendItem,
    recv_encoding: String,
) -> Result<SendOutcome, String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<SendOutcome, String> {
        match registry.status(&id) {
            None => return Err("尚未建立连接".into()),
            Some(info) if info.waiting => return Err("尚未有客户端接入".into()),
            Some(_) => {}
        }
        let eol = hex::eol_text(&item.eol);
        let enc = if item.use_recv_encoding {
            recv_encoding.as_str()
        } else {
            item.encoding.as_str()
        };
        let payload = if item.hex {
            hex::parse_hex(&item.text)
        } else {
            Registry::encode_text(&hex::apply_newline(&item.text, &item.newline), enc)
        }
        .map_err(|e| format!("发送内容有误：{e}"))?;
        let mut bytes = payload.clone();
        bytes.extend_from_slice(eol.as_bytes());
        if bytes.is_empty() {
            return Err("没有可发送的内容".into());
        }
        let shown = if item.hex {
            hex::to_hex(&payload)
        } else {
            item.text.clone()
        };
        let hex_text = hex::to_hex(&payload);
        let len = bytes.len();
        registry
            .send(&id, &bytes)
            .map_err(|e| format!("发送失败：{e}"))?;
        let ts = now_ms();
        let line = LogLine {
            id: next_line_id(),
            dir: LineDir::Tx,
            ts,
            text: shown,
            hex_text,
            eol: (!item.eol.is_empty()).then(|| item.eol.clone()),
        };
        if let Err(e) = registry.log_local_raw(&id, &[RawRecord::new(ts, RecordKind::Tx, bytes)]) {
            eprintln!("[serialtools] 追加原始日志失败：{e}");
        }
        Ok(SendOutcome { line, bytes: len })
    })
    .await
    .map_err(|e| e.to_string())?
}
