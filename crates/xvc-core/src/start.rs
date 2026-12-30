//! From the first line of a program to its window.

use floem::kurbo::Rect;
use floem::window::WindowConfig;
use floem::{Application, IntoView, Window};

#[cfg(windows)]
use crate::graphics;

/// Who chooses the way to the graphics card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Graphics {
    /// On Windows, OpenGL where it will do, which is quicker and takes far less memory.
    /// Elsewhere this changes nothing.
    PreferOpenGl,
    LeaveToFloem,
}

/// A program that has begun and has no window yet.
pub struct Begun {
    /// Nothing if all of it is left to Floem.
    #[cfg(windows)]
    opengl: Option<graphics::Answer>,
}

/// To be called first of all. What there is to find out about the graphics card is found out
/// while the program reads everything else.
#[cfg_attr(not(windows), expect(unused_variables))]
pub fn begin(graphics: Graphics) -> Begun {
    Begun {
        #[cfg(windows)]
        opengl: (graphics == Graphics::PreferOpenGl).then(graphics::look_for_opengl),
    }
}

/// Show the window and stay until it is closed. The view has to paint all of the window, as
/// nothing else does.
#[cfg_attr(not(windows), expect(unused_variables))]
pub fn run<V: IntoView + 'static>(begun: Begun, config: WindowConfig, view: impl FnOnce(Window) -> V + 'static) {
    #[cfg(windows)]
    if let Some(answer) = begun.opengl {
        let view = move |window| {
            graphics::stop_fills(window);
            let view = view(window);
            graphics::prefer_opengl(answer);
            view
        };
        // Only until graphics::stop_fills.
        return Application::new().open_window(view, config.transparent(true)).run();
    }
    Application::new().open_window(view, config).run();
}

/// Where a window has to be to cover this screen.
///
/// A driver for OpenGL can give a window that is exactly as large as its screen a way of its own to the monitor, and
/// then goes on showing the picture from before it grew. So this one is a little larger, by a line below the screen.
pub fn covering(screen: Rect) -> Rect {
    let line = if cfg!(windows) { 1.0 } else { 0.0 };
    Rect::new(screen.x0, screen.y0, screen.x1, screen.y1 + line)
}
