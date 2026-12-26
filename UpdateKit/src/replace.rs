//! 单文件 exe 的安全替换：预检 → 同目录暂存 → 原子替换 → 启动新版本。
//!
//! 设计约定：**替换助手启动之后不再兜底**。
//! - 不做 `.old` 备份、不做自动回滚、不弹 PowerShell / WScript 弹窗、不写失败标记；
//! - 替换前先把新 exe 暂存到目标同目录的 `target.exe.new`，再原子替换，
//!   因此替换失败时旧 `target.exe` 保持完整，用户双击旧 exe 仍可继续使用。

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

/// 替换前预检（此时应用仍存活，失败可以直接在应用内报错并保留当前运行）。
///
/// 检查：
/// 1. 新 exe 存在且非空
/// 2. 目标目录存在且可写（试写并删除探测文件）
/// 3. 新 exe 与目标 exe 不是同一路径
pub fn preflight_replace(target_exe: &Path, new_exe: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(new_exe)
        .map_err(|e| format!("更新文件不存在或无法读取：{}（{e}）", new_exe.display()))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("更新文件为空或不是有效文件：{}", new_exe.display()));
    }
    if target_exe == new_exe {
        return Err("更新文件与当前程序路径相同".to_string());
    }
    let parent = target_exe
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "无法确定当前程序所在目录".to_string())?;
    if !parent.is_dir() {
        return Err(format!("当前程序所在目录不存在：{}", parent.display()));
    }
    let probe = parent.join(format!(
        ".{}-update-probe-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let created = OpenOptions::new().write(true).create_new(true).open(&probe);
    match created {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!(
            "当前程序所在目录不可写：{}（{e}）。请检查目录权限，或把程序放到可写目录后重试。",
            parent.display()
        )),
    }
}

/// 预检当前运行程序与给定新 exe。
pub fn preflight_replace_current(new_exe: &Path) -> Result<(), String> {
    let target = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
    preflight_replace(&target, new_exe)
}

/// PowerShell 替换脚本：等待旧进程退出 → 同目录暂存 → 原子替换 → 启动新版本。
/// 任一环节失败都静默退出（旧目标文件保持完整）。
fn build_replace_script(pid: u32, target: &Path, source: &Path) -> String {
    let ps_quote = |p: &Path| -> String { format!("'{}'", p.to_string_lossy().replace('\'', "''")) };
    format!(
        r#"$ErrorActionPreference = 'Stop'
$oldPid = {pid}
$target = {target}
$source = {source}
$stage = "$target.new"

# 1. 等旧进程退出（最多 20 秒）
$deadline = (Get-Date).AddSeconds(20)
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 100
}}

# 2. 同目录暂存新版本：失败时旧 target 不受影响
try {{
    if (Test-Path -LiteralPath $stage) {{ Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue }}
    Copy-Item -LiteralPath $source -Destination $stage -Force -ErrorAction Stop
}} catch {{
    Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
    exit 0
}}

# 3. 原子替换：失败时旧 target 仍完整
$replaced = $false
for ($i = 0; $i -lt 25; $i++) {{
    try {{
        if (Test-Path -LiteralPath $target) {{
            [System.IO.File]::Replace($stage, $target, $null)
        }} else {{
            Move-Item -LiteralPath $stage -Destination $target -Force -ErrorAction Stop
        }}
        $replaced = $true
        break
    }} catch {{
        Start-Sleep -Milliseconds 200
    }}
}}

if (-not $replaced) {{
    Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
    exit 0
}}

# 4. 启动新版本；启动失败也不再兜底
try {{
    Start-Process -FilePath $target -WorkingDirectory (Split-Path -Parent $target)
}} catch {{}}
Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
"#,
        target = ps_quote(target),
        source = ps_quote(source),
    )
}

/// 启动极简替换助手并立即返回；调用方随后应立刻退出当前进程。
#[cfg(windows)]
pub fn apply_update_and_restart(new_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let target = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
    // 助手启动前再检查一次新文件，避免明显无效时白白退出
    let meta = std::fs::metadata(new_exe)
        .map_err(|e| format!("更新文件不存在或无法读取：{}（{e}）", new_exe.display()))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("更新文件为空或不是有效文件".to_string());
    }
    if target == new_exe {
        return Err("更新文件与当前程序路径相同".to_string());
    }
    let script_body = build_replace_script(std::process::id(), &target, new_exe);
    let script_path: PathBuf =
        std::env::temp_dir().join(format!("serialtools-update-{}.ps1", std::process::id()));
    let mut bytes = Vec::with_capacity(script_body.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(script_body.as_bytes());
    std::fs::write(&script_path, bytes).map_err(|e| format!("写入更新脚本失败：{e}"))?;

    let spawned = Command::new("powershell.exe")
        .arg("-NoProfile")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-File")
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(e) = spawned {
        let _ = std::fs::remove_file(&script_path);
        return Err(format!("启动更新替换助手失败：{e}"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn apply_update_and_restart(_new_exe: &Path) -> Result<(), String> {
    Err("自动替换重启仅支持 Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "serialtools-replace-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn preflight_checks_new_file_and_writable_target_dir() {
        let dir = temp_dir("preflight");
        let target = dir.join("app.exe");
        std::fs::write(&target, b"old").unwrap();

        // 新文件不存在
        let err = preflight_replace(&target, &dir.join("missing.exe")).unwrap_err();
        assert!(err.contains("不存在"), "{err}");

        // 新文件为空
        let empty = dir.join("empty.exe");
        std::fs::write(&empty, b"").unwrap();
        let err = preflight_replace(&target, &empty).unwrap_err();
        assert!(err.contains("为空"), "{err}");

        // 同一路径
        let err = preflight_replace(&target, &target).unwrap_err();
        assert!(err.contains("相同"), "{err}");

        // 同目录可写：通过，且探测文件已清理
        let new_exe = dir.join("new.exe");
        std::fs::write(&new_exe, b"new").unwrap();
        preflight_replace(&target, &new_exe).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("update-probe"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_script_is_minimal_no_backup_rollback_or_popup() {
        let script = build_replace_script(
            1234,
            Path::new(r"C:\Apps\Demo App\demo.exe"),
            Path::new(r"C:\Cache\demo-new.exe"),
        );
        assert!(script.contains("$oldPid = 1234"));
        assert!(script.contains(r"$target = 'C:\Apps\Demo App\demo.exe'"));
        assert!(script.contains(r#"$stage = "$target.new""#));
        assert!(script.contains("[System.IO.File]::Replace"));
        assert!(script.contains("Start-Process -FilePath $target"));
        // 已确定的简化方案：不再有备份、回滚、弹窗
        assert!(!script.contains(".old"), "不应再备份 .old");
        assert!(!script.to_ascii_lowercase().contains("popup"));
        assert!(!script.contains("WScript"));
        assert!(!script.contains("rollback"));
    }

    #[test]
    fn replace_script_escapes_single_quotes() {
        let script = build_replace_script(1, Path::new(r"C:\O'Brien\a.exe"), Path::new(r"C:\x\b.exe"));
        assert!(script.contains(r"'C:\O''Brien\a.exe'"));
    }
}
