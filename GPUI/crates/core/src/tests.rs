//! core 的自测：环回（TCP / UDP）、断帧规则、编码、配置与日志落盘。
//!
//! 不启任何 UI 运行时：本机起一个 listener / socket，用 [`Notifier`] 换成 mpsc 通道，
//! 就能驱动与外壳完全相同的连接逻辑。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::codec::decode_bytes;
use crate::event::{ConnInfo, CoreEvent, Notifier, RxBatch};
use crate::frame::{
    feed_frame, force_flush, frame_config_signature, parse_hex_pattern, FramerState,
    MAX_FRAME_BYTES,
};
use crate::lines::{to_hex, RxPipeline};
use crate::logfile;
use crate::net::local_bind_addr;
use crate::state::{LockExt, SessionState, SharedSession};
use crate::types::{
    AppConfig, CustomFrameRule, FrameConfig, FrameInclude, IdleFrameRule, IntervalFrameRule,
    LineDir, NetMode, NetParams, RecvOptions, SerialParams, Session, SessionSnapshot, Settings,
};
use crate::Registry;

// ── 辅助 ────────────────────────────────────────────────────────────────

fn test_notifier() -> (Notifier, mpsc::Receiver<CoreEvent>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let n: Notifier = Arc::new(move |ev| {
        let _ = tx.lock_ok().send(ev);
    });
    (n, rx)
}

fn net_cfg(mode: NetMode, host: &str, port: u16) -> NetParams {
    NetParams {
        mode,
        host: host.into(),
        port,
        local_host: String::new(),
        local_port: 0,
        reply_to_source: false,
    }
}

fn local_port(info: &ConnInfo) -> u16 {
    info.local
        .as_ref()
        .expect("缺少本地地址")
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn recv_event(rx: &mpsc::Receiver<CoreEvent>, what: &str) -> CoreEvent {
    rx.recv_timeout(Duration::from_secs(3))
        .unwrap_or_else(|e| panic!("等待 {what} 超时: {e}"))
}

/// 等待后台读线程完成状态更新；最多 3 秒，避免测试依赖固定长 sleep。
fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(std::time::Instant::now() < deadline, "等待状态条件超时");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn expect_empty_rx(rx: &mpsc::Receiver<CoreEvent>, what: &str) -> RxBatch {
    match recv_event(rx, what) {
        CoreEvent::Rx(b) => b,
        other => panic!("期望 Rx（{what}），实际 {other:?}"),
    }
}

fn expect_rx(rx: &mpsc::Receiver<CoreEvent>, what: &str) -> RxBatch {
    // 默认间隔断帧会先发“只有字节计数、尚未成帧”的批次；测试等待真正有行的事件。
    loop {
        match recv_event(rx, what) {
            CoreEvent::Rx(b) if b.lines.is_empty() => continue,
            CoreEvent::Rx(b) => return b,
            other => panic!("期望 Rx（{what}），实际 {other:?}"),
        }
    }
}

/// 读到第一行非空文本（跳过空批次）
fn rx_text(rx: &mpsc::Receiver<CoreEvent>, what: &str) -> String {
    let b = expect_rx(rx, what);
    b.lines
        .last()
        .map(|l| l.text.clone())
        .unwrap_or_else(|| panic!("{what}：批次里没有日志行"))
}

fn no_rules() -> RecvOptions {
    RecvOptions {
        frame_rules: FrameConfig {
            idle: IdleFrameRule {
                enabled: false,
                ..IdleFrameRule::default()
            },
            interval: IntervalFrameRule {
                enabled: false,
                ..IntervalFrameRule::default()
            },
            custom: CustomFrameRule {
                enabled: false,
                ..CustomFrameRule::default()
            },
        },
        ..RecvOptions::default()
    }
}

fn idle_only(idle_ms: u32) -> FrameConfig {
    FrameConfig {
        idle: IdleFrameRule {
            enabled: true,
            idle_ms,
        },
        ..FrameConfig::default()
    }
}

fn interval_only(interval_ms: u32) -> FrameConfig {
    FrameConfig {
        idle: IdleFrameRule {
            enabled: false,
            ..IdleFrameRule::default()
        },
        interval: IntervalFrameRule {
            enabled: true,
            interval_ms,
        },
        ..FrameConfig::default()
    }
}

fn custom_only(start_hex: &str, end_hex: &str, include: FrameInclude) -> FrameConfig {
    FrameConfig {
        idle: IdleFrameRule {
            enabled: false,
            ..IdleFrameRule::default()
        },
        interval: IntervalFrameRule {
            enabled: false,
            ..IntervalFrameRule::default()
        },
        custom: CustomFrameRule {
            enabled: true,
            start_hex: start_hex.into(),
            end_hex: end_hex.into(),
            include,
        },
    }
}

fn idle_and_custom(idle_ms: u32, start_hex: &str, end_hex: &str) -> FrameConfig {
    FrameConfig {
        idle: IdleFrameRule {
            enabled: true,
            idle_ms,
        },
        custom: CustomFrameRule {
            enabled: true,
            start_hex: start_hex.into(),
            end_hex: end_hex.into(),
            include: FrameInclude::Both,
        },
        ..FrameConfig::default()
    }
}

fn recv_with(cfg: FrameConfig) -> RecvOptions {
    RecvOptions {
        frame_rules: cfg,
        ..RecvOptions::default()
    }
}

fn hx(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "serialtools-core-test-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ── 断帧规则（翻译自 Tauri2/tests/framing-test.mts）──────────────────────

#[test]
fn parse_hex_pattern_accepts_many_spellings_and_rejects_odd_length() {
    assert_eq!(
        parse_hex_pattern("AA 55 0D 0A"),
        vec![0xAA, 0x55, 0x0D, 0x0A]
    );
    assert_eq!(parse_hex_pattern("aa550d0a"), vec![0xAA, 0x55, 0x0D, 0x0A]);
    assert_eq!(parse_hex_pattern("0xAA, 0x55"), vec![0xAA, 0x55]);
    assert!(parse_hex_pattern("").is_empty());
    assert!(parse_hex_pattern("A").is_empty());
}

#[test]
fn idle_framing_cuts_on_silence_and_timer_flushes_the_rest() {
    let mut st = FramerState::default();
    let cfg = idle_only(30);
    let a = feed_frame(&mut st, &[0x01, 0x02], 1000, &cfg);
    let b = feed_frame(&mut st, &[0x03], 1010, &cfg);
    assert!(a.0.is_empty() && b.0.is_empty());
    assert_eq!(a.1.idle_ms, Some(30));
    let c = feed_frame(&mut st, &[0x04], 1100, &cfg);
    assert_eq!(c.0.len(), 1);
    assert_eq!(c.0[0].source, crate::frame::FrameSource::Idle);
    assert_eq!(hx(&c.0[0].bytes), "01 02 03");
    assert_eq!(c.0[0].ts, 1010);
    let last = force_flush(&mut st, crate::frame::FrameSource::Close).unwrap();
    assert_eq!(hx(&last.bytes), "04");
    assert_eq!(last.source, crate::frame::FrameSource::Close);
}

#[test]
fn interval_framing_cuts_a_fixed_window_even_without_silence() {
    let mut st = FramerState::default();
    let cfg = interval_only(50);
    // 每 10ms 来一批：没有静默，空闲断帧不会切
    let a = feed_frame(&mut st, &[0x01], 1000, &cfg);
    assert_eq!(a.1.idle_ms, None);
    assert_eq!(a.1.interval_ms, Some(50));
    feed_frame(&mut st, &[0x02], 1010, &cfg);
    feed_frame(&mut st, &[0x03], 1020, &cfg);
    feed_frame(&mut st, &[0x04], 1030, &cfg);
    // 窗口从首字节（1000）起算，1050 这批到点，先把前 4 字节收成一帧
    let c = feed_frame(&mut st, &[0x05], 1050, &cfg);
    assert_eq!(c.0.len(), 1);
    assert_eq!(c.0[0].source, crate::frame::FrameSource::Interval);
    assert_eq!(hx(&c.0[0].bytes), "01 02 03 04");
    // 新帧从 05 开始
    assert_eq!(c.1.interval_ms, Some(50));
    let tail = force_flush(&mut st, crate::frame::FrameSource::Close).unwrap();
    assert_eq!(hx(&tail.bytes), "05");
}

#[test]
fn delimiter_framing_cuts_multiple_frames_and_drops_leading_noise() {
    let mut st = FramerState::default();
    let cfg = custom_only("AA 55", "0D 0A", FrameInclude::Both);
    let (frames, _) = feed_frame(
        &mut st,
        &[
            0x11, 0xAA, 0x55, 0x01, 0x02, 0x0D, 0x0A, 0x22, 0xAA, 0x55, 0x03, 0x0D, 0x0A,
        ],
        1000,
        &cfg,
    );
    assert_eq!(frames.len(), 2);
    assert_eq!(hx(&frames[0].bytes), "AA 55 01 02 0D 0A");
    assert_eq!(hx(&frames[1].bytes), "AA 55 03 0D 0A");
    assert_eq!(frames[0].source, crate::frame::FrameSource::Custom);
    assert!(force_flush(&mut st, crate::frame::FrameSource::Close).is_none());
}

#[test]
fn delimiter_boundaries_can_be_stripped_or_kept() {
    let body = [0xAA, 0x55, 0x01, 0x0D, 0x0A];
    for (include, expected) in [
        (FrameInclude::Both, "AA 55 01 0D 0A"),
        (FrameInclude::None, "01"),
        (FrameInclude::Start, "AA 55 01"),
        (FrameInclude::End, "01 0D 0A"),
    ] {
        let mut st = FramerState::default();
        let (frames, _) = feed_frame(
            &mut st,
            &body,
            1000,
            &custom_only("AA 55", "0D 0A", include),
        );
        assert_eq!(hx(&frames[0].bytes), expected, "include={include:?}");
    }
}

#[test]
fn idle_hits_first_then_end_marker_cuts_the_next_frame() {
    let mut st = FramerState::default();
    let cfg = idle_and_custom(30, "AA 55", "0D 0A");
    feed_frame(&mut st, &[0xAA, 0x55, 0x01], 1000, &cfg);
    let (frames, _) = feed_frame(&mut st, &[0xAA, 0x55, 0x02, 0x0D, 0x0A], 1100, &cfg);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].source, crate::frame::FrameSource::Idle);
    assert_eq!(hx(&frames[0].bytes), "AA 55 01");
    assert_eq!(frames[1].source, crate::frame::FrameSource::Custom);
    assert_eq!(hx(&frames[1].bytes), "AA 55 02 0D 0A");
}

