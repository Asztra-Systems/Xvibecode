//! One record of unsaved text as a file: everything about it is protected, and nothing of it is believed before it was
//! looked at.
//!
//! Outside there is only what tells a file that was damaged from one that Windows does not open for this user: how long
//! the protected part is, and a number made of it. Inside there are numbers, the lowest byte first, and texts with their
//! length before them.

#[cfg(windows)]
use std::ffi::OsString;
use std::io;
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use floem::views::editor::core::rope::Rope;

use crate::app::Id;
use crate::changes::{self, Change};
use crate::disk::Contents;

const OUTSIDE: &[u8] = b"xvibecode protected ";
const FORMAT: &[u8] = b"1\n";
const INSIDE: &[u8] = b"xvibecode record 1\n";
/// One that has only what is different from the whole text in the same place.
const INSIDE_CHANGES: &[u8] = b"xvibecode changes 1\n";

/// Tells one text from another: a number made of its bytes, and how many there are. It finds accidents. That nobody
/// changed a record on purpose is what the protection sees to.
pub type Print = (u64, u64);

pub fn print<'a>(pieces: impl Iterator<Item = &'a [u8]>) -> Print {
    pieces.fold((0xcbf2_9ce4_8422_2325, 0), |(print, length), piece| {
        let print = piece.iter().fold(print, |print, byte| (print ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
        (print, length + piece.len() as u64)
    })
}

/// Why there is no text to be had from a record.
#[derive(Debug)]
pub enum Unread {
    /// It is not what was written.
    Damaged,
    /// It is there, and may be opened another time. Until then it is left alone.
    NotNow(io::Error),
    /// There is no such file.
    Missing,
}

/// Which file of which window a record is in. One that is found elsewhere is none.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub window: String,
    pub id: Id,
    pub slot: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub place: Place,
    /// Counts the whole texts. Changes have the number of the one that they are made to.
    pub generation: u64,
    /// Counts what was written down of this text. The highest is the newest.
    pub sequence: u64,
    pub written: SystemTime,
    /// The file that the text is of, and the opened folder that it belongs to.
    pub path: PathBuf,
    pub root: PathBuf,
    /// The version on disk that it was made from.
    pub base: Print,
}

fn number(to: &mut Vec<u8>, number: u64) {
    to.extend(number.to_le_bytes());
}

fn words(to: &mut Vec<u8>, words: &str) {
    number(to, words.len() as u64);
    to.extend(words.as_bytes());
}

/// Windows allows names that are no text, and those have to come back as well.
#[cfg(windows)]
fn path(to: &mut Vec<u8>, path: &Path) {
    let units: Vec<u8> = path.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    number(to, units.len() as u64);
    to.extend(units);
}

#[cfg(not(windows))]
fn path(to: &mut Vec<u8>, path: &Path) {
    words(to, &path.to_string_lossy());
}

/// What is left to read.
struct Rest<'a>(&'a [u8]);

impl<'a> Rest<'a> {
    fn take(&mut self, length: u64) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(usize::try_from(length).ok()?)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn mark(&mut self) -> Option<bool> {
        [false, true].get(usize::try_from(self.number()?).ok()?).copied()
    }

    fn words(&mut self) -> Option<&'a str> {
        let length = self.number()?;
        str::from_utf8(self.take(length)?).ok()
    }

    #[cfg(windows)]
    fn path(&mut self) -> Option<PathBuf> {
        let length = self.number()?;
        let (units, rest) = self.take(length)?.as_chunks::<2>();
        let units: Vec<_> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
        rest.is_empty().then(|| OsString::from_wide(&units).into())
    }

    #[cfg(not(windows))]
    fn path(&mut self) -> Option<PathBuf> {
        self.words().map(PathBuf::from)
    }
}

impl About {
    /// The time is kept in thousandths of a second only.
    pub fn is(&self, other: &Self) -> bool {
        Self { written: other.written, ..self.clone() } == *other
    }

    fn write(&self, kind: &[u8], to: &mut Vec<u8>) {
        to.extend(kind);
        words(to, &self.place.window);
        let written = self.written.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let (id, slot) = (self.place.id, self.place.slot as u64);
        for it in [id, slot, self.generation, self.sequence, written, self.base.0, self.base.1] {
            number(to, it);
        }
        path(to, &self.path);
        path(to, &self.root);
    }

    fn read(kind: &[u8], from: &mut Rest) -> Option<Self> {
        (from.take(kind.len() as u64)? == kind).then_some(())?;
        let window = from.words()?.to_owned();
        let place = Place { window, id: from.number()?, slot: from.number()?.try_into().ok()? };
        Some(Self {
            place,
            generation: from.number()?,
            sequence: from.number()?,
            written: UNIX_EPOCH.checked_add(Duration::from_millis(from.number()?))?,
            base: (from.number()?, from.number()?),
            path: from.path()?,
            root: from.path()?,
        })
    }
}

/// All of a text, ready to be protected.
pub fn whole(about: &About, text: &Contents) -> Vec<u8> {
    let mut to = Vec::with_capacity(text.text.len() + 1024);
    about.write(INSIDE, &mut to);
    // The mark is not part of the text, which can begin with the same bytes.
    number(&mut to, text.bom.into());
    number(&mut to, text.text.len() as u64);
    text.text.iter_chunks(..).for_each(|piece| to.extend(piece.as_bytes()));
    finish(to)
}

