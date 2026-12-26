//! 原始日志存储层：SQLite 落盘原始字节，导出时才按选项文本化。
//!
//! 设计要点：
//! - **只存最小原子信息**：UTC 毫秒时间戳、方向枚举（RX/TX/SYS）、原始字节 BLOB；
//!   不做解码、不拼文本、不依赖界面显示选项。
//! - **每连接一个自动日志库**（[`AutoLogDb`]），**每次录制一个录制库**（[`RecordingDb`]）。
//! - **录制不重复写数据**：录制期间只在录制库里记若干个「源库 + 序号区间」；
//!   停止时再从自动日志库按区间一次性物化，之后录制库自包含。
//! - **区间用单调写入序号 `seq` 界定**（同时保留毫秒时间戳），避免同毫秒边界歧义
//!   与系统时钟回拨问题；区间为半开区间 `(seq_from, seq_to]`。
//! - 导出（[`export_raw_db`]）在读快照上流式扫描，`Text` 模式按所选编码解码，
//!   `Hex` 模式直接 `AA 55`，不修改库内容。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use crate::codec::{decode_bytes, is_known_encoding};
use crate::lifecycle::{ActiveRecording as ActiveRecordingInfo, RawExitReport};
use crate::lines::to_hex;

/// 当前原始日志库的 schema 版本；写入 `meta.schema_version`。
pub const RAWLOG_SCHEMA_VERSION: u32 = 1;
/// SQLite 忙等待：多个连接同时打开同一日志库（写入 + 导出 / 历史页读取）时避免直接失败。
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const META_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS meta(
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
) WITHOUT ROWID;";

const FRAMES_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS frames(
    seq INTEGER PRIMARY KEY,
    ts_ms INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    data BLOB NOT NULL
);";

const INTERVALS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS intervals(
    id INTEGER PRIMARY KEY,
    source_db TEXT NOT NULL,
    seq_from INTEGER NOT NULL,
    seq_to INTEGER,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER
);";

// ── 记录类型 ────────────────────────────────────────────────────────────

/// 记录方向/类别：以整数枚举存库，不存字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RecordKind {
    Rx = 0,
    Tx = 1,
    Sys = 2,
}

impl RecordKind {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(value: i64) -> Result<Self, String> {
        match value {
            0 => Ok(Self::Rx),
            1 => Ok(Self::Tx),
            2 => Ok(Self::Sys),
            other => Err(format!("未知的记录类型枚举值: {other}")),
        }
    }

    /// 导出文本里的方向标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Rx => "RX",
            Self::Tx => "TX",
            Self::Sys => "SYS",
        }
    }
}

/// 一条原始记录：UTC 毫秒 + 枚举 + 原始字节。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawRecord {
    pub ts_ms: u64,
    pub kind: RecordKind,
    pub data: Vec<u8>,
}

impl RawRecord {
    pub fn new(ts_ms: u64, kind: RecordKind, data: impl Into<Vec<u8>>) -> Self {
        Self {
            ts_ms,
            kind,
            data: data.into(),
        }
    }

    /// SYS 行：文本按 UTF-8 字节存库。
    pub fn sys(ts_ms: u64, text: &str) -> Self {
        Self::new(ts_ms, RecordKind::Sys, text.as_bytes().to_vec())
    }
}

/// 闭区间序号范围 `[first, last]`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeqRange {
    pub first: u64,
    pub last: u64,
}

impl SeqRange {
    pub fn len(self) -> u64 {
        if self.last < self.first {
            0
        } else {
            self.last - self.first + 1
        }
    }
}

/// 库里读出的日志元信息（历史页/录制库展示用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawLogMeta {
    pub schema_version: u32,
    pub kind: String,
    pub session_id: String,
    pub session_name: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
}

// ── SQLite 基础 ─────────────────────────────────────────────────────────

fn sql_err(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn to_i64(value: u64) -> Result<i64, String> {
    i64::try_from(value).map_err(|_| format!("数值超出 SQLite 整数范围: {value}"))
}

fn to_u64(value: i64, what: &str) -> Result<u64, String> {
    u64::try_from(value).map_err(|_| format!("{what} 出现负值: {value}"))
}

/// 打开可写连接并设置 PRAGMA。`fresh` 为真时设置增量回收（必须在建表前）。
fn open_rw(path: &Path, fresh: bool, create_parent: bool) -> Result<Connection, String> {
    if create_parent {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(sql_err)?;
            }
        }
    }
    let conn = Connection::open(path).map_err(sql_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
    if fresh {
        conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")
            .map_err(sql_err)?;
    }
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")
        .map_err(sql_err)?;
    Ok(conn)
}

fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    conn.query_row("SELECT v FROM meta WHERE k = ?1", params![key], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .map_err(sql_err)
}

fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO meta(k, v) VALUES (?1, ?2)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        params![key, value],
    )
    .map_err(sql_err)?;
    Ok(())
}

/// 建 `meta` 表并写入初始元信息；已存在时校验 schema 版本。
fn init_meta(
    conn: &Connection,
    kind: &str,
    session_id: &str,
    session_name: &str,
    started_ms: u64,
) -> Result<(), String> {
    conn.execute_batch(META_SCHEMA).map_err(sql_err)?;
    if let Some(version) = meta_get(conn, "schema_version")? {
        if version != RAWLOG_SCHEMA_VERSION.to_string() {
            return Err(format!(
                "不支持的原始日志库版本: {version}（当前支持 {RAWLOG_SCHEMA_VERSION}）"
            ));
        }
        return Ok(());
    }
    meta_set(conn, "schema_version", &RAWLOG_SCHEMA_VERSION.to_string())?;
    meta_set(conn, "kind", kind)?;
    meta_set(conn, "session_id", session_id)?;
    meta_set(conn, "session_name", session_name)?;
    meta_set(conn, "started_ms", &started_ms.to_string())?;
    Ok(())
}

fn read_meta_from(conn: &Connection) -> Result<RawLogMeta, String> {
    let get = |key: &str| meta_get(conn, key);
    let version = get("schema_version")?
        .ok_or_else(|| "日志库缺少 schema_version".to_string())?
        .parse::<u32>()
        .map_err(|_| "日志库 schema_version 格式错误".to_string())?;
    if version != RAWLOG_SCHEMA_VERSION {
        return Err(format!(
            "不支持的原始日志库版本: {version}（当前支持 {RAWLOG_SCHEMA_VERSION}）"
        ));
    }
    let started = get("started_ms")?
        .ok_or_else(|| "日志库缺少 started_ms".to_string())?
        .parse::<u64>()
        .map_err(|_| "日志库 started_ms 格式错误".to_string())?;
    let ended = match get("ended_ms")? {
        Some(text) => Some(
            text.parse::<u64>()
                .map_err(|_| "日志库 ended_ms 格式错误".to_string())?,
        ),
        None => None,
    };
    Ok(RawLogMeta {
        schema_version: version,
        kind: get("kind")?.unwrap_or_default(),
        session_id: get("session_id")?.unwrap_or_default(),
        session_name: get("session_name")?.unwrap_or_default(),
        started_ms: started,
        ended_ms: ended,
    })
}

