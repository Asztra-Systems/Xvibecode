//! What is deleted goes to the Recycle Bin of Windows and can be restored from there, or it stays where it is.

use std::io;
use std::path::{Path, PathBuf};

use crate::fence;

/// Why something is not in the Recycle Bin.
#[derive(Debug)]
pub enum Kept {
    /// It would be deleted for good, or nobody can tell. It was left alone.
    NoBin,
    /// The bin has no room for it beside older things that [stay](Older::Stay). It was left alone.
    NoRoom,
    /// Alone, it is larger than the whole bin. Otherwise it is too large for the bin together with what was on its way
    /// there before it. It was left alone.
    TooLarge {
        alone: bool,
    },
    /// Its path, or one in it, is longer than the shell takes. It was left alone.
    TooLong,
    /// Another program has it, or it is protected.
    InUse,
    /// The deletion was cancelled, or did nothing.
    Stopped,
    /// It is gone, and Windows did not say that the bin has it.
    Lost,
    Io(io::Error),
}

impl std::fmt::Display for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoBin => "Its drive has no Recycle Bin that is sure to keep it.",
            Self::NoRoom => {
                "The Recycle Bin has too little room for it, and Windows would delete something for good. Make \
                 the bin larger, or empty it."
            }
            Self::TooLarge { alone: true } => "It is larger than the whole Recycle Bin. Make the bin larger.",
            Self::TooLarge { alone: false } => {
                "The Recycle Bin cannot hold it together with the others. Make the bin larger, or delete fewer at once."
            }
            Self::TooLong => "Its path, or that of something in it, is too long for the Recycle Bin.",
            Self::InUse => "It is in use by another program, or protected.",
            Self::Stopped => "Windows did not delete it.",
            Self::Lost => "It is gone, but Windows did not say that it is in the Recycle Bin. Look there.",
            Self::Io(error) => return error.fmt(f),
        })
    }
}

impl std::error::Error for Kept {}

/// What becomes of the older things in the Recycle Bin when it has no room left for a new one. Windows deletes them for
/// good to make some, and a bin that nobody empties is full at some time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Older {
    /// They stay, so the new one does not go there.
    Stay,
    /// They may go, as when a file is deleted in the File Explorer.
    MayGo,
}

/// Put a file or a folder in the Recycle Bin, or leave it alone if it is not certain that it can be restored from
/// there. A build for tests has [another bin](fence::bin).
pub fn recycle(path: &Path, older: Older) -> Result<(), Kept> {
    recycle_all(&[path.to_path_buf()], older).pop().unwrap_or(Err(Kept::Stopped))
}

