//! WebView2 运行时检测（仅 Windows）。
//!
//! Windows 上没有 WebView2 运行时的话，Tauri 连窗口都创建不出来，而 release 版
//! 没有控制台，进程会静默退出。这里在启动前先检测，缺了就弹系统对话框引导安装。
//!
//! 只用了三个 Win32 导出函数，不引入 windows crate（它会给 release 编译增加不少时间）。

use std::ffi::c_void;

type Handle = *mut c_void;

const MB_YESNO: u32 = 0x0000_0004;
const MB_ICONWARNING: u32 = 0x0000_0030;
const MB_SETFOREGROUND: u32 = 0x0001_0000;
const IDYES: i32 = 6;
const SW_SHOWNORMAL: i32 = 1;

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: Handle, text: *const u16, caption: *const u16, utype: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultLocaleName(buffer: *mut u16, len: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: Handle,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> Handle;
}

/// 微软官方下载页实测可用的语言区域，其余区域回退英文。
const LOCALES: &[&str] = &[
    "ar-sa", "bg-bg", "cs-cz", "da-dk", "de-de", "el-gr", "en-us", "es-es", "et-ee", "fi-fi",
    "fr-fr", "he-il", "hi-in", "hr-hr", "hu-hu", "id-id", "it-it", "ja-jp", "ko-kr", "lt-lt",
    "lv-lv", "ms-my", "nb-no", "nl-nl", "pl-pl", "pt-br", "pt-pt", "ro-ro", "ru-ru", "sk-sk",
    "sl-si", "sr-latn-rs", "sv-se", "th-th", "tr-tr", "uk-ua", "vi-vn", "zh-cn", "zh-tw",
];

const TITLE_MISSING: &str = "SerialTools · 缺少 WebView2 运行时";
const TEXT_MISSING: &str = "SerialTools 需要 Microsoft Edge WebView2 运行时才能启动，但当前系统未检测到它。\n\n\
是否打开微软官方下载页面？下载并安装 WebView2 运行时后，重新启动本程序即可正常使用。";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 系统区域设置（用户默认区域），例如 `zh-CN`。
fn system_locale() -> String {
    let mut buffer = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if len > 1 {
        String::from_utf16_lossy(&buffer[..len as usize - 1])
    } else {
        String::new()
    }
}

/// 把区域设置映射成官方下载页里对应的语言路径。
pub fn url_for_locale(locale: &str) -> String {
    let locale = locale.to_lowercase().replace('_', "-");
    let resolved = if LOCALES.contains(&locale.as_str()) {
        locale
    } else {
        // 形如 zh-Hans-CN：去掉脚本子标签再匹配一次。
        let parts: Vec<&str> = locale.split('-').collect();
        let without_script = if parts.len() == 3 {
            format!("{}-{}", parts[0], parts[2])
        } else {
            String::new()
        };
        if LOCALES.contains(&without_script.as_str()) {
            without_script
        } else {
            "en-us".to_string()
        }
    };
    format!("https://developer.microsoft.com/{resolved}/microsoft-edge/webview2/#download-section")
}

fn download_url() -> String {
    url_for_locale(&system_locale())
}

/// 弹「是 / 否」对话框，返回是否点了「是」。
fn prompt(message: &str) -> bool {
    let text = wide(message);
    let caption = wide(TITLE_MISSING);
    let choice = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
    choice == IDYES
}

/// 用系统关联程序打开文件 / URL；没有关联时退回记事本（仅对文件有意义）。
pub fn shell_open(target: &str, fallback_notepad: bool) {
    let verb = wide("open");
    let file = wide(target);
    let h = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW 返回值 > 32 才算成功；没有关联程序时退回 notepad
    if (h as isize) <= 32 && fallback_notepad {
        let exe = wide("notepad.exe");
        let param = wide(target);
        unsafe {
            let _ = ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                exe.as_ptr(),
                param.as_ptr(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

fn open_download_page() {
    shell_open(&download_url(), false);
}

/// 启动前确认运行时可用；缺失时提示并引导下载，返回 false 让调用方退出。
pub fn ensure_runtime() -> bool {
    if tauri::webview_version().is_ok() {
        return true;
    }
    if prompt(TEXT_MISSING) {
        open_download_page();
    }
    false
}

/// 运行时在但窗口仍创建失败时，把错误原文和下载页一起给出来。
pub fn report_startup_failure(detail: &str) {
    let message = format!(
        "SerialTools 启动失败：\n\n{detail}\n\n\
如果问题与 WebView2 运行时有关，可安装后重试。下载页：\n{url}\n\n是否打开该页面？",
        url = download_url()
    );
    if prompt(&message) {
        open_download_page();
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn webview2_download_url_follows_locale() {
        let u = |l: &str| crate::webview2::url_for_locale(l);
        assert!(u("zh-CN").contains("/zh-cn/microsoft-edge/webview2/"));
        assert!(u("zh_CN").contains("/zh-cn/")); // 下划线写法
        assert!(u("zh-Hans-CN").contains("/zh-cn/")); // 三段的脚本子标签
        assert!(u("en-US").contains("/en-us/"));
        assert!(u("xx-YY").contains("/en-us/")); // 未知区域回退英文
        assert!(u("").ends_with("#download-section"));
    }
}
