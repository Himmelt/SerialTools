//! 把 `assets/icon.ico` 嵌进可执行文件（资源管理器 / 任务栏显示的应用图标）。
//!
//! 用 Windows SDK 的 `rc.exe` 现场编译一个 `IDI_ICON1` 资源，再作为链接参数加给 bin。
//! 找不到 `rc.exe` 时只打印提示、不报错：图标缺失不应该让构建失败。

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // GPUI 的视图树在 debug 构建下栈帧非常大（未优化内联的布局/元素构建），
    // Windows 默认 1MB 主线程栈在打开更新中心这类复杂弹窗时会触发 STATUS_STACK_OVERFLOW；
    // 显式把主线程栈扩大到 8MB。
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    if let Err(e) = embed_icon() {
        println!("cargo:warning=跳过 exe 图标：{e}");
    }
}

fn embed_icon() -> Result<(), String> {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let icon = manifest.join("assets").join("icon.ico");
    if !icon.is_file() {
        return Err(format!("未找到 {}", icon.display()));
    }
    let rc = find_rc().ok_or("未找到 SDK 的 rc.exe（先装配 MSVC 环境）")?;

    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let script = out.join("app-icon.rc");
    // rc 的字符串按 C 转义解析，反斜杠必须成对写（`\a`、`\i` 会被吃掉）
    let text = format!(
        "1 ICON \"{}\"\n",
        icon.display().to_string().replace('\\', "\\\\")
    );
    std::fs::write(&script, text).map_err(|e| e.to_string())?;

    let res = out.join("app-icon.res");
    let status = Command::new(&rc)
        .arg("/nologo")
        .arg(format!("/fo{}", res.display()))
        .arg(&script)
        .status()
        .map_err(|e| format!("调用 rc.exe 失败：{e}"))?;
    if !status.success() || !res.is_file() {
        return Err(format!("rc.exe 退出码 {status}"));
    }

    println!("cargo:rustc-link-arg-bins={}", res.display());
    Ok(())
}

/// 优先 PATH 里的 `rc.exe`，否则在 Windows Kits 里挑版本号最高的一份。
fn find_rc() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for entry in std::fs::read_dir(kits).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().to_string();
        let version: Option<Vec<u64>> = name
            .split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect();
        let Some(version) = version else { continue };
        let candidate = entry.path().join("x64").join("rc.exe");
        if candidate.is_file() && best.as_ref().is_none_or(|(v, _)| version > *v) {
            best = Some((version, candidate));
        }
    }
    best.map(|(_, path)| path)
}