#[test]
fn repeated_start_marker_cuts_immediately_without_waiting_for_gap() {
    let mut st = FramerState::default();
    let cfg = custom_only("02 C4", "0D 0A", FrameInclude::Both);
    let r1 = feed_frame(&mut st, &[0x02, 0xC4, 0x0B, 0x01], 1000, &cfg);
    assert!(r1.0.is_empty());
    let r2 = feed_frame(&mut st, &[0x02, 0xC4, 0x0B, 0x02], 1010, &cfg);
    assert_eq!(r2.0.len(), 1);
    assert_eq!(r2.0[0].source, crate::frame::FrameSource::Custom);
    assert_eq!(hx(&r2.0[0].bytes), "02 C4 0B 01");
    let r3 = feed_frame(&mut st, &[0x02, 0xC4, 0x0B, 0x03], 1020, &cfg);
    assert_eq!(hx(&r3.0[0].bytes), "02 C4 0B 02");
    let tail = force_flush(&mut st, crate::frame::FrameSource::Close).unwrap();
    assert_eq!(hx(&tail.bytes), "02 C4 0B 03");
}

#[test]
fn start_marker_only_resynchronizes() {
    let mut st = FramerState::default();
    let cfg = custom_only("AA", "", FrameInclude::Both);
    feed_frame(&mut st, &[0x11, 0x22], 1000, &cfg);
    let (frames, _) = feed_frame(&mut st, &[0xAA, 0x33], 1010, &cfg);
    assert!(frames.is_empty());
    let tail = force_flush(&mut st, crate::frame::FrameSource::Close).unwrap();
    assert_eq!(hx(&tail.bytes), "AA 33");
}

