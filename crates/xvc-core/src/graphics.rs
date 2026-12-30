//! Which way to the graphics card is taken on Windows.
//!
//! Left to itself, wgpu starts every driver for Vulkan, Direct3D 12 and OpenGL that is
//! installed, for every graphics card, and then draws with the first. That takes about
//! 200 MB and a third of a second for the same picture as OpenGL alone. So OpenGL is asked
//! for where it can do all that Floem needs. Where it cannot, wgpu chooses among all of them,
//! and where there is no answer, among the others. Without any graphics card the processor
//! draws. It also does where OpenGL seemed fine and then has no picture for the window.

use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;
use std::{env, ptr, thread};

use floem::Window;
use floem::prelude::*;
use wgpu::{Backends, DeviceType, DownlevelFlags, Instance, InstanceDescriptor, Limits};
use windows_sys::Win32::Foundation::{HWND, TRUE};
use windows_sys::Win32::Graphics::Dwm::{DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetClassLongPtrW};
use windows_sys::core::BOOL;

/// What wgpu reads. Somebody who has set it wants something else.
const CHOICE: &str = "WGPU_BACKEND";
/// A driver that takes longer than this is not waited for.
const PATIENCE: Duration = Duration::from_secs(5);

/// Whether OpenGL will do, as soon as that is known. Nothing if somebody else has chosen.
pub type Answer = Option<Receiver<bool>>;

/// Begin to find out whether OpenGL will do. There is enough else to do until then.
pub fn look_for_opengl() -> Answer {
    if env::var_os(CHOICE).is_some() {
        return None;
    }
    let (answer, answered) = channel();
    thread::spawn(move || answer.send(opengl_will_do()));
    Some(answered)
}

/// What Floem wants of a graphics card before it draws with it.
fn opengl_will_do() -> bool {
    let instance = Instance::new(&InstanceDescriptor { backends: Backends::GL, ..Default::default() });
    instance.enumerate_adapters(Backends::GL).iter().any(|adapter| {
        adapter.get_info().device_type != DeviceType::Cpu
            && adapter.get_downlevel_capabilities().flags.contains(DownlevelFlags::VERTEX_STORAGE)
            && Limits::default().check_limits(&adapter.limits())
    })
}

/// What wgpu is to choose from. A driver for OpenGL that has not answered is not asked again,
/// as the window would then wait for it.
fn choice(answer: Result<bool, RecvTimeoutError>) -> Option<&'static str> {
    match answer {
        Ok(true) => Some("gl"),
        Err(RecvTimeoutError::Timeout) => Some("vulkan,dx12"),
        Ok(false) | Err(RecvTimeoutError::Disconnected) => None,
    }
}

/// To be called right before the window asks for the graphics card. Nothing that is started
/// later inherits the choice.
#[allow(unsafe_code)]
pub fn prefer_opengl(answer: Answer) {
    if let Some(choice) = answer.and_then(|answered| choice(answered.recv_timeout(PATIENCE))) {
        // SAFETY: on Windows other threads may read the environment while it changes.
        unsafe { env::set_var(CHOICE, choice) };
        // SAFETY: as above.
        Timer::after(Duration::ZERO, || unsafe { env::remove_var(CHOICE) });
    }
}

/// wgpu calls this in the place of the function of Windows with that name.
///
/// A picture that OpenGL cannot bring to the screen ends the program there, and what is not saved is gone with it. The
/// next picture may well be fine, so wgpu never hears of it.
#[allow(unsafe_code)]
#[used]
#[unsafe(export_name = "__imp_SwapBuffers")]
static SWAP_BUFFERS: unsafe extern "system" fn(HDC) -> BOOL = swap_buffers;

#[allow(unsafe_code)]
unsafe extern "system" fn swap_buffers(window: HDC) -> BOOL {
    #[link(name = "opengl32")]
    unsafe extern "system" {
        // What the other one calls as well.
        fn wglSwapBuffers(window: HDC) -> BOOL;
    }
    // SAFETY: it takes what the other one takes.
    unsafe { wglSwapBuffers(window) };
    TRUE
}

/// Leaves out what fills the window before and after it is drawn.
///
/// Floem first makes all of it white, unless the window is transparent. So ours is made transparent, and this makes
/// it an ordinary window again before anybody sees it. When another program asks for the picture of the window, as
/// some do to share it in a call, winit has Windows make it black once it is drawn, and black it would stay.
#[allow(unsafe_code)]
pub fn stop_fills(window: Window) {
    let Some(id) = window.id() else { return };
    let off =
        DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE, fEnable: 0, hRgnBlur: ptr::null_mut(), fTransitionOnMaximized: 0 };
    // SAFETY: on Windows the id of a window is its handle, and this one is just being made.
    unsafe {
        DwmEnableBlurBehindWindow(id.into_raw() as HWND, &off);
        SetClassLongPtrW(id.into_raw() as HWND, GCLP_HBRBACKGROUND, 0);
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Graphics::OpenGL::SwapBuffers;

    use super::*;

    #[test]
    fn a_driver_for_opengl_that_does_not_answer_is_not_asked_again() {
        let chosen = |answer| choice(answer).map(Backends::from_comma_list);
        assert_eq!(chosen(Ok(true)), Some(Backends::GL));
        assert_eq!(chosen(Ok(false)), None);
        assert_eq!(chosen(Err(RecvTimeoutError::Timeout)), Some(Backends::VULKAN | Backends::DX12));
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_picture_that_is_not_shown_ends_nothing() {
        // SAFETY: without a window there is nothing to do, which Windows would call a failure.
        assert_eq!(unsafe { SwapBuffers(ptr::null_mut()) }, TRUE);
    }
}
