//! 安全退出：与 UI 无关的活动会话快照、退出收口报告。
//!
//! 核心约定：
//! - [`ActiveWork`] 是「退出前需要告知用户的活动工作」的唯一判定口径；
//! - [`ExitReport`] 是「保存配置 + 刷写原始日志 + 结束录制区间」的结果汇总；
//! - 所有外壳（普通关窗、更新重启）都通过 [`Registry::active_work`] /
//!   [`Registry::prepare_exit`] 走同一套逻辑，不再各自拼装。

use serde::{Deserialize, Serialize};

/// 一个仍在连接 / 监听中的运行时会话。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveConnection {
    pub id: String,
    /// `serial` / `tcp-client` / `tcp-server` / `udp`
    pub kind: String,
    /// 展示用标签，如 `COM3 @ 115200`
    pub label: String,
    /// TCP 服务端：已监听但尚无客户端接入
    pub waiting: bool,
}

/// 一个仍持有录制库（录制中或录制已暂停但未停止）的会话。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRecording {
    pub session: String,
    pub path: String,
    /// 用户主动暂停了录制（区间已收口，但录制任务尚未停止）
    pub paused: bool,
}

/// 退出 / 更新重启前需要确认的活动工作摘要。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveWork {
    pub connections: Vec<ActiveConnection>,
    pub recordings: Vec<ActiveRecording>,
}

impl ActiveWork {
    /// 没有任何活动连接与录制任务。
    pub fn is_empty(&self) -> bool {
        self.connections.is_empty() && self.recordings.is_empty()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn recording_count(&self) -> usize {
        self.recordings.len()
    }

    /// 活动项总数（连接 + 录制任务）。
    pub fn total(&self) -> usize {
        self.connections.len() + self.recordings.len()
    }
}

/// 底层原始日志仓库的退出收口结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawExitReport {
    /// 已处理的自动日志会话数（尝试刷盘，不论该会话是否有待刷数据）。
    pub flushed_sessions: usize,
    /// 本次收口的进行中录制区间数（已暂停的录制不会再计）。
    pub ended_recordings: usize,
    /// 各步骤的错误（尽力而为：某一步失败不影响其它步骤）。
    pub errors: Vec<String>,
}

/// 安全退出收口报告。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExitReport {
    /// 本次调用是否把配置写入了磁盘。
    pub config_saved: bool,
    /// 已处理的自动日志会话数。
    pub flushed_sessions: usize,
    /// 本次结束的录制区间数（重复调用不会重复计数）。
    pub ended_recordings: usize,
    /// 收口过程中的错误；为空表示全部成功。
    pub errors: Vec<String>,
}

impl ExitReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_work_counts_and_serializes_camel_case() {
        let empty = ActiveWork::default();
        assert!(empty.is_empty());
        assert_eq!(empty.total(), 0);

        let work = ActiveWork {
            connections: vec![ActiveConnection {
                id: "s1".into(),
                kind: "serial".into(),
                label: "COM3 @ 115200".into(),
                waiting: false,
            }],
            recordings: vec![ActiveRecording {
                session: "s1".into(),
                path: "C:/records/r.db".into(),
                paused: true,
            }],
        };
        assert!(!work.is_empty());
        assert_eq!(work.connection_count(), 1);
        assert_eq!(work.recording_count(), 1);
        assert_eq!(work.total(), 2);
        let json = serde_json::to_string(&work).unwrap();
        assert!(json.contains("\"connections\""));
        assert!(json.contains("\"recordings\""));
        assert!(json.contains("\"paused\":true"));
    }

    #[test]
    fn exit_report_ok_depends_on_errors() {
        let mut report = ExitReport::default();
        assert!(report.ok());
        report.config_saved = true;
        report.flushed_sessions = 2;
        assert!(report.ok());
        report.errors.push("保存配置失败：disk full".into());
        assert!(!report.ok());
    }

    #[test]
    fn exit_report_serializes_camel_case() {
        let report = ExitReport {
            config_saved: true,
            flushed_sessions: 3,
            ended_recordings: 1,
            errors: vec![],
        };
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"configSaved\":true"));
        assert!(json.contains("\"flushedSessions\":3"));
        assert!(json.contains("\"endedRecordings\":1"));
    }
}