#[test]
fn oversized_frame_is_cut_immediately() {
    let mut st = FramerState::default();
    let cfg = idle_only(30);
    let big = vec![0u8; MAX_FRAME_BYTES + 1];
    let (frames, _) = feed_frame(&mut st, &big, 1000, &cfg);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].source, crate::frame::FrameSource::Overflow);
    assert_eq!(frames[0].bytes.len(), MAX_FRAME_BYTES + 1);
}

#[test]
fn overlapping_start_marker_never_yields_empty_frames() {
    let mut st = FramerState::default();
    let cfg = custom_only("AA AA", "", FrameInclude::None);
    let (frames, _) = feed_frame(&mut st, &[0xAA, 0xAA, 0xAA, 0x01], 1000, &cfg);
    assert!(frames.iter().all(|f| !f.bytes.is_empty()));
    let tail = force_flush(&mut st, crate::frame::FrameSource::Close).unwrap();
    assert_eq!(hx(&tail.bytes), "AA AA 01");
}

#[test]
fn frame_signature_changes_with_rules() {
    let a = frame_config_signature(&idle_only(30));
    let b = frame_config_signature(&idle_only(40));
    assert_ne!(a, b);
    assert_eq!(a, frame_config_signature(&idle_only(30)));
}

// ── 接收流水线：行组装、续写、暂停 ──────────────────────────────────────

#[test]
fn pipeline_emits_decoded_text_and_hex_in_one_pass() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let opts = recv_with(custom_only("AA 55", "0D 0A", FrameInclude::None));
    p.feed(&[0xAA, 0x55, b'h', b'i', 0x0D, 0x0A], 1000, &opts, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].dir, LineDir::Rx);
    assert_eq!(out[0].text, "hi");
    assert_eq!(out[0].hex_text, "68 69");
    assert!(out[0].eol.is_none());
}

#[test]
fn pipeline_without_rules_continues_the_same_line() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let opts = no_rules();
    p.feed(b"ab", 1000, &opts, &mut out);
    p.feed(b"cd", 1010, &opts, &mut out);
    assert_eq!(out.len(), 2);
    // 同一行续写：id 相同、内容是整行的最新快照
    assert_eq!(out[0].id, out[1].id);
    assert_eq!(out[1].text, "abcd");
    assert_eq!(out[1].hex_text, "61 62 63 64");
    assert_eq!(out[1].ts, 1010);
}

#[test]
fn pipeline_gap_timer_flushes_residue() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let opts = recv_with(idle_only(30));
    p.feed(b"abc", 1000, &opts, &mut out);
    assert!(out.is_empty());
    // 未到点：不动
    p.tick(1010, &opts, &mut out);
    assert!(out.is_empty());
    // 到点：残余收成一帧
    p.tick(1040, &opts, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "abc");
}

#[test]
fn raw_capture_keeps_continuations_and_paused_bytes() {
    use crate::rawlog::RawRecord;

    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut raw = Vec::new();
    let mut opts = no_rules();
    p.feed_raw(b"ab", 1000, &opts, &mut out, &mut raw);
    p.feed_raw(b"cd", 1010, &opts, &mut out, &mut raw);
    assert_eq!(out.len(), 2, "界面行仍是覆盖续写");
    assert_eq!(raw.len(), 2, "原始日志每次收到的块各记一条");
    assert_eq!(
        raw[0],
        RawRecord::new(1000, crate::rawlog::RecordKind::Rx, b"ab".to_vec())
    );
    assert_eq!(raw[1].data, b"cd");

    // 暂停期间界面不产出新行，但原始字节照常采集
    opts.paused = true;
    let mut paused_out = Vec::new();
    let mut paused_raw = Vec::new();
    p.feed_raw(b"ef", 1020, &opts, &mut paused_out, &mut paused_raw);
    assert!(paused_out.is_empty());
    assert_eq!(paused_raw.len(), 1);
    assert_eq!(paused_raw[0].data, b"ef");
}

#[test]
fn paused_pipeline_stages_lines_and_resume_returns_them() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = recv_with(custom_only("AA 55", "0D 0A", FrameInclude::None));
    opts.paused = true;
    let n = p.feed(&[0xAA, 0x55, 0x01, 0x0D, 0x0A], 1000, &opts, &mut out);
    assert_eq!(n, 5, "原始字节数照常回报");
    assert!(out.is_empty(), "暂停期间不立即投递日志行");
    assert_eq!(p.pending(), 1);

    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].hex_text, "01");
    assert_eq!(p.pending(), 0);
}

#[test]
fn paused_gap_timer_flush_is_staged_not_dropped() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = recv_with(idle_only(30));
    opts.paused = true;
    p.feed(b"abc", 1000, &opts, &mut out);
    assert!(out.is_empty());
    p.tick(1040, &opts, &mut out);
    assert!(out.is_empty(), "定时收尾在暂停时也不应直接显示");
    assert_eq!(p.pending(), 1);
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].text, "abc");
}

#[test]
fn paused_pipeline_clear_discards_staged_lines() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = no_rules();
    opts.paused = true;
    p.feed(b"before clear", 1000, &opts, &mut out);
    assert_eq!(p.pending(), 1);

    p.clear_pending();
    assert_eq!(p.pending(), 0);
    assert!(p.take_pending(&opts).is_empty());

    // 清屏后的下一批必须另起 id，不能把清空前的字节拼回同一行。
    p.feed(b"new", 1020, &opts, &mut out);
    assert!(out.is_empty());
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].text, "new");
}

#[test]
fn resumed_rx_without_local_line_keeps_id_and_full_prefix() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = no_rules();
    p.feed(b"before", 1000, &opts, &mut out);
    let before_id = out[0].id;

    opts.paused = true;
    p.feed(b" paused", 1010, &opts, &mut Vec::new());
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].id, before_id);
    assert_eq!(resumed[0].text, "before paused");

    opts.paused = false;
    let mut after = Vec::new();
    p.feed(b"!", 1020, &opts, &mut after);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, before_id);
    assert_eq!(after[0].text, "before paused!");
}

