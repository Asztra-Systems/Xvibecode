//! Files on the clipboard, in the form that File Explorer uses. So what is copied or
//! cut there can be pasted here, and the other way round.

use std::path::PathBuf;

use crate::files::How;

/// Nothing is written unless all of the paths can be.
#[cfg(all(windows, not(test)))]
pub fn put(paths: &[PathBuf], how: How) -> Result<(), String> {
    use clipboard_win::{Clipboard, options::NoClear, raw};
    let mut written = Vec::new();
    for path in paths {
        path.to_str().ok_or("One of the names is not valid text.")?;
        written.push(crate::disk::shown(path));
    }
    let says = |error: clipboard_win::ErrorCode| error.to_string();
    let _open = Clipboard::new_attempts(10).map_err(says)?;
    raw::empty().map_err(says)?;
    raw::set_file_list_with(&written, NoClear).map_err(says)?;
    if let Some(format) = raw::register_format(EFFECT) {
        let effect: u32 = if how == How::Move { MOVE } else { COPY };
        raw::set_without_clear(format.get(), &effect.to_le_bytes()).map_err(says)?;
    }
    Ok(())
}

/// The files that are there, and what is to be done with them.
#[cfg(all(windows, not(test)))]
pub fn get() -> Option<(Vec<PathBuf>, How)> {
    use clipboard_win::{Clipboard, raw};
    let _open = Clipboard::new_attempts(10).ok()?;
    let (mut paths, mut effect) = (Vec::new(), Vec::new());
    raw::get_file_list_path(&mut paths).ok()?;
    if let Some(format) = raw::register_format(EFFECT) {
        let _ = raw::get_vec(format.get(), &mut effect);
    }
    let effect = effect.first_chunk().map_or(COPY, |effect| u32::from_le_bytes(*effect));
    // Where both are allowed it is a copy.
    let how = if effect & MOVE != 0 && effect & COPY == 0 { How::Move } else { How::Copy };
    (!paths.is_empty()).then_some((paths, how))
}

/// Whether there are files, without looking at them.
#[cfg(all(windows, not(test)))]
pub fn has_files() -> bool {
    clipboard_win::raw::is_format_avail(clipboard_win::formats::CF_HDROP)
}

/// Another number whenever anything else is on the clipboard.
#[cfg(all(windows, not(test)))]
pub fn turn() -> u32 {
    clipboard_win::raw::seq_num().map_or(0, |turn| turn.get())
}

#[cfg(all(windows, not(test)))]
pub fn clear() {
    if let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) {
        let _ = clipboard_win::raw::empty();
    }
}

#[cfg(all(windows, not(test)))]
const EFFECT: &str = "Preferred DropEffect";
#[cfg(all(windows, not(test)))]
const COPY: u32 = 1;
#[cfg(all(windows, not(test)))]
const MOVE: u32 = 2;

/// Tests leave the clipboard of the user alone, and other systems have another form.
#[cfg(any(test, not(windows)))]
mod own {
    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static FILES: RefCell<Option<(Vec<PathBuf>, How)>> = const { RefCell::new(None) };
        static TURN: Cell<u32> = const { Cell::new(0) };
    }

    pub fn put(paths: &[PathBuf], how: How) -> Result<(), String> {
        FILES.set(Some((paths.to_vec(), how)));
        TURN.set(TURN.get() + 1);
        Ok(())
    }

    pub fn get() -> Option<(Vec<PathBuf>, How)> {
        FILES.with_borrow(Clone::clone)
    }

    pub fn has_files() -> bool {
        get().is_some()
    }

    pub fn turn() -> u32 {
        TURN.get()
    }

    pub fn clear() {
        FILES.set(None);
        TURN.set(TURN.get() + 1);
    }
}
#[cfg(any(test, not(windows)))]
pub use own::*;
