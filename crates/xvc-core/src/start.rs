//! From the first line of a program to its window.

use floem::window::WindowConfig;
use floem::{AppEvent, Application, IntoView, Window};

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
    ending_with_its_window(Application::new()).open_window(view, config).run();
}

/// Let nothing run once the last window is closed. A timer that still waits then would ask for what went with it.
fn ending_with_its_window(application: Application) -> Application {
    application.on_event(|event| {
        if let AppEvent::WillTerminate = event {
            Application::quit();
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use floem::AppConfig;
    use floem::prelude::*;

    use super::*;

    #[test]
    fn a_timer_does_not_outlive_the_last_window() {
        let ran = RwSignal::new(0);
        let view = move |_| {
            let place = RwSignal::new(7);
            Timer::after(Duration::from_millis(800), move || ran.set(place.get_untracked()));
            Empty::new()
        };
        let app = ending_with_its_window(Application::new_headless(AppConfig::default()));
        let mut app = app.open_window(view, None).run_headless();
        Window::from(app.windows()[0]).close();
        app.advance_clock(Duration::from_secs(1));
        assert!(app.exited());
        assert_eq!(ran.get_untracked(), 0);
    }
}