#[test]
fn local_line_between_paused_rx_replays_only_new_suffix_in_a_new_line() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = no_rules();
    p.feed(b"rx-before", 1000, &opts, &mut out);
    let old_id = out[0].id;

    opts.paused = true;
    p.feed(b"+paused", 1010, &opts, &mut Vec::new());
    p.note_local_line(true);
    let local_id = crate::next_line_id();
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_ne!(resumed[0].id, old_id);
    assert!(resumed[0].id > local_id);
    assert_eq!(resumed[0].text, "+paused");

    opts.paused = false;
    let mut after_resume = Vec::new();
    p.feed(b"!", 1030, &opts, &mut after_resume);
    assert_eq!(after_resume[0].id, resumed[0].id);
    assert_eq!(after_resume[0].text, "+paused!");
}

#[test]
fn local_line_without_pending_rx_starts_a_new_line_for_next_bytes() {
    let mut p = RxPipeline::default();
    let mut opts = no_rules();
    let mut out = Vec::new();
    p.feed(b"rx-before", 1000, &opts, &mut out);
    let old_id = out[0].id;

    p.note_local_line(false);
    let mut after_tx = Vec::new();
    p.feed(b"rx-after-tx", 1010, &opts, &mut after_tx);
    assert_eq!(after_tx.len(), 1);
    assert_ne!(after_tx[0].id, old_id);
    assert_eq!(after_tx[0].text, "rx-after-tx");

    opts.paused = true;
    p.note_local_line(true);
    p.feed(b"+paused", 1020, &opts, &mut Vec::new());
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed[0].text, "+paused");
    assert_ne!(resumed[0].id, after_tx[0].id);
}

#[test]
fn local_line_before_any_pending_frame_still_breaks_paused_continuation() {
    let mut p = RxPipeline::default();
    let mut opts = no_rules();
    let mut out = Vec::new();
    p.feed(b"old", 1000, &opts, &mut out);
    let old_id = out[0].id;

    opts.paused = true;
    p.note_local_line(true);
    p.feed(b"new", 1010, &opts, &mut Vec::new());
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_ne!(resumed[0].id, old_id);
    assert_eq!(resumed[0].text, "new");
}

#[test]
fn reset_then_local_line_does_not_replay_already_shown_prefix() {
    let mut p = RxPipeline::default();
    let mut opts = no_rules();
    let mut out = Vec::new();
    p.feed(b"old", 1000, &opts, &mut out);
    let old_id = out[0].id;

    opts.paused = true;
    p.feed(b"+paused", 1010, &opts, &mut Vec::new());
    p.reset();
    p.note_local_line(true);
    let local_id = crate::next_line_id();
    let resumed = p.take_pending(&opts);

    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].text, "+paused");
    assert_ne!(resumed[0].id, old_id);
    assert!(resumed[0].id > local_id);
    opts.paused = false;
    let mut new_connection = Vec::new();
    p.feed(b"next", 1020, &opts, &mut new_connection);
    assert_ne!(new_connection[0].id, resumed[0].id);
    assert_eq!(new_connection[0].text, "next");
}

#[test]
fn reset_renumbers_mixed_pending_queue_in_original_order() {
    let mut p = RxPipeline::default();
    let mut opts = no_rules();
    let mut out = Vec::new();
    p.feed(b"raw-old", 1000, &opts, &mut out);

    opts.paused = true;
    p.feed(b"+paused", 1010, &opts, &mut Vec::new());
    // 规则切换先 flush 旧 raw，再产生一条带结束符的 framed 暂存行。
    let mut framed = recv_with(custom_only("", "0D 0A", FrameInclude::None));
    framed.paused = true;
    p.apply_options(&framed, &mut Vec::new());
    p.feed(b"frame\r\n", 1020, &framed, &mut Vec::new());
    p.reset();
    let resumed = p.take_pending(&framed);

    assert!(resumed.len() >= 2);
    assert!(
        resumed.windows(2).all(|w| w[0].id < w[1].id),
        "reset 后混合队列 id 必须严格递增：{:?}",
        resumed.iter().map(|l| l.id).collect::<Vec<_>>()
    );
    assert_eq!(resumed[0].text, "+paused");
    assert!(resumed.iter().any(|l| l.text == "frame"));
}

#[test]
fn multiple_paused_batches_after_local_line_do_not_repeat_prefix() {
    let mut p = RxPipeline::default();
    let mut opts = no_rules();
    let mut out = Vec::new();
    p.feed(b"prefix", 1000, &opts, &mut out);

    opts.paused = true;
    p.feed(b" a", 1010, &opts, &mut Vec::new());
    p.feed(b" b", 1020, &opts, &mut Vec::new());
    p.note_local_line(true);
    p.feed(b" c", 1030, &opts, &mut Vec::new());
    let resumed = p.take_pending(&opts);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].text, " a b c");

    opts.paused = false;
    let mut more = Vec::new();
    p.feed(b"!", 1040, &opts, &mut more);
    assert_eq!(more[0].id, resumed[0].id);
    assert_eq!(more[0].text, " a b c!");
}

#[test]
fn paused_unframed_continuation_keeps_only_latest_version() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let mut opts = no_rules();
    opts.paused = true;
    p.feed(b"hello ", 1000, &opts, &mut out);
    p.feed(b"world", 1010, &opts, &mut out);
    assert!(out.is_empty());
    assert_eq!(p.pending(), 2, "待显示批次数与 Tauri2 一样累计");

    let resumed = p.take_pending(&opts);
    assert_eq!(p.pending(), 0);
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].text, "hello world");
}

#[test]
fn rule_change_flushes_buffered_bytes_first() {
    let mut p = RxPipeline::default();
    let mut out = Vec::new();
    let opts = recv_with(idle_only(5000));
    p.feed(b"abc", 1000, &opts, &mut out);
    assert!(out.is_empty());
    // 规则变更：残余按旧规则收成一帧，避免被新规则吞掉
    let next = recv_with(custom_only("AA", "", FrameInclude::Both));
    p.apply_options(&next, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "abc");
    // 规则没变：不再补发
    let mut more = Vec::new();
    assert_eq!(p.apply_options(&next, &mut more), 0);
    assert!(more.is_empty());
}

