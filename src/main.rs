// YT Library — a small, modern, cross-platform front-end for yt-dlp.
// Downloads are sorted into one folder per creator; the UI shows everything you've saved.

#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod library;
mod downloader;
mod settings;
mod ui;

fn main() -> eframe::Result {
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([780.0, 500.0])
        .with_title("YT Library");

    // macOS: let the content run under a transparent title bar (traffic lights stay visible).
    // Other platforms keep their normal window frame so the window controls still work.
    if cfg!(target_os = "macos") {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "YT Library",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
