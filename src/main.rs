//! Xvibecode: several folders, their files and their terminals in one window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod arrange;
mod clip;
mod diff;
mod disk;
mod drag;
mod editor;
mod explorer;
mod file_icons;
mod files;
mod find;
mod frame;
mod git;
#[cfg(windows)]
mod graphics;
mod keys;
mod layout;
mod prefs;
mod quick;
mod repos;
mod screen;
mod search;
mod source;
mod terminal;
#[cfg(test)]
mod tests;
mod theme;
mod walk;
mod watch;
mod window;

use std::io::Cursor;
use std::path::PathBuf;

use floem::Application;
use floem::window::{Icon, RgbaIcon, WindowConfig, WindowsCornerPreference};

/// Every argument is a folder to open.
fn main() {
    #[cfg(windows)]
    let opengl = graphics::look_for_opengl();
    let folders: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let prefs = prefs::Prefs::of_this_user();
    theme::register_fonts();
    let mut config = WindowConfig::default()
        .size((1200.0, 780.0))
        .min_size((480.0, 320.0))
        .title("Xvibecode")
        .window_icon(window_icon())
        // The title bar is drawn here, the shadow and the round corners are not.
        .show_titlebar(false)
        .undecorated_shadow(true)
        .windows_config(|windows| windows.corner_preference(WindowsCornerPreference::Round))
        .apply_default_theme(false);
    // Only until graphics::stop_fills.
    #[cfg(windows)]
    {
        config = config.transparent(true);
    }
    if let Some(theme) = prefs.theme() {
        config = config.theme_override(theme);
    }
    let view = move |window| {
        #[cfg(windows)]
        graphics::stop_fills(window);
        let app = app::App::new(window, prefs);
        app.start_watching();
        if !folders.is_empty() {
            app.open_folders(folders);
        }
        let view = window::view(app);
        #[cfg(windows)]
        graphics::prefer_opengl(opengl);
        view
    };
    Application::new().open_window(view, config).run();
}

/// What the taskbar shows, and the list of windows. The program file has its own.
fn window_icon() -> Icon {
    let picture = include_bytes!("../assets/brand/xvibecode-256.png");
    let mut picture = png::Decoder::new(Cursor::new(picture)).read_info().expect("the picture that is built in");
    let mut pixels = vec![0; picture.output_buffer_size().expect("a small picture")];
    let size = picture.next_frame(&mut pixels).expect("the whole picture");
    RgbaIcon::new(pixels, size.width, size.height).expect("four bytes for each pixel").into()
}
