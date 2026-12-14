//! GPUI 外壳入口。
//!
//! 装配顺序：初始化平台 → 读配置 → 应用主题 → 建窗口。
//!
//! 窗口内先创建输入控件状态（需要 `Window`），再创建应用模型，最后创建外壳：
//! 外壳把模型、输入状态、标题栏与三栏布局组装在一起，并把数据面接到日志面板。

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use serialtools_core::Registry;

mod components;
mod debug_log;
mod icons;
mod layout;
mod model;
mod theme;
mod title_bar;
mod views;
mod window;

use model::AppModel;
use views::inputs::Inputs;
use window::AppShell;

fn main() {
    debug_log::init();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);

            let registry = Arc::new(Registry::new());
            let config = registry.load_config();
            let settings = config.settings.clone();
            dlog!(
                "配置载入：会话 {} 个，log_max_lines={}，日志字号={}",
                settings.sessions.len(),
                settings.log_max_lines,
                settings.log_font_size
            );

            // 主题必须在 gpui_kit::init 之后应用：init 之前调用 cx.design() 会 panic。
            theme::apply_theme(cx, &settings);

            let options = window::app_window_options_for(cx);

            gpui_kit::open_window(options, cx, move |window, cx| {
                let inputs = Rc::new(Inputs::new(window, cx));
                let model = cx.new(|cx| AppModel::new(registry.clone(), config.clone(), cx));
                cx.new(|cx| AppShell::new(model, inputs, cx))
            })
            .detach();
        });
}
