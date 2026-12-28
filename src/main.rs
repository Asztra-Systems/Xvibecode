//! Xvibecode: several folders, their files and their terminals in one window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod disk;
mod editor;
mod explorer;
mod find;
mod frame;
mod keys;
mod prefs;
mod screen;
mod terminal;
#[cfg(test)]
mod tests;
mod theme;
mod window;

use std::path::PathBuf;

use floem::Application;
use floem::window::{WindowConfig, WindowsCornerPreference};

/// Every argument is a folder to open.
fn main() {
    let folders: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let prefs = prefs::Prefs::of_this_user();
    theme::register_fonts();
    let mut config = WindowConfig::default()
        .size((1200.0, 780.0))
        .min_size((480.0, 320.0))
        .title("Xvibecode")
        // The title bar is drawn here, the shadow and the round corners are not.
        .show_titlebar(false)
        .undecorated_shadow(true)
        .windows_config(|windows| windows.corner_preference(WindowsCornerPreference::Round))
        .apply_default_theme(false);
    if let Some(theme) = prefs.theme() {
        config = config.theme_override(theme);
    }
    let view = move |window| {
        let app = app::App::new(window, prefs);
        if !folders.is_empty() {
            app.open_folders(folders);
        }
        window::view(app)
    };
    Application::new().open_window(view, config).run();
}