/// The same for several, none of which is in another one. Each has its own answer, in the same order, and one that
/// stays does not keep the others from going. This is several times as fast as one call for each.
pub fn recycle_all(paths: &[PathBuf], older: Older) -> Vec<Result<(), Kept>> {
    if fence::IS_ON {
        return paths.iter().map(|path| fence::recycle(path)).collect();
    }
    #[cfg(windows)]
    return bin::recycle(paths, older);
    #[cfg(not(windows))]
    paths.iter().map(|_| Err(Kept::NoBin)).collect()
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod bin {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::io::{self, ErrorKind};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path, PathBuf, Prefix, absolute};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};

    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE,
        COPYENGINE_E_RECYCLE_PATH_TOO_LONG, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_RECYCLE_UNKNOWN_ERROR,
        COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_USER_CANCELLED, FOF_ALLOWUNDO, FOF_NO_CONNECTED_ELEMENTS,
        FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
        SHCreateItemFromParsingName, SHQUERYRBINFO, SHQueryRecycleBinW, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result, implement};
    use windows_sys::Win32::System::Registry::HKEY;

    use super::{Kept, Older};

    /// The most letters of a path that the shell takes.
    const LONGEST: usize = 259;

    pub fn recycle(paths: &[PathBuf], older: Older) -> Vec<std::result::Result<(), Kept>> {
        ask_windows(paths, Bins { older, known: HashMap::new() }, To::Bin)
    }

    /// The same with a bin that is made up, and what goes is gone for good. So a test can see what Windows does with
    /// its own files, far from the Recycle Bin of whoever runs it.
    #[cfg(test)]
    pub fn delete_for_good(paths: &[PathBuf], bins: Bins) -> Vec<std::result::Result<(), Kept>> {
        paths.iter().for_each(|path| super::fence::check(path).unwrap());
        ask_windows(paths, bins, To::Nowhere)
    }

    /// Where Windows is to put it. Anywhere else, it does not go.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum To {
        Bin,
        #[cfg(test)]
        Nowhere,
    }

    fn ask_windows(paths: &[PathBuf], mut bins: Bins, to: To) -> Vec<std::result::Result<(), Kept>> {
        let work = || {
            // SAFETY: This thread was made for this. It starts COM once, and ends it after the last use of what it
            // got from there.
            let started = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            // SAFETY: COM runs here if this is reached.
            let done = put(paths, &mut bins, |items| started.ok().and_then(|()| unsafe { delete(items, to) }));
            if started.is_ok() {
                // SAFETY: As above.
                unsafe { CoUninitialize() };
            }
            done
        };
        let done = std::thread::scope(|scope| scope.spawn(work).join());
        let unknown = |path: &PathBuf| outcome(&Seen::default(), Err(E_ABORT.into()), is_there(path));
        done.unwrap_or_else(|_| paths.iter().map(unknown).collect())
    }

    fn is_there(path: &Path) -> bool {
        path.symlink_metadata().is_ok()
    }

    /// Something that certainly fits in the bin and is on its way there.
    pub struct Item {
        /// Which of all it is.
        number: usize,
        pub path: PathBuf,
        pub seen: Arc<Seen>,
    }

    /// All of them go in one operation, as one for each takes several times as long. Windows ends it at the first that
    /// cannot go, without asking about those after it. They are tried again, first one and then more and more, as each
    /// that cannot go costs the preparation of all that were tried with it.
    pub fn put(
        paths: &[PathBuf],
        bins: &mut Bins,
        mut delete: impl FnMut(&[Item]) -> Result<()>,
    ) -> Vec<std::result::Result<(), Kept>> {
        let (mut answers, mut waiting) = (Vec::new(), Vec::new());
        for (number, path) in paths.iter().enumerate() {
            let admitted = bins.admit(path);
            // Until Windows says otherwise, nothing has happened to it.
            answers.push(admitted.and_then(|path| {
                waiting.push(Item { number, path, seen: Arc::default() });
                Err(Kept::Stopped)
            }));
        }
        let mut most = waiting.len();
        while !waiting.is_empty() {
            let tried = most.min(waiting.len());
            let done = delete(&waiting[..tried]);
            // Where Windows did not even begin, its answer is about all of them.
            let has_begun = waiting[..tried].iter().any(|item| item.seen.was_asked());
            let settled: Vec<_> = waiting.extract_if(..tried, |item| item.seen.was_asked() || !has_begun).collect();
            most = if done.is_ok() { most * 2 } else { 1 };
            for item in settled {
                answers[item.number] = outcome(&item.seen, done.clone(), is_there(&item.path));
            }
        }
        answers
    }

    /// The bin of each drive that something was on. What is in one is only asked for once, as Windows may have to look
    /// through all of it, and is counted from then on.
    pub struct Bins {
        pub older: Older,
        pub known: HashMap<Vec<u16>, Option<Bin>>,
    }

    impl Bins {
        /// Keep room for this. The answer is its path as the shell takes it.
        fn admit(&mut self, path: &Path) -> std::result::Result<PathBuf, Kept> {
            let path = plain(path)?;
            let drive = drive_of(&path).ok_or(Kept::NoBin)?;
            let bin = self.known.entry(drive).or_insert_with_key(|drive| Bin::of(drive, self.older));
            let bin = bin.as_mut().ok_or(Kept::NoBin)?;
            bin.coming += bin.room_for(&path)?;
            Ok(path)
        }
    }

    /// The path as the shell takes it, which is without `\\?\`. There, Windows leaves out a dot or a space at the end
    /// of a name and has names of its own for devices, so it could be the path of something else.
    pub fn plain(path: &Path) -> std::result::Result<PathBuf, Kept> {
        let whole = absolute(path).map_err(Kept::Io)?;
        let mut parts = whole.components();
        let Some(Component::Prefix(prefix)) = parts.next() else { return Err(Kept::NoBin) };
        let plain = match prefix.kind() {
            Prefix::Disk(_) => whole,
            Prefix::VerbatimDisk(letter) => Path::new(&format!("{}:", letter as char)).join(parts.as_path()),
            // Nothing on another computer goes to a bin.
            _ => return Err(Kept::NoBin),
        };
        if is_too_long(&plain) {
            return Err(Kept::TooLong);
        }
        if !plain.ancestors().all(|part| absolute(part).is_ok_and(|same| same == part)) {
            let why = "It has a name that Windows would take for another one.";
            return Err(Kept::Io(io::Error::new(ErrorKind::InvalidFilename, why)));
        }
        Ok(plain)
    }

    fn is_too_long(path: &Path) -> bool {
        path.as_os_str().encode_wide().count() > LONGEST
    }

    /// Where the volume begins that this is on, if that is a disk that stays in the machine or is attached like one.
    pub fn drive_of(path: &Path) -> Option<Vec<u16>> {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
        const FIXED: u32 = 3;
        let (path, mut drive) = (wide(path.as_os_str()), vec![0; 1024]);
        // SAFETY: The path ends in a zero, and the buffer is passed with its own length and gets one as well.
        let is_known = unsafe {
            GetVolumePathNameW(path.as_ptr(), drive.as_mut_ptr(), drive.len() as u32) != 0
                && GetDriveTypeW(drive.as_ptr()) == FIXED
        };
        drive.truncate(drive.iter().position(|letter| *letter == 0)? + 1);
        is_known.then_some(drive)
    }

    /// The Recycle Bin of one volume, as the user set it.
    #[derive(Debug)]
    pub struct Bin {
        /// How much it can hold, how much of what is in it has to stay, and how much is on its way there, in bytes.
        pub most: u64,
        pub stays: u64,
        pub coming: u64,
        /// Everything is deleted for good at once.
        pub is_off: bool,
    }

    impl Bin {
        /// The size of a file or a whole folder that certainly fits beside what has to stay. Windows deletes for good
        /// what is larger than the bin, and makes room for the rest by deleting the oldest things for good.
        pub fn room_for(&self, path: &Path) -> std::result::Result<u64, Kept> {
            if self.is_off {
                return Err(Kept::NoBin);
            }
            let mut left = self.most;
            take(path, &mut left)?;
            let size = self.most - left;
            let together = self.coming + size;
            if together > self.most {
                Err(Kept::TooLarge { alone: false })
            } else if together + self.stays > self.most {
                Err(Kept::NoRoom)
            } else {
                Ok(size)
            }
        }

        /// Nothing if a volume has none or not all of this is known, as one on which Windows has not set one up.
        fn of(drive: &[u16], older: Older) -> Option<Self> {
            use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
            use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
            let mut volume = [0; 64];
            // SAFETY: The path of the drive ends in a zero, and the buffer is passed with its own length.
            let is_known = unsafe {
                GetVolumeNameForVolumeMountPointW(drive.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
            };
            let volume = String::from_utf16_lossy(&volume);
            let volume = is_known.then(|| volume.get(volume.find('{')?..=volume.find('}')?))??;
            let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}");
            let policy = |name| {
                let key = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
                [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| number(hive, key, name))
            };
            if policy("RecycleBinSize").is_some() {
                // A share of the disk that whoever manages it has set.
                return None;
            }
            let most = u64::from(number(HKEY_CURRENT_USER, &key, "MaxCapacity")?) * 1024 * 1024;
            let is_off = number(HKEY_CURRENT_USER, &key, "NukeOnDelete")? != 0
                || policy("NoRecycleFiles").is_some_and(|value| value != 0);
            let stays = staying(older, || {
                let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
                // SAFETY: The path of the drive ends in a zero, and the structure says its size.
                unsafe { SHQueryRecycleBinW(PCWSTR(drive.as_ptr()), &mut info) }.ok()?;
                u64::try_from(info.i64Size).ok()
            })?;
            Some(Self { most, stays, coming: 0, is_off })
        }
    }

    /// How much has to stay of what is in the bin, if that is known. Where all of it may go, nobody asks how much there
    /// is, as Windows may have to look through it.
    pub fn staying(older: Older, in_it: impl FnOnce() -> Option<u64>) -> Option<u64> {
        match older {
            Older::Stay => in_it(),
            Older::MayGo => Some(0),
        }
    }

    /// Take the size of everything in `path` from what is `left` of the whole bin. A link is not followed, as it goes by
    /// itself. What cannot be measured may be too large.
    fn take(path: &Path, left: &mut u64) -> std::result::Result<(), Kept> {
        if is_too_long(path) {
            return Err(Kept::TooLong);
        }
        let data = path.symlink_metadata().map_err(Kept::Io)?;
        if data.is_dir() {
            let mut entries = std::fs::read_dir(path).map_err(Kept::Io)?;
            return entries.try_for_each(|entry| take(&entry.map_err(Kept::Io)?.path(), left));
        }
        *left = left.checked_sub(data.len()).ok_or(Kept::TooLarge { alone: true })?;
        Ok(())
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    fn number(hive: HKEY, key: &str, name: &str) -> Option<u32> {
        use windows_sys::Win32::System::Registry::{RRF_RT_REG_DWORD, RegGetValueW};
        let (key, name) = (wide(key.as_ref()), wide(name.as_ref()));
        let (mut value, mut size) = (0u32, 4u32);
        let (to, none) = ((&raw mut value).cast(), std::ptr::null_mut());
        // SAFETY: Both names end in a zero, and a DWORD is written to a live local of its size.
        let status = unsafe { RegGetValueW(hive, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, none, to, &mut size) };
        (status == 0).then_some(value)
    }

    /// What Windows said about one of them while it went on.
    #[derive(Default)]
    pub struct Seen {
        /// It was its turn.
        asked: AtomicBool,
        /// It was about to be deleted for good, and that was stopped.
        refused: AtomicBool,
        /// Windows named what is in the Recycle Bin now. For what is deleted for good it names nothing.
        recycled: AtomicBool,
        /// How it ended.
        answer: Mutex<Option<HRESULT>>,
    }

    impl Seen {
        fn was_asked(&self) -> bool {
            self.asked.load(Relaxed)
        }

        fn answered(&self, answer: HRESULT) {
            self.asked.store(true, Relaxed);
            *self.answer.lock().unwrap() = Some(answer);
        }
    }

    /// What became of one of them. `done` is about all of them, and can be a success although this one was cancelled. So
    /// only what is in the bin counts as success.
    pub fn outcome(seen: &Seen, done: Result<()>, is_there: bool) -> std::result::Result<(), Kept> {
        // The shell has words of its own for a file that is in use, and for a bin that is not there.
        const IN_USE: [HRESULT; 4] = [
            COPYENGINE_E_SHARING_VIOLATION_SRC,
            COPYENGINE_E_ACCESS_DENIED_SRC,
            HRESULT::from_win32(5),
            HRESULT::from_win32(32),
        ];
        const NO_BIN: [HRESULT; 3] =
            [COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_UNKNOWN_ERROR];
        if !is_there {
            return if seen.recycled.load(Relaxed) { Ok(()) } else { Err(Kept::Lost) };
        }
        if seen.refused.load(Relaxed) {
            return Err(Kept::NoBin);
        }
        let done = seen.answer.lock().unwrap().map_or(done, HRESULT::ok);
        Err(match done.map_err(|error| (error.code(), error)) {
            Ok(()) | Err((E_ABORT | COPYENGINE_E_USER_CANCELLED, _)) => Kept::Stopped,
            Err((COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, _)) => Kept::TooLarge { alone: true },
            Err((COPYENGINE_E_RECYCLE_PATH_TOO_LONG, _)) => Kept::TooLong,
            Err((code, _)) if IN_USE.contains(&code) => Kept::InUse,
            Err((code, _)) if NO_BIN.contains(&code) => Kept::NoBin,
            Err((HRESULT(code), _)) if code as u32 >> 16 == 0x8007 => {
                Kept::Io(io::Error::from_raw_os_error(code & 0xffff))
            }
            Err((HRESULT(code), error)) => {
                let message = format!("Windows gives the reason {code:08x}. {}", error.message().trim());
                Kept::Io(io::Error::other(message))
            }
        })
    }

    /// COM has been started on this thread.
    unsafe fn delete(items: &[Item], to: To) -> Result<()> {
        // `NOCONFIRMATION` means yes to every question. An error ends all of it, since `EARLYFAILURE` goes with
        // `NOERRORUI`. Without `NO_CONNECTED_ELEMENTS`, "page.html" and the folder "page_files" are one thing. Whoever
        // deletes one of them loses the other as well, and Windows tells nobody, not even the guard.
        let quiet = FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOFX_EARLYFAILURE | FOF_NO_CONNECTED_ELEMENTS;
        let flags = match to {
            // `WANTNUKEWARNING` takes one question out of that yes, whether to delete something for good.
            To::Bin => quiet | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE,
            #[cfg(test)]
            To::Nowhere => quiet,
        };
        // SAFETY: Whoever calls this has started COM. All that is passed is alive.
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(flags)?;
            for item in items {
                let found = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(item.path.as_path()), None);
                let added = found.and_then(|found| operation.DeleteItem(&found, &guard(item.seen.clone(), to)));
                if let Err(error) = added {
                    item.seen.answered(error.code());
                }
            }
            operation.PerformOperations()?;
            if operation.GetAnyOperationsAborted()?.as_bool() { Err(E_ABORT.into()) } else { Ok(()) }
        }
    }

    pub fn guard(seen: Arc<Seen>, to: To) -> IFileOperationProgressSink {
        Guard { seen, to }.into()
    }

    /// Asked before each deletion and told after it. The flags say whether the item goes to the Recycle Bin or for
    /// good, and what goes where it should not is stopped here.
    #[implement(IFileOperationProgressSink)]
    struct Guard {
        seen: Arc<Seen>,
        to: To,
    }

    impl IFileOperationProgressSink_Impl for Guard_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            self.seen.asked.store(true, Relaxed);
            let is_to_bin = flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0;
            if is_to_bin != (self.to == To::Bin) {
                self.seen.refused.store(true, Relaxed);
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
            if done.is_ok() && !new.is_null() {
                self.seen.recycled.store(true, Relaxed);
            }
            self.seen.answered(done);
            Ok(())
        }

        // Nothing else is of interest.

        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }
}