fn frame_count_from(conn: &Connection) -> Result<u64, String> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM frames", [], |row| row.get(0))
        .map_err(sql_err)?;
    to_u64(count, "frames 行数")
}

fn watermark_from(conn: &Connection) -> Result<u64, String> {
    let max: i64 = conn
        .query_row("SELECT COALESCE(MAX(seq), 0) FROM frames", [], |row| {
            row.get(0)
        })
        .map_err(sql_err)?;
    to_u64(max, "seq")
}

fn read_range_from(conn: &Connection, range: SeqRange) -> Result<Vec<(u64, RawRecord)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT seq, ts_ms, kind, data FROM frames WHERE seq >= ?1 AND seq <= ?2 ORDER BY seq",
        )
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![to_i64(range.first)?, to_i64(range.last)?], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(sql_err)?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, ts_ms, kind, data) = row.map_err(sql_err)?;
        out.push((
            to_u64(seq, "seq")?,
            RawRecord {
                ts_ms: to_u64(ts_ms, "ts_ms")?,
                kind: RecordKind::from_i64(kind)?,
                data,
            },
        ));
    }
    Ok(out)
}

// ── 自动日志库 ──────────────────────────────────────────────────────────

/// 每次连接一个的自动日志库（SQLite 文件）。
pub struct AutoLogDb {
    conn: Connection,
    path: PathBuf,
    watermark: u64,
}

