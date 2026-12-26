//! 数据模型：与 `Tauri2/ui-react/src/types.ts` 一一对应。
//!
//! **配置兼容性是硬约束**：两个外壳共用 `%APPDATA%\SerialTools\serialtools.json`，
//! 因此这里的所有类型都必须
//! - 用 `camelCase` 序列化（与前端 TS 字段名一致）；
//! - 每个字段可缺省（`#[serde(default)]`），旧配置缺失字段时回退默认值；
//! - 枚举的取值字符串与 TS 侧完全一致（`tcp-client`、`delimiter`、…）。
//!
//! 改动任何字段名或枚举取值前，先确认 Tauri2 侧同步修改。

mod config;
mod frame;
mod session;
mod ui;

pub use config::*;
pub use frame::*;
pub use session::*;
pub use ui::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_uses_camel_case_keys() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        for key in [
            "sideCollapsed",
            "updateSource",
            "autoCheckUpdate",
            "ignoredUpdateVersion",
            "lastUpdateCheckAt",
            "rightCollapsed",
            "sideW",
            "leftW",
            "rightW",
            "presetRatio",
            "logDir",
            "recordDir",
            "logMaxLines",
            "logFontSize",
            "tagTxFg",
            "sendHeight",
            "activeIndex",
        ] {
            assert!(json.get(key).is_some(), "缺少 camelCase 字段 {key}");
        }
    }

    #[test]
    fn density_is_flattened_into_settings() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        // Density 通过 flatten 展开，不能嵌成子对象
        assert!(json.get("ctlH").is_some());
        assert!(json.get("density").is_none());
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.log_max_lines, 3000);
        assert_eq!(s.side_w, 196.0);
        assert_eq!(s.theme, ThemeMode::Light);
    }

    #[test]
    fn theme_mode_accepts_auto() {
        let s: Settings = serde_json::from_str(r#"{"theme":"auto"}"#).unwrap();
        assert_eq!(s.theme, ThemeMode::Auto);
        assert_eq!(serde_json::to_value(ThemeMode::Auto).unwrap(), "auto");
    }

    #[test]
    fn net_mode_uses_kebab_case() {
        let p: NetParams = serde_json::from_str(r#"{"mode":"tcp-server","port":9000}"#).unwrap();
        assert_eq!(p.mode, NetMode::TcpServer);
        assert_eq!(p.port, 9000);
    }

    #[test]
    fn session_defaults_match_tauri_session_ts() {
        let net = NetParams::default();
        assert_eq!(net.port, 502);
        assert_eq!(net.host, "127.0.0.1");
        let recv = RecvOptions::default();
        assert!(recv.frame_rules.idle.enabled);
        assert_eq!(recv.frame_rules.idle.idle_ms, 20);
        assert!(!recv.frame_rules.interval.enabled);
        assert_eq!(recv.frame_rules.interval.interval_ms, 50);
        assert!(!recv.frame_rules.custom.enabled);
        assert_eq!(recv.frame_rules.custom.include, FrameInclude::Both);
        assert_eq!(recv.encoding, "utf-8");
        let send = SendOptions::default();
        assert_eq!(send.eol, "\\r\\n");
        assert_eq!(send.loop_ms, 1000);
        assert!(!send.timer);
        assert!(send.use_recv_encoding, "默认沿用接收编码");
        assert_eq!(send.encoding, "utf-8");
        assert_eq!(send.newline, "\\n", "默认不改动发送框里的换行");
        assert!(!send.auto_reconnect, "默认不自动重连");
        assert_eq!(send.reconnect_ms, 1000);
    }

    #[test]
    fn legacy_frame_rules_migrate_to_idle_and_custom() {
        let cfg: FrameConfig = serde_json::from_str(
            r#"{
                "gap": {"kind": "gap", "enabled": true, "gapMs": 35},
                "delimiter": {"kind": "delimiter", "enabled": true, "startHex": "AA", "endHex": "", "include": "start"}
            }"#,
        )
        .unwrap();
        assert!(cfg.idle.enabled);
        assert_eq!(cfg.idle.idle_ms, 35, "gapMs 迁移为 idleMs");
        assert!(cfg.custom.enabled);
        assert_eq!(cfg.custom.start_hex, "AA");
        assert_eq!(cfg.custom.include, FrameInclude::Start);
        assert!(!cfg.interval.enabled, "间隔断帧是新规则，默认关闭");
        assert_eq!(cfg.interval.interval_ms, 50);
    }

    #[test]
    fn legacy_frame_rules_with_everything_off_use_idle_default() {
        let cfg: FrameConfig = serde_json::from_str(
            r#"{
                "gap": {"enabled": false, "gapMs": 50},
                "delimiter": {"enabled": false, "startHex": "", "endHex": "", "include": "none"}
            }"#,
        )
        .unwrap();
        assert!(cfg.idle.enabled, "旧配置没启用断帧时按新默认打开空闲断帧");
        assert_eq!(cfg.idle.idle_ms, 20);
    }

    #[test]
    fn frame_config_writes_new_keys_only() {
        let json = serde_json::to_value(FrameConfig::default()).unwrap();
        assert_eq!(json["idle"]["idleMs"], 20);
        assert_eq!(json["idle"]["enabled"], true);
        assert_eq!(json["interval"]["intervalMs"], 50);
        assert_eq!(json["interval"]["enabled"], false);
        assert_eq!(json["custom"]["enabled"], false);
        assert!(json.get("gap").is_none());
        assert!(json.get("delimiter").is_none());
    }

    #[test]
    fn restore_resets_runtime_state_and_truncates_history() {
        let mut snap = SessionSnapshot::default();
        snap.recv = Some(RecvOptions {
            paused: true,
            ..RecvOptions::default()
        });
        snap.send = Some(SendOptions {
            timer: true,
            ..SendOptions::default()
        });
        snap.history = Some(
            (0..25)
                .map(|i| HistoryItem {
                    key: format!("k{i}"),
                    ts: i,
                    ..HistoryItem::default()
                })
                .collect(),
        );
        let restored = snap.into_session("s1".into());
        assert!(!restored.recv.paused);
        assert!(!restored.send.timer);
        assert_eq!(restored.history.len(), 20);
        assert_eq!(restored.history[0].key, "k0");
        assert_eq!(restored.history[19].key, "k19");
    }

    #[test]
    fn restore_distinguishes_missing_presets_from_explicit_empty() {
        let template = vec![Preset {
            id: "template".into(),
            ..Preset::default()
        }];
        let missing = SessionSnapshot::default().into_session_with_presets("s1".into(), &template);
        assert_eq!(missing.presets.len(), 1);
        assert_eq!(missing.presets[0].id, "template");

        let explicit_empty = SessionSnapshot {
            presets: Some(Vec::new()),
            ..SessionSnapshot::default()
        }
        .into_session_with_presets("s2".into(), &template);
        assert!(explicit_empty.presets.is_empty());
    }

    #[test]
    fn session_snapshot_round_trip_resets_runtime_state() {
        let mut s = Session::default();
        s.id = "s1".into();
        s.name = "COM3".into();
        s.status = ConnStatus::Connected;
        s.rx = 42;
        let snap = SessionSnapshot::from_session(&s);
        let json = serde_json::to_string(&snap).unwrap();
        let back: SessionSnapshot = serde_json::from_str(&json).unwrap();
        let restored = back.into_session("s1".into());
        // 运行时状态必须重置
        assert_eq!(restored.status, ConnStatus::Idle);
        assert_eq!(restored.rx, 0);
        // 持久化字段必须保留
        assert_eq!(restored.name, "COM3");
    }
}
