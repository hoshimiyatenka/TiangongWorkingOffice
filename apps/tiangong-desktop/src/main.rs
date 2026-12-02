//! 天工 Office 桌面程序。
//!
//! 这是一个很薄的窗口层：标签栏、工具栏、文本面板和状态栏都由
//! `tiangong-app` 的状态决定，它负责的只有绘制、按键转发和平台文本输入契约。
//! 所有「能不能改」「改了会不会存得下去」的判断都在那个不依赖 GUI 的 crate 里，
//! 因此可以在没有窗口的情况下被测试。
//!
//! 用法：`tiangong-office [文件]`。不带参数时窗口打开为空，按 Ctrl+O 选择文件。
//!
//! 这个 crate 不在根工作区里：GPUI 会带进约 700 个依赖包，其中若干使用
//! MPL-2.0 与 BSD 许可，而根 `deny.toml` 的许可清单刻意没有放它们。

mod desktop;
mod dialog;
mod editor;
mod keys;

use gpui::{
    App, AppContext as _, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};

use crate::desktop::Desktop;

fn main() {
    let path = std::env::args().nth(1).map(std::path::PathBuf::from);
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1080.0), px(760.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("天工 Office".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_window, cx| cx.new(|cx| Desktop::new(path.clone(), cx)),
        )
        .expect("the window opens");
        cx.activate(true);
    });
}
