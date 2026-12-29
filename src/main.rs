#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! WeAct Studio PD Power Mini 控制台 —— 原生 Rust 实现（egui）。
//!
//! 用法：
//!   pd-power-mini / pd-power-mini.exe     正常连接真实设备
//!   pd-power-mini --mock                  内置模拟设备，用于演示/无硬件验证
//!   pd-power-mini --port COM10            Windows 启动即连指定串口
//!   pd-power-mini --port /dev/ttyUSB0     Linux/WSL 启动即连指定串口

mod app;
mod catalog;
mod fpk;
mod i18n;
mod link;
mod mock;
mod proto;
mod store;
mod updater;
mod ymodem;

use eframe::egui;

/// 窗口 / 任务栏图标：取站点自带的 512×512 图标，缩到 64×64。
fn load_window_icon() -> Option<egui::IconData> {
    let bytes: &[u8] = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let img = img
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

fn main() -> eframe::Result<()> {
    let mock = std::env::args().any(|a| a == "--mock");
    // 调试/自动化：--port COM28 启动即连接指定串口
    let auto_port = std::env::args()
        .collect::<Vec<_>>()
        .windows(2)
        .find(|w| w[0] == "--port")
        .map(|w| w[1].clone());
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1440.0, 960.0])
        .with_min_inner_size([760.0, 560.0])
        .with_decorations(false)
        .with_title("PD Power Mini 控制台");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "PD Power Mini",
        options,
        Box::new(move |cc| {
            let mut a = app::App::new(cc, mock);
            if let Some(p) = auto_port.clone() {
                a.auto_connect(p);
            }
            Ok(Box::new(a))
        }),
    )
}
