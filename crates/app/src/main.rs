#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod commands;
mod copper;
mod doc;
mod gpu;
mod intro;
#[cfg(target_os = "linux")]
mod linux;
mod look;
#[cfg(target_os = "macos")]
mod mac;
mod panels;
mod parts;
#[cfg(feature = "script")]
mod script;
mod settings;
mod toolbar;

use eframe::egui;

fn main() -> eframe::Result {
    // `gerber-viewer <original> [<changed>]`, or any number of files of one package.
    // Finder adds an argument of its own when it starts a program.
    let files = std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("-psn_"));
    let files: Vec<std::path::PathBuf> = files.map(Into::into).collect();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Gerber viewer")
        .with_inner_size([1440.0, 880.0])
        .with_min_inner_size([960.0, 600.0]);
    // The tabs share the title bar with the window buttons.
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    // The desktop finds the icon and the name by this. It is the name of the .desktop file.
    #[cfg(target_os = "linux")]
    let viewport = viewport.with_app_id("io.github.kamtar.gerber-viewer");
    // An app on a Mac brings its icon in the right shape and all sizes; an empty one leaves it alone.
    let icon = include_bytes!("../assets/icon.png");
    let bundled = cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
    let icon = if bundled { Default::default() } else { eframe::icon_data::from_png_bytes(icon).unwrap_or_default() };
    let viewport = viewport.with_icon(icon);
    let options = eframe::NativeOptions {
        viewport,
        multisampling: gpu::SAMPLES,
        // Tests must not touch the user's settings.
        #[cfg(feature = "script")]
        persistence_path: std::env::var_os("FABVIEW_STORE").map(Into::into),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    mac::prepare();
    eframe::run_native(
        "Gerber viewer",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, files)?))),
    )
}