#[test]
fn to_hex_and_decode_helpers() {
    assert_eq!(to_hex(&[0xAA, 0x05]), "AA 05");
    assert_eq!(to_hex(&[]), "");
    assert_eq!(decode_bytes(&[0xD6, 0xD0], "GBK"), "中");
    assert_eq!(decode_bytes(&[0x41, 0xFF], "ascii"), "A·");
    assert_eq!(decode_bytes("中".as_bytes(), "UTF-8"), "中");
}

// ── 环回自测（移植自 Tauri2/src-tauri/src/tests.rs）──────────────────────

#[test]
fn tcp_server_accepts_multiple_clients() {
    let reg = Registry::new();
    let (notifier, rx) = test_notifier();

    let info = reg
        .open_net("s1", &net_cfg(NetMode::TcpServer, "127.0.0.1", 0), notifier)
        .unwrap();
    assert!(info.waiting, "服务端初始应处于监听中");
    let port = local_port(&info);

    let c1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(
        recv_event(&rx, "第一个客户端接入"),
        CoreEvent::Opened { .. }
    ));

    // 第二个客户端：监听线程必须仍然活着（回归 H1）
    let c2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(
        recv_event(&rx, "第二个客户端接入"),
        CoreEvent::Opened { .. }
    ));

    let mut c3 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(
        recv_event(&rx, "第三个客户端接入"),
        CoreEvent::Opened { .. }
    ));

    // 数据应从最新客户端到达
    c3.write_all(b"hi").unwrap();
    assert_eq!(rx_text(&rx, "接收数据"), "hi");

    drop(c1);
    drop(c2);

    // 关闭会话后监听停止，新连接不再被接受
    reg.close("s1");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_err(),
        "关闭后端口应不再监听"
    );
}

#[test]
fn tcp_server_returns_to_waiting_after_client_leaves() {
    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    let info = reg
        .open_net("s1", &net_cfg(NetMode::TcpServer, "127.0.0.1", 0), notifier)
        .unwrap();
    let port = local_port(&info);

    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(
        recv_event(&rx, "客户端接入"),
        CoreEvent::Opened { .. }
    ));

    drop(client);
    match recv_event(&rx, "退回监听中") {
        CoreEvent::Waiting { info, .. } => assert!(info.waiting),
        other => panic!("期望 Waiting，实际 {other:?}"),
    }

    // 回到监听中后仍可再次接入
    let _again = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(
        recv_event(&rx, "再次接入"),
        CoreEvent::Opened { .. }
    ));

    reg.close("s1");
}

#[test]
fn tcp_client_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    let info = reg
        .open_net(
            "s1",
            &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
            notifier,
        )
        .unwrap();
    assert!(!info.waiting);
    assert_eq!(info.kind, "tcp-client");

    let (mut server_side, _) = listener.accept().unwrap();
    server_side
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();

    server_side.write_all(b"ping").unwrap();
    assert_eq!(rx_text(&rx, "接收数据"), "ping");

    assert_eq!(reg.send("s1", b"pong").unwrap(), 4);
    let mut buf = [0u8; 4];
    server_side.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");

    reg.close("s1");
}

#[test]
fn tcp_client_passive_close_clears_session_info() {
    // 回归：对端关闭导致 tcp-client 被动断开时，必须同步清空 info，
    // 否则退出检查 open_count 仍按 info.is_some() 把它算作未关闭接口。
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    reg.open_net(
        "s1",
        &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
        notifier,
    )
    .unwrap();
    let (server_side, _) = listener.accept().unwrap();

    assert!(reg.status("s1").is_some(), "连接建立后 info 应置位");
    assert_eq!(reg.open_count(), 1);

    drop(server_side); // 对端主动关闭
    assert!(matches!(
        recv_event(&rx, "被动断开"),
        CoreEvent::Closed { .. }
    ));

    assert!(
        reg.status("s1").is_none(),
        "被动断开后 info 应清空，否则退出检查会误判"
    );
    assert_eq!(reg.open_count(), 0);
}

#[test]
fn udp_loopback_and_reply_to_source() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let peer_port = peer.local_addr().unwrap().port();

    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    let info = reg
        .open_net(
            "s1",
            &net_cfg(NetMode::Udp, "127.0.0.1", peer_port),
            notifier,
        )
        .unwrap();
    // 端口填 0 时必须回显真实端口（回归 M7）
    assert_ne!(local_port(&info), 0);
    let local = ("127.0.0.1", local_port(&info));

    peer.send_to(b"udp-in", local).unwrap();
    assert_eq!(rx_text(&rx, "UDP 接收"), "udp-in");

    // 默认发往配置的对端
    assert_eq!(reg.send("s1", b"udp-out").unwrap(), 7);
    let mut buf = [0u8; 16];
    let (n, _) = peer.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"udp-out");

    reg.close("s1");

    // replyToSource：数据回到最近一次发包的来源，而不是配置的对端
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let (notifier2, rx2) = test_notifier();
    let mut cfg = net_cfg(NetMode::Udp, "127.0.0.1", peer_port);
    cfg.reply_to_source = true;
    let info2 = reg.open_net("s2", &cfg, notifier2).unwrap();
    let local2 = ("127.0.0.1", local_port(&info2));

    other.send_to(b"from-other", local2).unwrap();
    assert_eq!(rx_text(&rx2, "UDP 接收"), "from-other");
    assert_eq!(reg.send("s2", b"reply").unwrap(), 5);
    let (n, _) = other.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"reply");

    reg.close("s2");
}

#[test]
fn tcp_client_binds_requested_local_port() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // 先占一个端口再释放，确保它当前空闲
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let want = probe.local_addr().unwrap().port();
    drop(probe);

    let reg = Registry::new();
    let (notifier, _rx) = test_notifier();
    let mut cfg = net_cfg(NetMode::TcpClient, "127.0.0.1", port);
    cfg.local_host = "127.0.0.1".into();
    cfg.local_port = want;
    let info = reg.open_net("s1", &cfg, notifier).unwrap();

    assert!(
        info.local
            .as_deref()
            .unwrap_or("")
            .ends_with(&format!(":{want}")),
        "本地端口应为 {want}，实际 {:?}",
        info.local
    );
    // 对端确实看到了来自该端口的连接
    let (_, peer) = listener.accept().unwrap();
    assert_eq!(peer.port(), want);

    reg.close("s1");
}