/// The check comes last, and is about everything before it.
fn finish(mut record: Vec<u8>) -> Vec<u8> {
    let (check, _) = print(std::iter::once(&record[..]));
    number(&mut record, check);
    record
}

/// Nothing if it is not exactly what was written for this place.
pub fn read_whole(record: &[u8], place: &Place) -> Option<(About, Contents)> {
    let mut rest = begin(record)?;
    let about = About::read(INSIDE, &mut rest).filter(|about| about.place == *place)?;
    let bom = rest.mark()?;
    let text = Contents { text: Rope::from(rest.words()?), bom };
    rest.0.is_empty().then_some((about, text))
}

/// Whether the record is this text.
pub fn is_whole(record: &[u8], about: &About, text: &Contents) -> bool {
    let read = || {
        let mut rest = begin(record)?;
        let found = About::read(INSIDE, &mut rest)?;
        let mut is_same = rest.mark()? == text.bom && rest.number()? == rest.0.len() as u64;
        for piece in text.text.iter_chunks(..) {
            is_same &= rest.take(piece.len() as u64)? == piece.as_bytes();
        }
        Some(is_same && rest.0.is_empty() && found.is(about))
    };
    read().unwrap_or(false)
}

/// What makes a newer text of the whole one in the same place.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub about: About,
    /// The text that it is made to, and the one that it makes. Both without the mark that a file can begin with, which
    /// they have in common.
    pub from: Print,
    pub to: Print,
    pub changes: Vec<Change>,
}

/// Changes, ready to be protected.
pub fn patch(patch: &Patch) -> Vec<u8> {
    let mut to = Vec::new();
    patch.about.write(INSIDE_CHANGES, &mut to);
    for it in [patch.from.0, patch.from.1, patch.to.0, patch.to.1, patch.changes.len() as u64] {
        number(&mut to, it);
    }
    for Change { from, to: end, bytes } in &patch.changes {
        [*from, *end, bytes.len()].into_iter().for_each(|it| number(&mut to, it as u64));
        to.extend(bytes);
    }
    finish(to)
}

/// Nothing if it is not exactly what was written for this place.
pub fn read_patch(record: &[u8], place: &Place) -> Option<Patch> {
    let mut rest = begin(record)?;
    let about = About::read(INSIDE_CHANGES, &mut rest).filter(|about| about.place == *place)?;
    let (from, to) = ((rest.number()?, rest.number()?), (rest.number()?, rest.number()?));
    let mut changes = Vec::new();
    // Each takes some of what is left, so a number that is too high ends by itself.
    for _ in 0..rest.number()? {
        let (from, end, length) = (rest.number()?.try_into().ok()?, rest.number()?.try_into().ok()?, rest.number()?);
        changes.push(Change { from, to: end, bytes: rest.take(length)?.to_vec() });
    }
    let is_sound = changes::is_sound(&changes, usize::try_from(from.1).ok()?);
    (rest.0.is_empty() && is_sound).then_some(Patch { about, from, to, changes })
}

impl Patch {
    /// The newer text. Nothing if this was made to another one, or something else comes out.
    pub fn apply(&self, whole: &Contents) -> Option<Contents> {
        let older = || whole.text.iter_chunks(..).map(str::as_bytes);
        if print(older()) != self.from || print(changes::made(older(), &self.changes)) != self.to {
            return None;
        }
        let length = usize::try_from(self.to.1).ok()?;
        let mut bytes = Vec::with_capacity(length);
        changes::made(older(), &self.changes).for_each(|piece| bytes.extend(piece));
        Some(Contents { text: Rope::from(String::from_utf8(bytes).ok()?), bom: whole.bom })
    }
}

fn begin(record: &[u8]) -> Option<Rest<'_>> {
    let (record, check) = record.split_at_checked(record.len().checked_sub(8)?)?;
    (print(std::iter::once(record)).0.to_le_bytes() == *check).then_some(Rest(record))
}

/// What comes before the protected part in its file.
pub fn head(sealed: &[u8]) -> Vec<u8> {
    let (check, length) = print(std::iter::once(sealed));
    let mut head = [OUTSIDE, FORMAT].concat();
    number(&mut head, length);
    number(&mut head, check);
    head
}

/// The protected part of a file, if that is whole.
pub fn unwrap(file: &[u8]) -> Result<&[u8], Unread> {
    let rest = file.strip_prefix(OUTSIDE).ok_or(Unread::Damaged)?;
    let Some(rest) = rest.strip_prefix(FORMAT) else {
        // A later version of the program may have written it, if it goes on like that.
        let is_later = rest
            .iter()
            .take(8)
            .position(|byte| *byte == b'\n')
            .is_some_and(|end| end > 0 && rest[..end].iter().all(u8::is_ascii_digit));
        let why = || io::Error::other("A later version of Xvibecode wrote it.");
        return Err(if is_later { Unread::NotNow(why()) } else { Unread::Damaged });
    };
    let mut rest = Rest(rest);
    let mut read = || Some((rest.number()?, rest.number()?));
    let (length, check) = read().ok_or(Unread::Damaged)?;
    if print(std::iter::once(rest.0)) == (check, length) { Ok(rest.0) } else { Err(Unread::Damaged) }
}
