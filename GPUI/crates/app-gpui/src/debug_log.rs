//! 运行时调试日志（默认关闭）。
//!
//! 用法：设置环境变量 `SERIALTOOLS_DEBUG_LOG`
//! - 未设置：调试构建默认写 `%TEMP%\serialtools-gpui.log`，发布构建关闭
//! - `0`：关闭
//! - `1`：写到 `%TEMP%\serialtools-gpui.log`
//! - 其它非空值：当作日志文件路径
//!
//! 同时安装 panic hook：panic 的位置、消息与强制回溯都追加到同一份日志。
//! 崩溃若是 fail-fast（abort），hook 可能来不及执行，所以关键路径也会主动打点，
//! 日志最后几行就是崩溃前的现场。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static SINK: OnceLock<Option<Mutex<File>>> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();

fn sink() -> &'static Option<Mutex<File>> {
    SINK.get_or_init(|| {
        // 默认关闭；调试构建默认打开（写到 %TEMP%），可显式 `0` 关掉或用非 `1` 值指定路径
        let value = std::env::var("SERIALTOOLS_DEBUG_LOG").unwrap_or_else(|_| {
            if cfg!(debug_assertions) {
                "1".to_string()
            } else {
                String::new()
            }
        });
        if value.is_empty() || value == "0" {
            return None;
        }
        let path = if value == "1" {
            std::env::temp_dir().join("serialtools-gpui.log")
        } else {
            std::path::PathBuf::from(value)
        };
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => {
                eprintln!("[serialtools] 调试日志：{}", path.display());
                Some(Mutex::new(file))
            }
            Err(err) => {
                eprintln!(
                    "[serialtools] 打开调试日志失败（{err}）：{}",
                    path.display()
                );
                None
            }
        }
    })
}

pub fn enabled() -> bool {
    sink().is_some()
}

pub fn logf(args: std::fmt::Arguments<'_>) {
    let Some(file) = sink() else {
        return;
    };
    let start = START.get_or_init(Instant::now);
    let mut guard = match file.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let _ = writeln!(guard, "[{:>9.3}s] {}", start.elapsed().as_secs_f64(), args);
    let _ = guard.flush();
}

/// 初始化：打开日志并安装 panic hook。
pub fn init() {
    if !enabled() {
        return;
    }
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "?".to_string());
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "?".to_string()
        };
        logf(format_args!("PANIC {location}: {message}"));
        let backtrace = std::backtrace::Backtrace::force_capture();
        logf(format_args!("PANIC 回溯：\n{backtrace}"));
    }));
    logf(format_args!(
        "=== 启动 pid={} 版本={} ===",
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    ));
}

/// 条件打点：关闭时只有一次 `OnceLock` 读取。
#[macro_export]
macro_rules! dlog {
    ($($arg:tt)*) => {
        if $crate::debug_log::enabled() {
            $crate::debug_log::logf(format_args!($($arg)*));
        }
    };
}
