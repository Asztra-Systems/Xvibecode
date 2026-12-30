//! From the first line of a program to its window.

use floem::window::WindowConfig;
use floem::{Application, IntoView, Window};

#[cfg(windows)]
use crate::graphics;

/// A program that has begun and has no window yet.
pub struct Begun {
    #[cfg(windows)]
    opengl: graphics::Answer,
}

/// To be called first of all. What there is to find out about the graphics card is found out
/// while the program reads everything else.
pub fn begin() -> Begun {
    Begun {
        #[cfg(windows)]
        opengl: graphics::look_for_opengl(),
    }
}

/// Show the window and stay until it is closed. The view has to paint all of the window, as
/// nothing else does.
#[cfg_attr(not(windows), expect(unused_variables))]
pub fn run<V: IntoView + 'static>(begun: Begun, config: WindowConfig, view: impl FnOnce(Window) -> V + 'static) {
    #[cfg(windows)]
    let view = move |window| {
        graphics::stop_fills(window);
        let view = view(window);
        graphics::prefer_opengl(begun.opengl);
        view
    };
    // Only until graphics::stop_fills.
    #[cfg(windows)]
    let config = config.transparent(true);
    Application::new().open_window(view, config).run();
}