/// None of these reaches the bin of whoever runs them. What it would say is made up here.
#[cfg(all(test, windows))]
#[allow(unsafe_code)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
        COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_USER_CANCELLED, IShellItem,
        SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, HSTRING};

    use super::bin::{Bin, Bins, Item, Seen, To, delete_for_good, drive_of, guard, outcome, plain, put, staying};
    use super::{Kept, Older};

    const TO_BIN: i32 = TSF_DELETE_RECYCLE_IF_POSSIBLE.0;

    #[test]
    fn what_the_recycle_bin_cannot_hold_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("inside")).unwrap();
        fs::write(folder.path().join("inside/one"), [0; 600]).unwrap();
        fs::write(folder.path().join("two"), [0; 400]).unwrap();
        let bin = |most, stays, coming| Bin { most, stays, coming, is_off: false };
        let room = |most, stays, coming| bin(most, stays, coming).room_for(folder.path());
        assert!(matches!(room(1000, 0, 0), Ok(1000)));
        assert!(matches!(room(999, 0, 0), Err(Kept::TooLarge { alone: true })));
        assert!(matches!(Bin { is_off: true, ..bin(1000, 0, 0) }.room_for(folder.path()), Err(Kept::NoBin)));
        // Older things would have to go for it.
        assert!(room(5000, 4000, 0).is_ok());
        assert!(matches!(room(5000, 4001, 0), Err(Kept::NoRoom)));
        assert!(matches!(room(5000, 1000, 3001), Err(Kept::NoRoom)));
        // Whatever is in there, all that is on its way is too much.
        assert!(matches!(room(5000, 0, 4001), Err(Kept::TooLarge { alone: false })));
        assert!(matches!(room(5000, 4001, 4001), Err(Kept::TooLarge { alone: false })));
        // What cannot be measured may be too large.
        let gone = bin(1000, 0, 0).room_for(&folder.path().join("gone"));
        assert!(matches!(gone, Err(Kept::Io(error)) if error.kind() == ErrorKind::NotFound));
    }

    #[test]
    fn what_is_said_about_the_room_helps() {
        let [older, alone, together] = [Kept::NoRoom, Kept::TooLarge { alone: true }, Kept::TooLarge { alone: false }]
            .map(|kept| kept.to_string());
        assert!([&older, &alone, &together].iter().all(|says| says.contains("Make the bin larger")));
        // To empty it is no use where nothing in it is in the way, and all of that would be gone for good.
        assert_eq!([&older, &alone, &together].map(|says| says.contains("empty")), [true, false, false]);
        assert_eq!([&older, &alone, &together].map(|says| says.contains("fewer at once")), [false, false, true]);
    }

    #[test]
    fn older_things_make_room_only_if_they_may_go() {
        let (_folder, [path], _) = files([400]);
        let nearly_full = |older| {
            let stays = staying(older, || Some(900)).unwrap();
            Bin { most: 1000, stays, coming: 0, is_off: false }.room_for(&path)
        };
        assert!(matches!(nearly_full(Older::Stay), Err(Kept::NoRoom)));
        assert!(matches!(nearly_full(Older::MayGo), Ok(400)));
        // If nobody knows how full it is, nothing goes there that must not push anything out.
        assert_eq!([Older::Stay, Older::MayGo].map(|older| staying(older, || None)), [None, Some(0)]);
    }

    /// Files of these sizes, and a bin with room for 1000 bytes on their drive.
    fn files<const N: usize>(sizes: [usize; N]) -> (tempfile::TempDir, [PathBuf; N], Bins) {
        let folder = tempfile::tempdir().unwrap();
        let resolved = fs::canonicalize(folder.path()).unwrap();
        let mut number = 0;
        let paths = sizes.map(|size| {
            number += 1;
            let path = resolved.join(number.to_string());
            fs::write(&path, vec![0; size]).unwrap();
            path
        });
        let drive = drive_of(folder.path()).expect("a disk of this machine");
        let bin = Bin { most: 1000, stays: 0, coming: 0, is_off: false };
        (folder, paths, Bins { older: Older::MayGo, known: [(drive, Some(bin))].into() })
    }

    /// Like Windows, which ends all of it at the first that is in use. That is every one with nothing in it.
    fn delete(items: &[Item]) -> windows::core::Result<()> {
        for Item { path, seen, .. } in items {
            if fs::metadata(path).unwrap().len() == 0 {
                tell(TO_BIN, COPYENGINE_E_SHARING_VIOLATION_SRC, None, seen);
                return Err(COPYENGINE_E_SHARING_VIOLATION_SRC.into());
            }
            fs::remove_file(path).unwrap();
            tell(TO_BIN, HRESULT(0), Some(&item()), seen);
        }
        Ok(())
    }

    #[test]
    fn what_goes_to_the_bin_takes_room_from_the_next() {
        let (_folder, paths, mut bins) = files([600, 600, 400]);
        let done = put(&paths, &mut bins, delete);
        assert!(matches!(done[..], [Ok(()), Err(Kept::TooLarge { alone: false }), Ok(())]), "{done:?}");
        assert_eq!(paths.map(|path| path.exists()), [false, true, false]);
    }

    #[test]
    fn one_that_stays_does_not_keep_the_others_from_going() {
        let (_folder, paths, mut bins) = files([1, 1, 0, 1, 1, 1, 0]);
        let mut parts = Vec::new();
        let done = put(&paths, &mut bins, |items| {
            parts.push(items.len());
            delete(items)
        });
        let (gone, held) = (|done: &Result<(), Kept>| done.is_ok(), |done: &_| matches!(done, Err(Kept::InUse)));
        assert!([0, 1, 3, 4, 5].iter().all(|at| gone(&done[*at])) && held(&done[2]) && held(&done[6]), "{done:?}");
        assert_eq!(paths.map(|path| path.exists()), [false, false, true, false, false, false, true]);
        // All of them, and what was left after the first that stayed with more and more at once.
        assert_eq!(parts, [7, 1, 2, 1]);

        // If Windows does not even begin, each of them has that answer.
        let (_folder, paths, mut bins) = files([1, 1]);
        let done = put(&paths, &mut bins, |_| Err(HRESULT::from_win32(5).into()));
        assert!(matches!(done[..], [Err(Kept::InUse), Err(Kept::InUse)]), "{done:?}");
    }

    #[test]
    fn a_page_and_the_folder_beside_it_go_only_if_both_are_meant() {
        // The shell itself takes them for one thing, by any of these names.
        let mut went_along = Vec::new();
        for beside in ["page_files", "page.files", "page-Dateien"] {
            for (goes, stays) in [("page.html", beside), (beside, "page.html")] {
                let (folder, _, bins) = files([]);
                let root = fs::canonicalize(folder.path()).unwrap();
                fs::write(root.join("page.html"), "page").unwrap();
                fs::create_dir(root.join(beside)).unwrap();
                fs::write(root.join(beside).join("picture"), "picture").unwrap();
                let done = delete_for_good(&[root.join(goes)], bins);
                // It is in no bin, which is as it should be here.
                assert!(matches!(done[..], [Err(Kept::Lost)]), "{done:?}");
                assert!(!root.join(goes).exists());
                if !root.join(stays).exists() {
                    went_along.push(format!("{stays} with {goes}"));
                }
            }
        }
        assert!(went_along.is_empty(), "{went_along:?}");
    }

    #[test]
    fn the_shell_gets_the_path_of_this_and_of_nothing_else() {
        for (path, expected) in [(r"\\?\C:\a b\c.txt", r"C:\a b\c.txt"), (r"C:\a\.\b\..\c", r"C:\a\c")] {
            assert_eq!(plain(Path::new(path)).unwrap(), Path::new(expected));
        }
        // Without the beginning, these are "a", "b\c" and a device.
        for other in [r"\\?\C:\a.", r"\\?\C:\a ", r"\\?\C:\b.\c", r"\\?\C:\b \c"] {
            let said = plain(Path::new(other));
            assert!(matches!(&said, Err(Kept::Io(error)) if error.kind() == ErrorKind::InvalidFilename), "{said:?}");
        }
        for away in [r"\\localhost\none\x.txt", r"\\?\UNC\localhost\none\x.txt", r"\\.\C:\a"] {
            assert!(matches!(plain(Path::new(away)), Err(Kept::NoBin)), "{away}");
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(256));
        assert_eq!(plain(Path::new(&long)).unwrap().as_os_str().len(), 259);
        assert!(matches!(plain(Path::new(&(long + "a"))), Err(Kept::TooLong)));
    }

    /// Something for Windows to name. It is only looked at.
    fn item() -> IShellItem {
        // SAFETY: Each test has a thread of its own, which ends with it. COM can be started again on it.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            SHCreateItemFromParsingName(&HSTRING::from(std::env::temp_dir().as_path()), None).unwrap()
        }
    }

    /// Call the guard as the shell calls it, without deleting anything. Whether it lets the deletion go on.
    fn tell(flags: i32, done: HRESULT, new: Option<&IShellItem>, seen: &Arc<Seen>) -> bool {
        let guard = guard(seen.clone(), To::Bin);
        // SAFETY: The guard lives, and what it is given is alive or nothing.
        unsafe {
            let may = guard.PreDeleteItem(flags as u32, None).is_ok();
            guard.PostDeleteItem(flags as u32, None, done, new).unwrap();
            may
        }
    }

    #[test]
    fn only_what_windows_names_in_the_bin_counts_as_deleted() {
        let failed = |code: HRESULT| Err(code.into());
        let told = |flags, done, new| {
            let seen = Arc::new(Seen::default());
            (tell(flags, done, new, &seen), seen)
        };
        let item = item();
        let (may, seen) = told(TO_BIN, HRESULT(0), Some(&item));
        assert!(may && outcome(&seen, Ok(()), false).is_ok());
        assert!(matches!(outcome(&seen, Ok(()), true), Err(Kept::Stopped)));

        // Windows is about to delete for good.
        let (may, seen) = told(0, E_ABORT, None);
        assert!(!may && matches!(outcome(&seen, failed(E_ABORT), true), Err(Kept::NoBin)));

        // It did so in spite of everything, whatever it calls that.
        let (_, seen) = told(TO_BIN, HRESULT(0), None);
        assert!(matches!(outcome(&seen, Ok(()), false), Err(Kept::Lost)));
        assert!(matches!(outcome(&seen, failed(E_ABORT), false), Err(Kept::Lost)));

        // Nothing happened, and success was reported, as after a cancellation.
        assert!(matches!(outcome(&seen, Ok(()), true), Err(Kept::Stopped)));
        let result = |code| outcome(&Seen::default(), failed(code), true).unwrap_err();
        assert!(matches!(result(E_ABORT), Kept::Stopped));
        assert!(matches!(result(COPYENGINE_E_USER_CANCELLED), Kept::Stopped));
        assert!(matches!(result(COPYENGINE_E_RECYCLE_BIN_NOT_FOUND), Kept::NoBin));
        assert!(matches!(result(COPYENGINE_E_RECYCLE_FORCE_NUKE), Kept::NoBin));
        assert!(matches!(result(COPYENGINE_E_RECYCLE_SIZE_TOO_BIG), Kept::TooLarge { alone: true }));
        assert!(matches!(result(COPYENGINE_E_RECYCLE_PATH_TOO_LONG), Kept::TooLong));
        assert!(matches!(result(COPYENGINE_E_SHARING_VIOLATION_SRC), Kept::InUse));
        assert!(matches!(result(HRESULT::from_win32(32)), Kept::InUse));
        assert!(matches!(result(HRESULT::from_win32(1450)), Kept::Io(_)));
    }
}
