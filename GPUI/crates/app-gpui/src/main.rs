//! GPUI 外壳入口。
//!
//! 装配顺序：初始化平台 → 读配置 → 应用主题 → 建窗口 → 组装外壳与日志面板。
//!
//! 当前阶段：窗口、标题栏、三栏布局、主题、基础组件与日志面板已就位；
//! 连接参数、发送区、会话列表等区域仍是占位，由后续模块填充。

use std::rc::Rc;

use gpui_kit::*;

use serialtools_core::Registry;

mod components;
mod layout;
mod theme;
mod title_bar;
mod views;
mod window;

use views::LogPanel;
use window::AppShell;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);

            let registry = Rc::new(Registry::new());
            let settings = registry.load_config().settings;

            // 主题必须在 gpui_kit::init 之后应用：init 之前调用 cx.design() 会 panic。
            theme::apply_theme(cx, &settings);

            let options = window::app_window_options_for(cx);

            gpui_kit::open_window(options, cx, move |_window, cx| {
                let log_panel = cx.new(|cx| {
                    let mut panel = LogPanel::with_settings(settings.clone(), cx);
                    // 日志时间戳按本地时区渲染；面板默认按 UTC。
                    panel.set_tz_offset_minutes(
                        jiff::ZonedDateTime::now().offset().seconds() / 60,
                    );
                    panel
                });

                cx.new(|cx| {
                    let reg = registry.clone();
                    let mut shell = AppShell::new(registry.clone(), settings.clone())
                        .on_settings_changed(move |next| {
                            // 布局拖拽 / 折叠后落盘，与 Tauri2 共用同一份配置文件
                            let mut cfg = reg.load_config();
                            cfg.settings = next.clone();
                            let _ = reg.save_config(&cfg);
                        });
                    shell.set_log_panel(log_panel.clone());
                    shell
                })
            })
            .detach();
        });
}