#[cfg(test)]
mod registry_exit_tests {
    use crate::rawlog::{RawRecord, RecordKind};
    use crate::types::{AppConfig, Settings};
    use crate::Registry;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "serialtools-lifecycle-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn setup(tag: &str) -> (PathBuf, Registry, AppConfig) {
        let root = temp_root(tag);
        let registry = Registry::with_config_path(root.join("serialtools.json"));
        let mut cfg = AppConfig::default();
        cfg.settings = Settings::default();
        cfg.settings.log_dir = root.join("logs").to_string_lossy().into_owned();
        cfg.settings.record_dir = root.join("records").to_string_lossy().into_owned();
        registry.save_config(&cfg).unwrap();
        (root, registry, cfg)
    }

    fn scalar_i64(path: &Path, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn prepare_exit_saves_config_flushes_logs_and_ends_recording() {
        let (root, registry, cfg) = setup("full");
        registry
            .raw_open_auto("s1", "会话 1", "2026-12-25 10-00-00-000", 1_000)
            .unwrap();
        let rec_path = registry
            .raw_record_start("s1", "会话 1", "2026-12-25 10-00-00-000", None, 1_100)
            .unwrap();
        registry
            .raw_append(
                "s1",
                &[
                    RawRecord::new(1_200, RecordKind::Rx, b"hello".to_vec()),
                    RawRecord::new(1_250, RecordKind::Tx, b"world".to_vec()),
                ],
            )
            .unwrap();

        // 退出前：有一个未暂停的录制任务
        let before = registry.active_work();
        assert!(before.connections.is_empty());
        assert_eq!(before.recordings.len(), 1);
        assert_eq!(before.recordings[0].session, "s1");
        assert!(!before.recordings[0].paused);
        assert_eq!(
            std::fs::canonicalize(&before.recordings[0].path).unwrap(),
            std::fs::canonicalize(&rec_path).unwrap()
        );

        // 退出收口：带最新配置快照
        let mut next = cfg.clone();
        next.settings.log_max_lines = 4321;
        let report = registry.prepare_exit(Some(&next), 2_000);
        assert!(report.ok(), "errors: {:?}", report.errors);
        assert!(report.config_saved);
        assert_eq!(report.flushed_sessions, 1);
        assert_eq!(report.ended_recordings, 1);

        // 配置已落盘为最新快照
        let text = std::fs::read_to_string(root.join("serialtools.json")).unwrap();
        let saved: AppConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(saved.settings.log_max_lines, 4321);

        // 原始日志缓冲已刷入 SQLite（不再等后台刷新线程）
        let auto_path = registry.log_path("s1").unwrap();
        assert_eq!(scalar_i64(Path::new(&auto_path), "SELECT COUNT(*) FROM frames"), 2);

        // 录制区间已收口：唯一区间带结束时间 2000
        let intervals = scalar_i64(Path::new(&rec_path), "SELECT COUNT(*) FROM intervals");
        let ended = scalar_i64(
            Path::new(&rec_path),
            "SELECT COUNT(*) FROM intervals WHERE end_ms = 2000",
        );
        assert_eq!(intervals, 1);
        assert_eq!(ended, 1);

        // 录制任务仍在 map 中（进程马上退出），但已标记暂停
        let after = registry.active_work();
        assert_eq!(after.recordings.len(), 1);
        assert!(after.recordings[0].paused);

        // 幂等：再次收口不会重复写区间，配置缓存可直接落盘
        let again = registry.prepare_exit(None, 3_000);
        assert!(again.ok(), "errors: {:?}", again.errors);
        assert!(again.config_saved);
        assert_eq!(again.ended_recordings, 0);
        assert_eq!(
            scalar_i64(Path::new(&rec_path), "SELECT COUNT(*) FROM intervals"),
            1
        );
        assert_eq!(
            scalar_i64(
                Path::new(&rec_path),
                "SELECT COUNT(*) FROM intervals WHERE end_ms = 2000"
            ),
            1
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_exit_isolates_config_failure_from_data_flush() {
        let (root, registry, cfg) = setup("cfgfail");
        registry
            .raw_open_auto("s1", "会话 1", "2026-12-25 10-00-00-000", 1_000)
            .unwrap();
        registry
            .raw_record_start("s1", "会话 1", "2026-12-25 10-00-00-000", None, 1_100)
            .unwrap();
        registry
            .raw_append("s1", &[RawRecord::new(1_200, RecordKind::Rx, b"x".to_vec())])
            .unwrap();

        // 让配置无法写入：把目标路径换成目录（模拟磁盘/权限错误）
        let config_path = root.join("serialtools.json");
        std::fs::remove_file(&config_path).unwrap();
        std::fs::create_dir(&config_path).unwrap();

        let report = registry.prepare_exit(Some(&cfg), 2_000);
        assert!(!report.ok());
        assert!(!report.config_saved);
        assert!(report
            .errors
            .iter()
            .any(|e| e.contains("保存配置失败")));
        // 配置失败不影响日志与录制收口
        assert_eq!(report.flushed_sessions, 1);
        assert_eq!(report.ended_recordings, 1);
        let auto_path = registry.log_path("s1").unwrap();
        assert_eq!(scalar_i64(Path::new(&auto_path), "SELECT COUNT(*) FROM frames"), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn active_work_tracks_recordings_and_paused_state() {
        let (root, registry, _cfg) = setup("active");
        assert!(registry.active_work().is_empty());

        registry
            .raw_open_auto("s2", "会话 2", "2026-12-25 10-00-00-000", 1_000)
            .unwrap();
        registry
            .raw_record_start("s2", "会话 2", "2026-12-25 10-00-00-000", None, 1_100)
            .unwrap();
        let work = registry.active_work();
        assert_eq!(work.recording_count(), 1);
        assert_eq!(work.total(), 1);
        assert!(!work.recordings[0].paused);

        assert!(registry.raw_record_pause("s2", 1_500).unwrap());
        let paused = registry.active_work();
        assert!(paused.recordings[0].paused);

        let db = registry.raw_record_stop("s2", 1_600).unwrap().unwrap();
        drop(db);
        assert!(registry.active_work().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