#[test]
fn local_bind_addr_defaults_by_family() {
    let v4: SocketAddr = "1.2.3.4:80".parse().unwrap();
    let v6: SocketAddr = "[::1]:80".parse().unwrap();
    assert_eq!(
        local_bind_addr(&v4, "", 0).unwrap(),
        "0.0.0.0:0".parse::<SocketAddr>().unwrap()
    );
    assert_eq!(
        local_bind_addr(&v6, "", 0).unwrap(),
        "[::]:0".parse::<SocketAddr>().unwrap()
    );
    assert_eq!(
        local_bind_addr(&v4, "127.0.0.1", 5000).unwrap(),
        "127.0.0.1:5000".parse::<SocketAddr>().unwrap()
    );
    // 地址族不一致必须报错，而不是悄悄连上
    assert!(local_bind_addr(&v4, "::1", 0).is_err());
}

#[test]
fn send_rejected_while_server_waiting() {
    let reg = Registry::new();
    let (notifier, _rx) = test_notifier();
    reg.open_net("s1", &net_cfg(NetMode::TcpServer, "127.0.0.1", 0), notifier)
        .unwrap();
    let err = reg.send("s1", b"x").unwrap_err();
    assert!(err.contains("客户端"), "实际错误: {err}");
    reg.close("s1");
}

#[test]
fn send_without_connection_reports_not_connected() {
    let reg = Registry::new();
    assert!(reg.send("nope", b"x").unwrap_err().contains("连接"));
}

#[test]
fn sessions_are_independent() {
    let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let p2 = l2.local_addr().unwrap().port();

    let reg = Registry::new();
    let (na, ra) = test_notifier();
    let (nb, rb) = test_notifier();
    reg.open_net("a", &net_cfg(NetMode::TcpClient, "127.0.0.1", p1), na)
        .unwrap();
    reg.open_net("b", &net_cfg(NetMode::TcpClient, "127.0.0.1", p2), nb)
        .unwrap();

    let (mut s1, _) = l1.accept().unwrap();
    let (mut s2, _) = l2.accept().unwrap();
    s1.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    s2.set_read_timeout(Some(Duration::from_secs(3))).unwrap();

    s1.write_all(b"aaa").unwrap();
    s2.write_all(b"bbb").unwrap();
    assert_eq!(rx_text(&ra, "会话 A 接收"), "aaa");
    assert_eq!(rx_text(&rb, "会话 B 接收"), "bbb");

    // 关闭 A，B 仍可收发
    reg.close("a");
    assert_eq!(reg.send("b", b"pong").unwrap(), 4);
    let mut buf = [0u8; 4];
    s2.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");

    reg.close("b");
}

#[test]
fn drop_session_releases_everything() {
    let reg = Registry::new();
    let (notifier, _rx) = test_notifier();
    reg.open_net("s1", &net_cfg(NetMode::TcpServer, "127.0.0.1", 0), notifier)
        .unwrap();
    assert_eq!(reg.open_count(), 1);
    reg.drop_session("s1");
    assert_eq!(reg.open_count(), 0);
    assert!(reg.status("s1").is_none());
}

/// Windows 的 COM 句柄不支持 FlushFileBuffers（ERROR_INVALID_FUNCTION = 1）。
/// 回归：写入成功、仅 flush 失败时，发送必须算成功。
struct FlushBroken {
    written: Vec<u8>,
}

impl Write for FlushBroken {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(1))
    }
}

/// 把写入落到外部缓冲区，便于断言实际发出的字节
struct StoreProbe(Arc<Mutex<FlushBroken>>);

impl Write for StoreProbe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock_ok().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock_ok().flush()
    }
}

#[test]
fn flush_failure_is_not_a_send_failure() {
    let session: SharedSession = Arc::new(Mutex::new(SessionState::default()));
    let store = Arc::new(Mutex::new(FlushBroken {
        written: Vec::new(),
    }));
    {
        let mut s = session.lock_ok();
        s.writer = Some(Arc::new(Mutex::new(
            Box::new(StoreProbe(store.clone())) as Box<dyn Write + Send>
        )));
        s.info = Some(ConnInfo {
            kind: "serial".into(),
            label: "test".into(),
            waiting: false,
            local: None,
        });
    }

    assert_eq!(
        crate::io::send_core(&session, b"AT\r\n".to_vec()).unwrap(),
        4
    );
    assert_eq!(store.lock_ok().written.as_slice(), b"AT\r\n".as_slice());
}

#[test]
fn paused_session_stages_bytes_and_resume_replays_lines_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    reg.open_net(
        "s1",
        &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
        notifier,
    )
    .unwrap();
    let (mut server_side, _) = listener.accept().unwrap();
    reg.set_recv_options("s1", no_rules());

    reg.set_paused("s1", true);
    server_side.write_all(b"hello").unwrap();
    let batch = expect_empty_rx(&rx, "暂停期间的数据");
    assert!(batch.lines.is_empty(), "暂停期间不立即投递日志行");
    assert_eq!(batch.bytes, 5);
    wait_until(|| reg.pending_count("s1") == 1);

    reg.set_paused("s1", false);
    let resumed = expect_rx(&rx, "恢复后补发的数据");
    assert_eq!(resumed.bytes, 0, "原始字节已在接收批次计数，不重复累计");
    assert_eq!(resumed.lines.len(), 1);
    assert_eq!(resumed.lines[0].text, "hello");
    assert_eq!(reg.pending_count("s1"), 0);

    // 恢复后的新数据照常即时投递；无断帧时续写同一 id，整行覆盖为最新内容。
    server_side.write_all(b"world").unwrap();
    let batch = expect_rx(&rx, "恢复后的数据");
    assert_eq!(batch.bytes, 5);
    assert_eq!(batch.lines.len(), 1);
    assert_eq!(batch.lines[0].id, resumed.lines[0].id);
    assert_eq!(batch.lines[0].text, "helloworld");

    reg.close("s1");
}