impl AutoLogDb {
    /// 新建自动日志库并写入元信息；文件已存在时等价于打开并校验 schema。
    pub fn create(
        path: impl AsRef<Path>,
        session_id: &str,
        session_name: &str,
        started_ms: u64,
    ) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let fresh = !path.exists();
        let conn = open_rw(&path, fresh, true)?;
        init_meta(&conn, "auto", session_id, session_name, started_ms)?;
        conn.execute_batch(FRAMES_SCHEMA).map_err(sql_err)?;
        let watermark = watermark_from(&conn)?;
        Ok(Self {
            conn,
            path,
            watermark,
        })
    }

    /// 打开已存在的自动日志库（继续追加用）。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if !path.exists() {
            return Err(format!("自动日志库不存在: {}", path.display()));
        }
        let conn = open_rw(&path, false, false)?;
        let meta = read_meta_from(&conn)?;
        if meta.kind != "auto" {
            return Err(format!("不是自动日志库: kind={}", meta.kind));
        }
        let watermark = watermark_from(&conn)?;
        Ok(Self {
            conn,
            path,
            watermark,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 最后一条记录的序号（0 表示还没有记录）；也是下一次区间端点的水位线。
    pub fn watermark(&self) -> u64 {
        self.watermark
    }

    pub fn frame_count(&self) -> Result<u64, String> {
        frame_count_from(&self.conn)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>, String> {
        meta_get(&self.conn, key)
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<(), String> {
        meta_set(&self.conn, key, value)
    }

    /// 标记连接结束时间。
    pub fn set_ended(&mut self, ended_ms: u64) -> Result<(), String> {
        meta_set(&self.conn, "ended_ms", &ended_ms.to_string())
    }

    /// 批量追加记录（一个事务）：`seq` 从当前水位线递增分配，`data` 原样写入 BLOB。
    /// 空批次直接返回 `Ok(None)`，不产生事务。
    pub fn append_batch(&mut self, records: &[RawRecord]) -> Result<Option<SeqRange>, String> {
        if records.is_empty() {
            return Ok(None);
        }
        let first = self.watermark + 1;
        let last = self
            .watermark
            .checked_add(records.len() as u64)
            .ok_or_else(|| "seq 溢出".to_string())?;
        {
            let tx = self.conn.transaction().map_err(sql_err)?;
            {
                let mut stmt = tx
                    .prepare("INSERT INTO frames(seq, ts_ms, kind, data) VALUES (?1, ?2, ?3, ?4)")
                    .map_err(sql_err)?;
                for (offset, rec) in records.iter().enumerate() {
                    let seq = to_i64(first + offset as u64)?;
                    stmt.execute(params![
                        seq,
                        to_i64(rec.ts_ms)?,
                        rec.kind.as_i64(),
                        rec.data.as_slice()
                    ])
                    .map_err(sql_err)?;
                }
            }
            tx.commit().map_err(sql_err)?;
        }
        self.watermark = last;
        Ok(Some(SeqRange { first, last }))
    }

    /// 读取指定闭区间的记录（含 seq）。
    pub fn read_range(&self, range: SeqRange) -> Result<Vec<(u64, RawRecord)>, String> {
        read_range_from(&self.conn, range)
    }
}

// ── 录制库 ──────────────────────────────────────────────────────────────

/// 录制区间：`(seq_from, seq_to]`，对应源自动日志库中的一段记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub id: i64,
    pub source_db: String,
    pub seq_from: u64,
    pub seq_to: Option<u64>,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
}

/// 每次录制一个的录制库（SQLite 文件）。
///
/// 录制期间只维护 [`Interval`] 元数据，不复制帧；[`Self::materialize`] 在停止后
/// 按区间从源自动日志库一次性补齐 `frames` 表，使录制库自包含。
pub struct RecordingDb {
    conn: Connection,
    path: PathBuf,
}

impl RecordingDb {
    pub fn create(
        path: impl AsRef<Path>,
        session_id: &str,
        session_name: &str,
        started_ms: u64,
    ) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let fresh = !path.exists();
        let conn = open_rw(&path, fresh, true)?;
        init_meta(&conn, "record", session_id, session_name, started_ms)?;
        conn.execute_batch(INTERVALS_SCHEMA).map_err(sql_err)?;
        conn.execute_batch(FRAMES_SCHEMA).map_err(sql_err)?;
        Ok(Self { conn, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>, String> {
        meta_get(&self.conn, key)
    }

    pub fn frame_count(&self) -> Result<u64, String> {
        frame_count_from(&self.conn)
    }

    /// 按 id 升序返回全部录制区间。
    pub fn intervals(&self) -> Result<Vec<Interval>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, source_db, seq_from, seq_to, start_ms, end_ms
                 FROM intervals ORDER BY id",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, source_db, seq_from, seq_to, start_ms, end_ms) = row.map_err(sql_err)?;
            out.push(Interval {
                id,
                source_db,
                seq_from: to_u64(seq_from, "seq_from")?,
                seq_to: seq_to.map(|v| to_u64(v, "seq_to")).transpose()?,
                start_ms: to_u64(start_ms, "start_ms")?,
                end_ms: end_ms.map(|v| to_u64(v, "end_ms")).transpose()?,
            });
        }
        Ok(out)
    }

    fn open_interval_id(&self) -> Result<Option<i64>, String> {
        self.conn
            .query_row(
                "SELECT id FROM intervals WHERE seq_to IS NULL ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(sql_err)
    }

    /// 开始一段区间（录制开始 / 继续 / 连接切换后的新源库）。
    /// `watermark` 是源库此刻最后一条记录的 `seq`，区间从它的下一条开始。
    pub fn start(
        &mut self,
        source_db: impl AsRef<Path>,
        watermark: u64,
        ts_ms: u64,
    ) -> Result<i64, String> {
        if self.open_interval_id()?.is_some() {
            return Err("已有未结束的录制区间，请先暂停/停止".into());
        }
        let source = source_db.as_ref().to_string_lossy().into_owned();
        self.conn
            .execute(
                "INSERT INTO intervals(source_db, seq_from, seq_to, start_ms, end_ms)
                 VALUES (?1, ?2, NULL, ?3, NULL)",
                params![source, to_i64(watermark)?, to_i64(ts_ms)?],
            )
            .map_err(sql_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 暂停/结束当前区间：把 `seq_to`、`end_ms` 封口。没有打开的区间时返回 `Ok(false)`。
    pub fn pause(&mut self, watermark: u64, ts_ms: u64) -> Result<bool, String> {
        let Some(id) = self.open_interval_id()? else {
            return Ok(false);
        };
        let seq_from: i64 = self
            .conn
            .query_row(
                "SELECT seq_from FROM intervals WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(sql_err)?;
        let seq_from = to_u64(seq_from, "seq_from")?;
        if watermark < seq_from {
            return Err(format!(
                "水位线回退：当前 {watermark} 小于区间起点 {seq_from}"
            ));
        }
        self.conn
            .execute(
                "UPDATE intervals SET seq_to = ?1, end_ms = ?2 WHERE id = ?3",
                params![to_i64(watermark)?, to_i64(ts_ms)?, id],
            )
            .map_err(sql_err)?;
        Ok(true)
    }

    /// 继续录制：开启新一段区间。
    pub fn resume(
        &mut self,
        source_db: impl AsRef<Path>,
        watermark: u64,
        ts_ms: u64,
    ) -> Result<i64, String> {
        self.start(source_db, watermark, ts_ms)
    }

    /// 停止录制：封口当前区间并写入结束时间（之后才能 [`Self::materialize`]）。
    pub fn stop(&mut self, watermark: u64, ts_ms: u64) -> Result<(), String> {
        self.pause(watermark, ts_ms)?;
        meta_set(&self.conn, "ended_ms", &ts_ms.to_string())?;
        meta_set(&self.conn, "state", "stopped")
    }

    /// 按区间从各源库物化帧数据到本库 `frames` 表（一次性拷贝，录制期间不重复写）。
    ///
    /// 可重复调用（先清空本库 `frames` 再按区间重拷）；失败时 `materialized`
    /// 不会置为 `1`，可排查源库后重试。
    pub fn materialize(&mut self) -> Result<u64, String> {
        self.stop_if_not_stopped()?;
        let intervals = self.intervals()?;
        // 先整体校验，避免拷到一半才发现源库缺失。
        for iv in &intervals {
            if iv.seq_to.is_none() {
                return Err("仍有未结束的录制区间，请先停止录制".into());
            }
            if !Path::new(&iv.source_db).exists() {
                return Err(format!("录制引用的自动日志库不存在: {}", iv.source_db));
            }
        }
        {
            let tx = self.conn.transaction().map_err(sql_err)?;
            tx.execute("DELETE FROM frames", []).map_err(sql_err)?;
            tx.commit().map_err(sql_err)?;
        }
        meta_set(&self.conn, "materialized", "0")?;

        let mut copied = 0u64;
        let mut attached: Option<String> = None;
        for iv in &intervals {
            let Some(seq_to) = iv.seq_to else { continue };
            if seq_to <= iv.seq_from {
                continue;
            }
            if attached.as_deref() != Some(iv.source_db.as_str()) {
                if attached.is_some() {
                    self.conn
                        .execute_batch("DETACH DATABASE src")
                        .map_err(sql_err)?;
                }
                let attach = self
                    .conn
                    .execute("ATTACH DATABASE ?1 AS src", params![iv.source_db.as_str()]);
                if let Err(err) = attach {
                    // ATTACH 失败时清理可能的半挂接状态，保持一致报错。
                    let _ = self.conn.execute_batch("DETACH DATABASE src");
                    return Err(format!("挂接源日志库失败 {}: {err}", iv.source_db));
                }
                attached = Some(iv.source_db.clone());
            }
            let tx = self.conn.transaction().map_err(sql_err)?;
            let inserted = tx
                .execute(
                    "INSERT INTO frames(ts_ms, kind, data)
                     SELECT ts_ms, kind, data FROM src.frames
                     WHERE seq > ?1 AND seq <= ?2
                     ORDER BY seq",
                    params![to_i64(iv.seq_from)?, to_i64(seq_to)?],
                )
                .map_err(|e| format!("复制录制区间失败: {e}"))?;
            tx.commit().map_err(sql_err)?;
            copied += inserted as u64;
        }
        if attached.is_some() {
            self.conn
                .execute_batch("DETACH DATABASE src")
                .map_err(sql_err)?;
        }
        meta_set(&self.conn, "materialized", "1")?;
        meta_set(&self.conn, "frames_count", &copied.to_string())?;
        Ok(copied)
    }

    fn stop_if_not_stopped(&self) -> Result<(), String> {
        if self.open_interval_id()?.is_some() {
            return Err("仍有未结束的录制区间，请先停止录制".into());
        }
        if meta_get(&self.conn, "ended_ms")?.is_none() {
            return Err("录制尚未停止，请先调用 stop".into());
        }
        Ok(())
    }

    pub fn read_range(&self, range: SeqRange) -> Result<Vec<(u64, RawRecord)>, String> {
        read_range_from(&self.conn, range)
    }
}

/// 读取一个原始日志库（自动/录制均可）的元信息；只读打开，不改变文件。
pub fn read_meta(path: impl AsRef<Path>) -> Result<RawLogMeta, String> {
    let path = path.as_ref();
    if !path.exists() {
        return Err(format!("日志库不存在: {}", path.display()));
    }
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
    read_meta_from(&conn)
}

// ── 多会话原始日志仓库 ──────────────────────────────────────────────────

struct ActiveRecording {
    db: RecordingDb,
    /// true = 录制进行中（有新连接时自动开区间）；false = 用户暂停
    active: bool,
}

/// 单次自动库刷盘阈值：缓冲记录字节数达到该值时立即提交一次事务。
const RAW_FLUSH_BYTES: usize = 256 * 1024;

/// 尚未提交到 SQLite 的原始记录缓冲。
#[derive(Default)]
struct PendingBatch {
    records: Vec<RawRecord>,
    bytes: usize,
}

/// 多会话原始日志仓库：集中持有各会话的自动日志库与录制库。
///
/// 所有方法都在调用方的锁内串行执行（由 `Registry.raw` 的 Mutex 提供），
/// 因此录制区间的 `watermark` 与 RX/TX/SYS 追加严格线性化，不会出现竞态。
///
/// [`Self::append`] 只把记录放进内存缓冲，由后台刷新线程周期性调用
/// [`Self::flush_pending`] 攒批写入（一个事务）；录制/关闭等需要水位线的操作
/// 会先同步刷掉该会话的缓冲，保证 `seq` 与数据完整。
#[derive(Default)]
pub struct RawLogStore {
    auto: HashMap<String, AutoLogDb>,
    auto_paths: HashMap<String, String>,
    recordings: HashMap<String, ActiveRecording>,
    pending: HashMap<String, PendingBatch>,
}

impl RawLogStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 为某会话开启新的自动日志库（每次连接调用一次）。
    ///
    /// - 旧自动库（若有）会收口并关闭；正在录制的会话会在旧库收口后，
    ///   在新库上自动开启新区间（录制跨重连连续）。
    pub fn open_auto(
        &mut self,
        sid: &str,
        session_name: &str,
        path: &Path,
        ts_ms: u64,
    ) -> Result<String, String> {
        // 旧库关闭前先刷掉缓冲，保证旧连接的数据完整、新连接从空缓冲开始
        self.flush_sid(sid)?;
        if let Some(old) = self.auto.get(sid) {
            let old_wm = old.watermark();
            if let Some(rec) = self.recordings.get_mut(sid) {
                if rec.active {
                    rec.db.pause(old_wm, ts_ms)?;
                }
            }
        }
        if let Some(mut old) = self.auto.remove(sid) {
            let _ = old.set_ended(ts_ms);
        }
        let db = AutoLogDb::create(path, sid, session_name, ts_ms)?;
        let path_text = path.to_string_lossy().into_owned();
        self.auto_paths.insert(sid.to_string(), path_text.clone());
        self.auto.insert(sid.to_string(), db);
        if let Some(rec) = self.recordings.get_mut(sid) {
            if rec.active {
                // 新库从 seq=0 开始，区间覆盖 (0, seq_to] 即整段新连接。
                rec.db.start(path, 0, ts_ms)?;
            }
        }
        Ok(path_text)
    }

    /// 丢弃某会话的自动日志库（连接失败/连接被取消时使用）：关闭连接句柄并删除
    /// 数据库文件及 `-wal`/`-shm`。若该会话仍有录制引用，退化为普通关闭，不删除文件。
    pub fn discard_auto(&mut self, sid: &str, ts_ms: u64) -> Option<String> {
        if self.recordings.contains_key(sid) {
            self.close_auto(sid, ts_ms);
            return None;
        }
        self.pending.remove(sid);
        self.auto.remove(sid);
        let path = self.auto_paths.remove(sid)?;
        delete_db_files(Path::new(&path));
        Some(path)
    }

    /// 连接结束：收口正在录制的区间并关闭自动日志库；路径仍保留供导出/打开。
    pub fn close_auto(&mut self, sid: &str, ts_ms: u64) {
        // 关闭前把缓冲写入，录制区间的水位线必须包含最后一批数据
        let _ = self.flush_sid(sid);
        let wm = self.auto.get(sid).map(AutoLogDb::watermark);
        if let (Some(wm), Some(rec)) = (wm, self.recordings.get_mut(sid)) {
            if rec.active {
                let _ = rec.db.pause(wm, ts_ms);
            }
        }
        if let Some(mut old) = self.auto.remove(sid) {
            let _ = old.set_ended(ts_ms);
        }
    }

    /// 追加原始记录到该会话当前的自动日志库（没有打开连接时忽略，返回 `Ok(())`）。
    ///
    /// 记录先进入内存缓冲，由后台线程攒批提交；单会话缓冲达到阈值时立即刷盘。
    pub fn append(&mut self, sid: &str, records: &[RawRecord]) -> Result<(), String> {
        if records.is_empty() || !self.auto.contains_key(sid) {
            return Ok(());
        }
        let bytes: usize = records.iter().map(|r| r.data.len()).sum();
        let entry = self.pending.entry(sid.to_string()).or_default();
        entry.records.extend_from_slice(records);
        entry.bytes += bytes;
        if entry.bytes >= RAW_FLUSH_BYTES {
            self.flush_sid(sid)?;
        }
        Ok(())
    }

    /// 把某会话的缓冲记录写入 SQLite（一个事务）。失败时保留缓冲供下次重试。
    pub fn flush_sid(&mut self, sid: &str) -> Result<(), String> {
        let Some(batch) = self.pending.remove(sid) else {
            return Ok(());
        };
        if batch.records.is_empty() {
            return Ok(());
        }
        let Some(auto) = self.auto.get_mut(sid) else {
            return Ok(());
        };
        if let Err(e) = auto.append_batch(&batch.records) {
            self.pending.insert(sid.to_string(), batch);
            return Err(e);
        }
        Ok(())
    }

    /// 刷掉所有会话的缓冲（后台刷新线程周期性调用）。
    pub fn flush_pending(&mut self) -> Result<(), String> {
        let keys: Vec<String> = self.pending.keys().cloned().collect();
        let mut first_err = None;
        for sid in keys {
            if let Err(e) = self.flush_sid(&sid) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// 重启 / 退出前收口：刷掉所有缓冲，并为仍在录制的会话写入结束水位线。
    ///
    /// 不关闭句柄（进程随后退出，SQLite 会自行收口 WAL）；关键是保证已接收的数据
    /// 全部落入数据库，录制区间有明确的结束位置。
    ///
    /// 幂等：已暂停 / 已结束的录制不会再次写区间。尽力而为：单个会话失败不影响
    /// 其它会话，错误全部汇总到 [`RawExitReport::errors`]。
    pub(crate) fn prepare_exit(&mut self, ts_ms: u64) -> RawExitReport {
        let mut report = RawExitReport::default();
        let sids: Vec<String> = self.auto.keys().cloned().collect();
        for sid in &sids {
            match self.flush_sid(sid) {
                Ok(()) => report.flushed_sessions += 1,
                Err(e) => report.errors.push(format!("会话 {sid} 原始日志刷盘失败：{e}")),
            }
            let watermark = self.auto.get(sid).map(AutoLogDb::watermark);
            if let (Some(wm), Some(rec)) = (watermark, self.recordings.get_mut(sid)) {
                if rec.active {
                    match rec.db.pause(wm, ts_ms) {
                        Ok(_) => {
                            // 标记已暂停：再次调用 prepare_exit 不会重复写区间
                            rec.active = false;
                            report.ended_recordings += 1;
                        }
                        Err(e) => report.errors.push(format!("会话 {sid} 录制区间收口失败：{e}")),
                    }
                }
            }
        }
        // 没有自动库但仍有 pending 的会话（理论上很少）：统一再刷一次兜底
        if let Err(e) = self.flush_pending() {
            report.errors.push(format!("原始日志缓冲刷盘失败：{e}"));
        }
        report
    }

    /// 退出前需要告知用户的录制任务快照（含已暂停但尚未停止的录制）。
    pub(crate) fn active_recordings(&self) -> Vec<ActiveRecordingInfo> {
        let mut list: Vec<ActiveRecordingInfo> = self
            .recordings
            .iter()
            .map(|(sid, rec)| ActiveRecordingInfo {
                session: sid.clone(),
                path: rec.db.path().to_string_lossy().into_owned(),
                paused: !rec.active,
            })
            .collect();
        list.sort_by(|a, b| a.session.cmp(&b.session));
        list
    }

    /// 当前（或最近一次连接）的自动日志库路径。
    pub fn auto_path(&self, sid: &str) -> Option<String> {
        self.auto_paths.get(sid).cloned()
    }

    /// 开始录制；若当前已有自动库则立刻开第一段区间。返回录制库路径。
    pub fn record_start(
        &mut self,
        sid: &str,
        session_name: &str,
        path: &Path,
        ts_ms: u64,
    ) -> Result<String, String> {
        if self.recordings.contains_key(sid) {
            return Err("该会话已有录制在进行中".into());
        }
        self.flush_sid(sid)?;
        let db = RecordingDb::create(path, sid, session_name, ts_ms)?;
        let path_text = path.to_string_lossy().into_owned();
        let mut rec = ActiveRecording { db, active: true };
        if let Some(auto) = self.auto.get(sid) {
            rec.db.start(auto.path(), auto.watermark(), ts_ms)?;
        }
        self.recordings.insert(sid.to_string(), rec);
        Ok(path_text)
    }

    /// 暂停录制：收口当前区间，并把录制标记为「用户暂停」。
    pub fn record_pause(&mut self, sid: &str, ts_ms: u64) -> Result<bool, String> {
        let active = self
            .recordings
            .get(sid)
            .map(|rec| rec.active)
            .unwrap_or(false);
        if !active {
            return Ok(false);
        }
        let _ = self.flush_sid(sid);
        let wm = self.auto.get(sid).map(AutoLogDb::watermark);
        let Some(rec) = self.recordings.get_mut(sid) else {
            return Ok(false);
        };
        if let Some(wm) = wm {
            rec.db.pause(wm, ts_ms)?;
        }
        rec.active = false;
        Ok(true)
    }

    /// 继续录制：在新源库（当前自动库）上开启新区间。
    pub fn record_resume(&mut self, sid: &str, ts_ms: u64) -> Result<bool, String> {
        let Some(active) = self.recordings.get(sid).map(|rec| rec.active) else {
            return Ok(false);
        };
        if active {
            return Ok(false);
        }
        let _ = self.flush_sid(sid);
        let source = self
            .auto
            .get(sid)
            .map(|auto| (auto.path().to_path_buf(), auto.watermark()));
        let Some(rec) = self.recordings.get_mut(sid) else {
            return Ok(false);
        };
        rec.active = true;
        if let Some((path, wm)) = source {
            rec.db.start(&path, wm, ts_ms)?;
        }
        Ok(true)
    }

    /// 停止录制并返回录制库句柄（已收口、尚未物化；由调用方在后台执行 `materialize`）。
    pub fn record_stop(&mut self, sid: &str, ts_ms: u64) -> Result<Option<RecordingDb>, String> {
        let Some(mut rec) = self.recordings.remove(sid) else {
            return Ok(None);
        };
        let _ = self.flush_sid(sid);
        let wm = self.auto.get(sid).map(AutoLogDb::watermark).unwrap_or(0);
        rec.db.stop(wm, ts_ms)?;
        Ok(Some(rec.db))
    }

    /// 会话关闭：关闭自动库、停止并返回未物化的录制库（若有）。
    pub fn drop_session(&mut self, sid: &str, ts_ms: u64) -> Result<Option<RecordingDb>, String> {
        self.close_auto(sid, ts_ms);
        self.auto_paths.remove(sid);
        self.record_stop(sid, ts_ms)
    }

    /// 正在录制引用的所有源库路径（规范化后的字符串集合），历史清理必须跳过它们。
    pub fn referenced_sources(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for rec in self.recordings.values() {
            out.insert(normalize_path(rec.db.path()));
            if let Ok(intervals) = rec.db.intervals() {
                for iv in intervals {
                    out.insert(normalize_path(Path::new(&iv.source_db)));
                }
            }
        }
        out
    }
}

fn delete_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_os_string();
        p.push(suffix);
        let _ = fs::remove_file(PathBuf::from(p));
    }
}

fn normalize_path(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

// ── 导出（文本化） ──────────────────────────────────────────────────────

/// 导出格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    /// 按编码解码为文本；SYS 固定按 UTF-8 解码。
    Text,
    /// 原始字节转 `AA 55` 十六进制，不解码。
    Hex,
}

/// 导出选项：文本化只发生在导出时。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// 文本导出时的编码名（UTF-8 / GBK / ASCII 等）；`Hex` 模式忽略。
    pub encoding: String,
    /// 是否输出时间戳前缀（`HH:MM:SS.mmm`，按 `tz_offset_minutes` 换算）。
    pub with_ts: bool,
    /// 是否输出方向标签（RX / TX / SYS）。
    pub with_kind: bool,
    /// 是否包含 SYS 记录。
    pub include_sys: bool,
    /// 导出时使用的本地时区相对 UTC 的分钟偏移。
    pub tz_offset_minutes: i32,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Text,
            encoding: "utf-8".into(),
            with_ts: true,
            with_kind: true,
            include_sys: true,
            tz_offset_minutes: 0,
        }
    }
}

/// 导出统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportStats {
    /// 实际写出的记录数（不含被 `include_sys=false` 跳过的记录）。
    pub records: u64,
    /// 写出的字节数。
    pub bytes: u64,
}

/// 毫秒时间戳 + 时区偏移 → `HH:MM:SS.mmm`（与界面时间戳/旧落盘格式一致）。
pub fn format_ts(ms: u64, tz_offset_min: i32) -> String {
    let total = (ms as i64 + tz_offset_min as i64 * 60_000).rem_euclid(86_400_000);
    let h = total / 3_600_000;
    let m = (total / 60_000) % 60;
    let s = (total / 1_000) % 60;
    let milli = total % 1_000;
    format!("{h:02}:{m:02}:{s:02}.{milli:03}")
}

/// 把一个原始日志库（自动/录制均可）按选项流式导出为文本或 HEX。
pub fn export_raw_db<W: Write>(
    db_path: impl AsRef<Path>,
    out: &mut W,
    opts: &ExportOptions,
) -> Result<ExportStats, String> {
    export_raw_db_range(db_path, None, out, opts)
}

/// 同 [`export_raw_db`]，但只导出 `frames.seq` 落在 `range` 内的记录（可选）。
pub fn export_raw_db_range<W: Write>(
    db_path: impl AsRef<Path>,
    range: Option<SeqRange>,
    out: &mut W,
    opts: &ExportOptions,
) -> Result<ExportStats, String> {
    if opts.format == ExportFormat::Text && !is_known_encoding(&opts.encoding) {
        return Err(format!("不支持的编码: {}", opts.encoding));
    }
    let db_path = db_path.as_ref();
    if !db_path.exists() {
        return Err(format!("日志库不存在: {}", db_path.display()));
    }
    let conn = Connection::open(db_path).map_err(sql_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_err)?;
    let (sql, bind_range) = match range {
        Some(_) => (
            "SELECT ts_ms, kind, data FROM frames WHERE seq >= ?1 AND seq <= ?2 ORDER BY seq",
            true,
        ),
        None => ("SELECT ts_ms, kind, data FROM frames ORDER BY seq", false),
    };
    let mut stmt = conn.prepare(sql).map_err(sql_err)?;
    let mut rows = if bind_range {
        let range = range.expect("bind_range 只在 Some 时为 true");
        stmt.query(params![to_i64(range.first)?, to_i64(range.last)?])
            .map_err(sql_err)?
    } else {
        stmt.query([]).map_err(sql_err)?
    };
    let mut stats = ExportStats::default();
    while let Some(row) = rows.next().map_err(sql_err)? {
        let ts_ms = to_u64(row.get::<_, i64>(0).map_err(sql_err)?, "ts_ms")?;
        let kind = RecordKind::from_i64(row.get::<_, i64>(1).map_err(sql_err)?)?;
        let data: Vec<u8> = row.get(2).map_err(sql_err)?;
        if kind == RecordKind::Sys && !opts.include_sys {
            continue;
        }
        let mut line = String::new();
        if opts.with_ts {
            line.push_str(&format_ts(ts_ms, opts.tz_offset_minutes));
            line.push('\t');
        }
        if opts.with_kind {
            line.push_str(kind.label());
            line.push('\t');
        }
        match opts.format {
            ExportFormat::Text => {
                if kind == RecordKind::Sys {
                    // SYS 是外壳写入的 UTF-8 提示，不随串口编码变化。
                    line.push_str(&String::from_utf8_lossy(&data));
                } else {
                    line.push_str(&decode_bytes(&data, &opts.encoding));
                }
            }
            ExportFormat::Hex => line.push_str(&to_hex(&data)),
        }
        line.push_str("\r\n");
        out.write_all(line.as_bytes()).map_err(sql_err)?;
        stats.records += 1;
        stats.bytes += line.len() as u64;
    }
    out.flush().map_err(sql_err)?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    // 刻意不用 `use super::*` 以外的 GPUI 依赖：本模块只依赖 core 内部与 std。
    use super::*;

    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "serialtools-rawlog-{}-{}-{}",
                std::process::id(),
                tag,
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("创建临时目录");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn remove_db_files(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_os_string();
            p.push(suffix);
            let _ = fs::remove_file(PathBuf::from(p));
        }
    }

    fn rx(ts: u64, data: &[u8]) -> RawRecord {
        RawRecord::new(ts, RecordKind::Rx, data.to_vec())
    }

    #[test]
    fn auto_log_appends_raw_bytes_with_monotonic_seq() {
        let tmp = TempDir::new("auto");
        let db_path = tmp.path().join("auto.db");
        let mut db = AutoLogDb::create(&db_path, "s1", "接口 1", 1_000).unwrap();
        assert_eq!(db.watermark(), 0);
        assert_eq!(db.append_batch(&[]).unwrap(), None);

        let first = db
            .append_batch(&[
                rx(1_100, &[0xAA, 0x55, 0x00, 0xFF]),
                RawRecord::sys(1_101, "已打开"),
            ])
            .unwrap();
        assert_eq!(first, Some(SeqRange { first: 1, last: 2 }));
        let second = db
            .append_batch(&[RawRecord::new(1_200, RecordKind::Tx, b"hello".to_vec())])
            .unwrap();
        assert_eq!(second, Some(SeqRange { first: 3, last: 3 }));
        assert_eq!(db.watermark(), 3);
        assert_eq!(db.frame_count().unwrap(), 3);
        assert_eq!(db.meta("schema_version").unwrap().as_deref(), Some("1"));
        assert_eq!(db.meta("kind").unwrap().as_deref(), Some("auto"));
        assert_eq!(db.meta("session_name").unwrap().as_deref(), Some("接口 1"));

        // 重新打开后水位线接着涨，数据原样保留（含非法 UTF-8 字节）
        let path = db.path().to_path_buf();
        db.set_ended(2_000).unwrap();
        drop(db);
        let mut reopened = AutoLogDb::open(&path).unwrap();
        assert_eq!(reopened.watermark(), 3);
        let appended = reopened.append_batch(&[rx(1_300, b"x")]).unwrap();
        assert_eq!(appended, Some(SeqRange { first: 4, last: 4 }));
        let rows = reopened.read_range(SeqRange { first: 1, last: 4 }).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].0, 1);
        assert_eq!(rows[0].1.data, vec![0xAA, 0x55, 0x00, 0xFF]);
        assert_eq!(rows[1].1.kind, RecordKind::Sys);
        assert_eq!(rows[1].1.data, "已打开".as_bytes());
        assert_eq!(rows[2].1.kind, RecordKind::Tx);
        let meta = read_meta(&path).unwrap();
        assert_eq!(meta.kind, "auto");
        assert_eq!(meta.started_ms, 1_000);
        assert_eq!(meta.ended_ms, Some(2_000));
    }

    #[test]
    fn schema_version_mismatch_is_rejected() {
        let tmp = TempDir::new("schema");
        let db_path = tmp.path().join("auto.db");
        let db = AutoLogDb::create(&db_path, "s1", "接口 1", 1_000).unwrap();
        drop(db);
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("UPDATE meta SET v = '99' WHERE k = 'schema_version'", [])
            .unwrap();
        drop(conn);
        let err = AutoLogDb::open(&db_path).err().expect("旧/新版本应拒绝");
        assert!(err.contains("不支持的原始日志库版本"), "{err}");
    }

    #[test]
    fn recording_only_records_intervals_then_materializes_ranges() {
        let tmp = TempDir::new("recording");
        let auto_path = tmp.path().join("auto.db");
        let rec_path = tmp.path().join("record.db");
        let mut auto = AutoLogDb::create(&auto_path, "s1", "接口 1", 1_000).unwrap();
        // seq 1：开始录制前
        auto.append_batch(&[rx(1_100, b"before")]).unwrap();

        let mut rec = RecordingDb::create(&rec_path, "s1", "接口 1", 1_200).unwrap();
        rec.start(&auto_path, auto.watermark(), 1_200).unwrap();
        // seq 2、3：第一段录制
        auto.append_batch(&[rx(1_300, b"one"), rx(1_310, b"two")])
            .unwrap();
        assert!(rec.pause(auto.watermark(), 1_400).unwrap());
        // seq 4：暂停期间，不应进入录制
        auto.append_batch(&[rx(1_500, b"paused")]).unwrap();
        rec.resume(&auto_path, auto.watermark(), 1_600).unwrap();
        // seq 5：第二段录制
        auto.append_batch(&[RawRecord::new(1_700, RecordKind::Tx, b"three".to_vec())])
            .unwrap();
        rec.stop(auto.watermark(), 1_800).unwrap();

        // 录制期间不复制数据
        assert_eq!(rec.frame_count().unwrap(), 0);
        assert_eq!(rec.intervals().unwrap().len(), 2);
        assert_eq!(rec.meta("ended_ms").unwrap().as_deref(), Some("1800"));

        let copied = rec.materialize().unwrap();
        assert_eq!(copied, 3);
        assert_eq!(rec.frame_count().unwrap(), 3);
        assert_eq!(rec.meta("materialized").unwrap().as_deref(), Some("1"));
        let frames = rec.read_range(SeqRange { first: 1, last: 3 }).unwrap();
        let payloads: Vec<&[u8]> = frames.iter().map(|(_, r)| r.data.as_slice()).collect();
        assert_eq!(payloads, vec![&b"one"[..], &b"two"[..], &b"three"[..]]);
        assert_eq!(frames[2].1.kind, RecordKind::Tx);
        drop(frames);
        drop(rec);

        // 物化后的录制库自包含：删掉源库仍可导出
        drop(auto);
        remove_db_files(&auto_path);
        let mut out = Vec::new();
        let stats = export_raw_db(&rec_path, &mut out, &ExportOptions::default()).unwrap();
        assert_eq!(stats.records, 3);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\tRX\tone\r\n"));
        assert!(text.contains("\tRX\ttwo\r\n"));
        assert!(text.contains("\tTX\tthree\r\n"));
        assert!(!text.contains("before"));
        assert!(!text.contains("paused"));
    }

    #[test]
    fn recording_spans_multiple_source_dbs_and_preserves_order() {
        let tmp = TempDir::new("multisrc");
        let auto1 = tmp.path().join("auto1.db");
        let auto2 = tmp.path().join("auto2.db");
        let rec_path = tmp.path().join("record.db");

        let mut db1 = AutoLogDb::create(&auto1, "s1", "接口 1", 1_000).unwrap();
        let mut db2 = AutoLogDb::create(&auto2, "s1", "接口 1", 2_000).unwrap();
        let mut rec = RecordingDb::create(&rec_path, "s1", "接口 1", 1_000).unwrap();

        rec.start(&auto1, db1.watermark(), 1_000).unwrap();
        db1.append_batch(&[rx(1_100, b"a1"), rx(1_200, b"a2")])
            .unwrap();
        // 断开重连：旧源收口、新源开新区间
        rec.pause(db1.watermark(), 1_300).unwrap();
        rec.resume(&auto2, db2.watermark(), 2_000).unwrap();
        db2.append_batch(&[rx(2_100, b"b1")]).unwrap();
        // 再回到旧源（例如窗口内切换）也按区间顺序拼接
        rec.pause(db2.watermark(), 2_200).unwrap();
        rec.resume(&auto1, db1.watermark(), 2_300).unwrap();
        db1.append_batch(&[rx(2_400, b"a3")]).unwrap();
        rec.stop(db1.watermark(), 2_500).unwrap();

        assert_eq!(rec.materialize().unwrap(), 4);
        let frames = rec.read_range(SeqRange { first: 1, last: 4 }).unwrap();
        let payloads: Vec<&[u8]> = frames.iter().map(|(_, r)| r.data.as_slice()).collect();
        assert_eq!(
            payloads,
            vec![&b"a1"[..], &b"a2"[..], &b"b1"[..], &b"a3"[..]]
        );
        drop(db1);
        drop(db2);
    }

    #[test]
    fn recording_rejects_invalid_state_and_missing_sources() {
        let tmp = TempDir::new("invalid");
        let auto_path = tmp.path().join("auto.db");
        let rec_path = tmp.path().join("record.db");
        let mut auto = AutoLogDb::create(&auto_path, "s1", "接口 1", 1_000).unwrap();
        let mut rec = RecordingDb::create(&rec_path, "s1", "接口 1", 1_000).unwrap();

        // 没有区间时 pause 返回 false；不能提前 materialize
        assert!(!rec.pause(0, 1_000).unwrap());
        assert!(rec.materialize().is_err());

        auto.append_batch(&[rx(1_100, b"seed")]).unwrap();
        rec.start(&auto_path, auto.watermark(), 1_150).unwrap();
        assert!(
            rec.start(&auto_path, 0, 1_200).is_err(),
            "重复 start 应失败"
        );
        auto.append_batch(&[rx(1_250, b"x")]).unwrap();
        assert!(rec.materialize().is_err(), "未停止不能物化");
        assert!(rec.pause(0, 1_300).is_err(), "水位回退应失败");
        rec.stop(auto.watermark(), 1_400).unwrap();

        // 源库被删后物化报错，且不置 materialized=1
        drop(auto);
        remove_db_files(&auto_path);
        let err = rec.materialize().unwrap_err();
        assert!(err.contains("不存在"), "{err}");
        assert_eq!(rec.frame_count().unwrap(), 0);
        assert_ne!(rec.meta("materialized").unwrap().as_deref(), Some("1"));
    }

    #[test]
    fn export_converts_raw_bytes_by_options() {
        let tmp = TempDir::new("export");
        let db_path = tmp.path().join("auto.db");
        let mut db = AutoLogDb::create(&db_path, "s1", "接口 1", 1_000).unwrap();
        // GBK 的“中文”
        let gbk = vec![0xD6, 0xD0, 0xCE, 0xC4];
        db.append_batch(&[
            rx(1_000, &gbk),
            RawRecord::new(2_000, RecordKind::Tx, vec![0xAA, 0x55]),
            RawRecord::sys(3_000, "已打开"),
        ])
        .unwrap();

        // 文本按所选编码解码；SYS 固定 UTF-8；时间戳按导出时区格式化
        let mut out = Vec::new();
        let opts = ExportOptions {
            encoding: "gbk".into(),
            tz_offset_minutes: 0,
            ..ExportOptions::default()
        };
        let stats = export_raw_db(&db_path, &mut out, &opts).unwrap();
        assert_eq!(stats.records, 3);
        assert_eq!(stats.bytes as usize, out.len());
        let text = String::from_utf8(out).unwrap();
        // TX 的 AA 55 在 GBK 下解码成两个替换字符，用逐行断言更清楚
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines[0], "00:00:01.000\tRX\t中文");
        assert!(lines[1].starts_with("00:00:02.000\tTX\t"));
        assert_eq!(lines[2], "00:00:03.000\tSYS\t已打开");

        // Hex 模式不解码，且可以排除 SYS
        let mut out = Vec::new();
        let opts = ExportOptions {
            format: ExportFormat::Hex,
            with_ts: false,
            with_kind: false,
            include_sys: false,
            ..ExportOptions::default()
        };
        export_raw_db(&db_path, &mut out, &opts).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "D6 D0 CE C4\r\nAA 55\r\n");

        // 时区偏移影响前缀
        let mut out = Vec::new();
        let opts = ExportOptions {
            encoding: "gbk".into(),
            tz_offset_minutes: 480,
            ..ExportOptions::default()
        };
        export_raw_db(&db_path, &mut out, &opts).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("08:00:01.000\tRX\t中文\r\n"), "{text}");

        // 按区间只导出单条
        let mut out = Vec::new();
        export_raw_db_range(
            &db_path,
            Some(SeqRange { first: 2, last: 2 }),
            &mut out,
            &ExportOptions {
                format: ExportFormat::Hex,
                with_ts: false,
                ..ExportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "TX\tAA 55\r\n");

        // 不支持的编码在写出前报错
        let mut out = Vec::new();
        let err = export_raw_db(
            &db_path,
            &mut out,
            &ExportOptions {
                encoding: "not-a-codec".into(),
                ..ExportOptions::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("不支持的编码"), "{err}");
        assert!(out.is_empty());
    }

    #[test]
    fn store_records_intervals_across_reconnect_without_duplicating_data() {
        let tmp = TempDir::new("store");
        let auto1 = tmp.path().join("auto1.db");
        let auto2 = tmp.path().join("auto2.db");
        let rec_path = tmp.path().join("record.db");
        let mut store = RawLogStore::new();

        store.open_auto("s1", "接口 1", &auto1, 1_000).unwrap();
        store.append("s1", &[rx(1_100, b"before")]).unwrap();
        assert_eq!(
            store
                .record_start("s1", "接口 1", &rec_path, 1_200)
                .unwrap(),
            rec_path.to_string_lossy()
        );
        store.append("s1", &[rx(1_300, b"a")]).unwrap();

        // 连接断开后重连：录制跨连接连续，新区间自动开在新自动库上
        store.close_auto("s1", 1_400);
        store.open_auto("s1", "接口 1", &auto2, 1_500).unwrap();
        store.append("s1", &[rx(1_600, b"b")]).unwrap();
        let referenced = store.referenced_sources();
        assert!(referenced.contains(&normalize_path(&auto1)));
        assert!(referenced.contains(&normalize_path(&auto2)));

        let mut rec = store
            .record_stop("s1", 1_700)
            .unwrap()
            .expect("应返回录制库");
        assert!(store.referenced_sources().is_empty());
        assert_eq!(rec.frame_count().unwrap(), 0, "停止前不应复制数据");
        assert_eq!(rec.materialize().unwrap(), 2);
        let frames = rec.read_range(SeqRange { first: 1, last: 2 }).unwrap();
        let payloads: Vec<&[u8]> = frames.iter().map(|(_, r)| r.data.as_slice()).collect();
        assert_eq!(payloads, vec![&b"a"[..], &b"b"[..]]);
    }

    #[test]
    fn store_pause_resume_and_drop_session() {
        let tmp = TempDir::new("store-pause");
        let auto = tmp.path().join("auto.db");
        let rec_path = tmp.path().join("record.db");
        let mut store = RawLogStore::new();
        store.open_auto("s1", "接口 1", &auto, 1_000).unwrap();
        assert_eq!(store.append("s1", &[rx(1_100, b"x")]).unwrap(), ());
        store
            .record_start("s1", "接口 1", &rec_path, 1_200)
            .unwrap();
        store.append("s1", &[rx(1_300, b"in1")]).unwrap();
        assert!(store.record_pause("s1", 1_400).unwrap());
        assert!(!store.record_pause("s1", 1_410).unwrap());
        store.append("s1", &[rx(1_500, b"out")]).unwrap();
        assert!(store.record_resume("s1", 1_600).unwrap());
        store.append("s1", &[rx(1_700, b"in2")]).unwrap();
        let mut rec = store
            .drop_session("s1", 1_800)
            .unwrap()
            .expect("应返回录制库");
        assert!(store.auto_path("s1").is_none());
        assert_eq!(rec.materialize().unwrap(), 2);
        let frames = rec.read_range(SeqRange { first: 1, last: 2 }).unwrap();
        let payloads: Vec<&[u8]> = frames.iter().map(|(_, r)| r.data.as_slice()).collect();
        assert_eq!(payloads, vec![&b"in1"[..], &b"in2"[..]]);
    }

    #[test]
    fn store_discard_auto_removes_files_unless_recording() {
        let tmp = TempDir::new("store-discard");
        let auto = tmp.path().join("auto.db");
        let mut store = RawLogStore::new();
        store.open_auto("s1", "接口 1", &auto, 1_000).unwrap();
        assert!(auto.exists());
        assert_eq!(
            store.discard_auto("s1", 1_100).as_deref(),
            Some(auto.to_str().unwrap())
        );
        assert!(!auto.exists());
        assert!(store.auto_path("s1").is_none());

        // 有录制引用时只关闭不删除，避免破坏录制源库
        let auto2 = tmp.path().join("auto2.db");
        store.open_auto("s2", "接口 2", &auto2, 2_000).unwrap();
        let rec_path = tmp.path().join("rec.db");
        store
            .record_start("s2", "接口 2", &rec_path, 2_100)
            .unwrap();
        assert!(store.discard_auto("s2", 2_200).is_none());
        assert!(auto2.exists());
        assert!(store.auto_path("s2").is_some());
    }

    #[test]
    fn store_buffers_append_until_flush_and_flushes_on_close() {
        let tmp = TempDir::new("store-buffer");
        let auto = tmp.path().join("auto.db");
        let mut store = RawLogStore::new();
        store.open_auto("s1", "接口 1", &auto, 1_000).unwrap();
        store.append("s1", &[rx(1_100, b"a")]).unwrap();
        store.append("s1", &[rx(1_200, b"b")]).unwrap();

        // append 只是入缓冲：未刷盘前库里看不到记录
        let db = AutoLogDb::open(&auto).unwrap();
        assert_eq!(db.frame_count().unwrap(), 0);
        drop(db);

        store.flush_pending().unwrap();
        let db = AutoLogDb::open(&auto).unwrap();
        assert_eq!(db.frame_count().unwrap(), 2);
        let rows = db.read_range(SeqRange { first: 1, last: 2 }).unwrap();
        assert_eq!(rows[0].1.data, b"a");
        assert_eq!(rows[1].1.data, b"b");
        drop(db);

        // close_auto 前自动刷掉缓冲
        store.append("s1", &[rx(1_300, b"c")]).unwrap();
        store.close_auto("s1", 1_400);
        let db = AutoLogDb::open(&auto).unwrap();
        assert_eq!(db.frame_count().unwrap(), 3);
        assert_eq!(db.meta("ended_ms").unwrap().as_deref(), Some("1400"));
    }

    #[test]
    fn format_ts_matches_ui_and_handles_timezone_wrap() {
        assert_eq!(format_ts(1_000, 0), "00:00:01.000");
        assert_eq!(format_ts(0, 480), "08:00:00.000");
        assert_eq!(format_ts(86_399_999, 0), "23:59:59.999");
        assert_eq!(format_ts(1_000, -60), "23:00:01.000");
    }
}