#[test]
fn clear_pending_discards_paused_network_lines() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    reg.open_net(
        "s1",
        &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
        notifier,
    )
    .unwrap();
    let (mut server_side, _) = listener.accept().unwrap();

    reg.set_paused("s1", true);
    server_side.write_all(b"discard me").unwrap();
    let _ = expect_empty_rx(&rx, "暂停期间的字节通知");
    wait_until(|| reg.pending_count("s1") == 1);
    reg.clear_pending("s1");
    reg.set_paused("s1", false);
    // 清空丢弃的是待显示行；暂停期间已采集的原始记录（raw）仍可能作为批次到达，
    // 但不允许再携带旧行（lines 必须为空）。
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::Rx(batch) = ev {
            assert!(batch.lines.is_empty(), "清空后恢复不应补发旧行");
        }
    }

    reg.close("s1");
}

#[test]
fn clear_pending_then_waits_for_in_flight_rx_delivery() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reg = Arc::new(Registry::new());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let first_rx = AtomicBool::new(true);
    let notifier: Notifier = Arc::new(move |ev| {
        if matches!(ev, CoreEvent::Rx(_)) && first_rx.swap(false, Ordering::AcqRel) {
            let _ = entered_tx.send(());
            let _ = release_rx.lock_ok().recv();
        }
    });
    reg.open_net(
        "s1",
        &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
        notifier,
    )
    .unwrap();
    let (mut server_side, _) = listener.accept().unwrap();
    reg.set_recv_options("s1", no_rules());
    reg.set_paused("s1", true);

    server_side.write_all(b"old batch").unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("RX 投递应已进入 notifier");

    let reg_clear = reg.clone();
    let (started_tx, started_rx) = mpsc::channel();
    let clear = std::thread::spawn(move || {
        let mut ran = false;
        let _ = started_tx.send(());
        reg_clear.clear_pending_then("s1", || ran = true);
        ran
    });
    started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !clear.is_finished(),
        "notifier 仍在 RX 顺序锁内时，清屏不能提前执行"
    );
    release_tx.send(()).unwrap();
    assert!(clear.join().unwrap(), "释放投递后清理应完成");
    reg.close("s1");
}

#[test]
fn close_flushes_unframed_residue() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let reg = Registry::new();
    let (notifier, rx) = test_notifier();
    reg.open_net(
        "s1",
        &net_cfg(NetMode::TcpClient, "127.0.0.1", port),
        notifier,
    )
    .unwrap();
    let (mut server_side, _) = listener.accept().unwrap();

    reg.set_recv_options("s1", recv_with(idle_only(5000)));
    server_side.write_all(b"tail").unwrap();
    // 规则未命中，先消费掉可能到达的空批次
    let _ = rx.recv_timeout(Duration::from_millis(300));

    reg.close("s1");
    let mut text = String::new();
    while let Ok(CoreEvent::Rx(b)) = rx.recv_timeout(Duration::from_millis(500)) {
        if let Some(l) = b.lines.last() {
            text = l.text.clone();
        }
    }
    assert_eq!(text, "tail", "关闭连接时应把残余字节收成一帧");
}

// ── 编码 ────────────────────────────────────────────────────────────────

#[test]
fn encode_never_emits_numeric_character_references() {
    // 回归 H4：无法映射的字符不能变成 "&#NNNN;"
    assert_eq!(Registry::encode_text("中A", "ascii").unwrap(), b"?A");
    assert_eq!(
        Registry::encode_text("中", "gbk").unwrap(),
        vec![0xD6, 0xD0]
    );
    assert_eq!(Registry::encode_text("😀", "gbk").unwrap(), vec![b'?']);
    assert_eq!(
        Registry::encode_text("中😀", "gbk").unwrap(),
        vec![0xD6, 0xD0, b'?']
    );
    assert_eq!(
        Registry::encode_text("中", "utf-8").unwrap(),
        "中".as_bytes().to_vec()
    );
}

#[test]
fn encode_is_case_insensitive_and_covers_common_encodings() {
    assert_eq!(
        Registry::encode_text("中", "UTF-8").unwrap(),
        "中".as_bytes()
    );
    assert_eq!(
        Registry::encode_text("中", "GBK").unwrap(),
        vec![0xD6, 0xD0]
    );
    // GB18030 是 GBK 的超集
    assert_eq!(
        Registry::encode_text("中", "GB18030").unwrap(),
        vec![0xD6, 0xD0]
    );
    // encoding_rs 的 UTF-16LE 是只解码编码，这里必须真的按 16-bit 码元发出
    assert_eq!(
        Registry::encode_text("A", "UTF-16LE").unwrap(),
        vec![b'A', 0x00]
    );
    assert_eq!(
        Registry::encode_text("A", "UTF-16BE").unwrap(),
        vec![0x00, b'A']
    );
    assert!(Registry::encode_text("x", "no-such-encoding").is_err());
}

// ── 配置与持久化 ────────────────────────────────────────────────────────

#[test]
fn config_missing_fields_fall_back_to_defaults() {
    let cfg = crate::config::parse_config(r#"{"settings":{"logDir":"D:/logs"}}"#);
    assert_eq!(cfg.settings.log_dir, "D:/logs");
    // 缺失字段回退默认值
    assert_eq!(cfg.settings.log_max_lines, 3000);
    assert_eq!(cfg.settings.side_w, 196.0);
    assert!(cfg.commands.is_empty());
    // 完全损坏的 JSON 也只是回退默认值，不能 panic
    let broken = crate::config::parse_config("{ not json");
    assert_eq!(broken.settings.log_max_lines, 3000);
}

#[test]
fn config_migrates_partial_shortcuts_and_legacy_invis_colors() {
    let cfg = crate::config::parse_config(
        r##"{
            "settings": {
                "shortcuts": {"newSession": ""},
                "invisTagFg": "#123456",
                "invisTagBg": "#654321",
                "lfFg": "#abcdef"
            }
        }"##,
    );
    assert_eq!(
        cfg.settings
            .shortcuts
            .get(&crate::types::ShortcutId::NewSession)
            .unwrap(),
        "",
        "显式清空的快捷键不能被默认值覆盖"
    );
    assert_eq!(
        cfg.settings
            .shortcuts
            .get(&crate::types::ShortcutId::ClearLog)
            .unwrap(),
        "Ctrl+L"
    );
    assert_eq!(cfg.settings.lf_fg, "#abcdef", "显式 LF 前景保持不变");
    assert_eq!(cfg.settings.cr_fg, "#123456");
    assert_eq!(cfg.settings.lf_bg, "#654321");
    assert_eq!(cfg.settings.cr_bg, "#654321");
}

#[test]
fn config_file_format_matches_tauri2() {
    let cfg = AppConfig::default();
    let json = serde_json::to_value(&cfg).unwrap();
    // 顶层结构：commands + settings（Tauri2 写的就是这两个键）
    assert!(json.get("commands").is_some());
    assert!(json.get("settings").is_some());
    let s = json.get("settings").unwrap();
    for key in [
        "sideCollapsed",
        "logDir",
        "recordDir",
        "logMaxLines",
        "shortcuts",
        "sessions",
        "activeIndex",
        "ctlH",
    ] {
        assert!(s.get(key).is_some(), "缺少字段 {key}");
    }
    // 旧配置里的未知字段不能导致解析失败
    let with_unknown = r#"{"settings":{"unknownLegacyKey":1,"logMaxLines":10}}"#;
    let parsed = crate::config::parse_config(with_unknown);
    assert_eq!(parsed.settings.log_max_lines, 10);
}

#[test]
fn config_round_trip_through_atomic_write() {
    let dir = temp_dir("config");
    let path = dir.join("serialtools.json");
    let mut cfg = AppConfig::default();
    cfg.settings.log_dir = dir.to_string_lossy().into_owned();
    cfg.settings.log_max_lines = 1234;
    let json = serde_json::to_string_pretty(&cfg).unwrap();
    crate::config::write_atomic(&path, &json).unwrap();
    assert!(
        !path.with_extension("json.tmp").exists(),
        "临时文件应已改名"
    );

    let back = crate::config::parse_config(&std::fs::read_to_string(&path).unwrap());
    assert_eq!(back.settings.log_dir, cfg.settings.log_dir);
    assert_eq!(back.settings.log_max_lines, 1234);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_snapshot_round_trip_keeps_persistent_fields() {
    let mut s = Session::default();
    s.id = "s1".into();
    s.name = "COM3".into();
    s.params.serial = SerialParams {
        port: "COM3".into(),
        baud: "115200".into(),
        data_bits: "8".into(),
        parity: "none".into(),
        stop_bits: "1".into(),
        flow: "none".into(),
    };
    s.draft = "AT".into();
    s.recv.encoding = "GBK".into();

    let snap = SessionSnapshot::from_session(&s);
    let json = serde_json::to_string(&snap).unwrap();
    let back: SessionSnapshot = serde_json::from_str(&json).unwrap();
    let restored = back.into_session("s1".into());

    assert_eq!(restored.params.serial.port, "COM3");
    assert_eq!(restored.draft, "AT");
    assert_eq!(restored.recv.encoding, "GBK");
    // 运行时状态重置
    assert_eq!(restored.rx, 0);
    assert_eq!(restored.pending_count, 0);

    // 快照嵌进 Settings 后仍能往返
    let mut settings = Settings::default();
    settings.sessions = vec![SessionSnapshot::from_session(&s)];
    let text = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(back.sessions.len(), 1);
    assert_eq!(back.sessions[0].name, "COM3");
}

// ── 日志落盘与历史文件 ──────────────────────────────────────────────────

#[test]
fn safe_stamp_replaces_illegal_filename_chars() {
    assert_eq!(
        logfile::safe_stamp("2026-12-12 13:35:07.123"),
        "2026-12-12-13-35-07.123"
    );
    assert_eq!(
        logfile::safe_stamp("a/b\\c:d*e?f\"g<h>i|j"),
        "a-b-c-d-e-f-g-h-i-j"
    );
}

#[test]
fn history_delete_rejects_paths_outside_log_dirs() {
    let base = temp_dir("history");
    let logs = base.join("logs");
    let records = base.join("records");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&records).unwrap();
    let inside = logs.join("auto-1.log");
    std::fs::write(&inside, b"x").unwrap();
    let outside = base.join("secret.txt");
    std::fs::write(&outside, b"x").unwrap();

    let dirs = [logs.clone(), records.clone()];
    assert!(logfile::ensure_history_file(inside.to_str().unwrap(), &dirs).is_ok());
    // 目录外一律拒绝
    assert!(logfile::ensure_history_file(outside.to_str().unwrap(), &dirs).is_err());
    // 目录穿越（logs/../secret.txt）规范化后仍在目录外，必须拒绝
    let traversal = logs.join("..").join("secret.txt");
    assert!(logfile::ensure_history_file(traversal.to_str().unwrap(), &dirs).is_err());
    // 不存在的路径
    assert!(logfile::ensure_history_file(base.join("nope.log").to_str().unwrap(), &dirs).is_err());

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn session_log_writes_auto_and_record_files() {
    let base = temp_dir("sessionlog");
    let auto = base.join("auto.log");
    let rec = base.join("rec.log");
    let mut entry = logfile::SessionLog::default();
    entry.auto = Some(logfile::open_append(&auto).unwrap());
    entry.auto_path = Some(auto.clone());
    entry.record = Some(logfile::open_append(&rec).unwrap());
    entry.record_path = Some(rec.clone());

    logfile::append_text(&mut entry, "hello\r\n").unwrap();
    drop(entry);

    assert_eq!(std::fs::read_to_string(&auto).unwrap(), "hello\r\n");
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), "hello\r\n");

    // 追加模式：再次打开不会截断
    let mut again = logfile::SessionLog::default();
    again.auto = Some(logfile::open_append(&auto).unwrap());
    logfile::append_text(&mut again, "more").unwrap();
    drop(again);
    assert_eq!(std::fs::read_to_string(&auto).unwrap(), "hello\r\nmore");

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn app_data_dir_is_serialtools_under_appdata() {
    let dir = Registry::app_data_dir().unwrap();
    assert_eq!(
        dir.file_name().map(|n| n.to_string_lossy().into_owned()),
        Some("SerialTools".to_string())
    );
}

#[test]
fn default_log_path_contains_stamp() {
    let reg = Registry::new();
    let p = reg.default_log_path("2026-12-12 13:35:07");
    assert!(
        p.ends_with("serial-log-2026-12-12-13-35-07.txt"),
        "实际 {p}"
    );
    assert!(reg.default_log_path("").ends_with("serial-log.txt"));
}
