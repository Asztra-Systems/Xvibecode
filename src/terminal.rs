//! One terminal: a shell, everything it has written, and the threads between them.
//!
//! What the shell writes is read on one thread and parsed into the grid on
//! another. Only a little of it can wait in between, so a shell that writes
//! faster than that is held up, and the window is not. A third thread writes what
//! is typed, and the last one waits for the shell to end.

use std::cell::Cell;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use std::{env, mem, thread};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{Processor, Rgb, StdSyncHandler};
use floem::ViewId;
use floem::prelude::*;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};
use portable_pty::{CommandBuilder, MasterPty, PtyPair, PtySize, native_pty_system};

use crate::app::{Id, next_id};
use crate::disk;
use crate::theme::Colors;

/// The lines that are kept once they have left the screen.
const HISTORY: usize = 5_000;
/// How many reads of up to this many bytes wait to be parsed. A console writes each line by
/// itself, so most are far shorter.
const READS: usize = 1024;
const READ: usize = 4 * 1024;
/// What follows within such a moment is parsed together.
const MOMENT: Duration = Duration::from_millis(1);
/// Once the output has gone on for so long, more than about 80 pictures in a second are more
/// than anybody can see.
const FLOOD: Duration = Duration::from_millis(100);
const PICTURE: Duration = Duration::from_millis(12);
/// How many inputs wait for a shell that does not read them.
const INPUTS: usize = 1024;

/// A program that takes commands.
pub struct Shell {
    pub name: String,
    program: PathBuf,
    arguments: &'static [&'static str],
}

/// The shells that are installed, the one to start with first.
pub fn shells() -> &'static [Shell] {
    static SHELLS: LazyLock<Vec<Shell>> = LazyLock::new(find_shells);
    &SHELLS
}

#[cfg(windows)]
fn find_shells() -> Vec<Shell> {
    let known: [(_, _, _, &'static [&'static str]); 7] = [
        ("PowerShell", "ProgramFiles", r"PowerShell\7\pwsh.exe", &["-NoLogo"]),
        ("PowerShell", "LOCALAPPDATA", r"Microsoft\WindowsApps\pwsh.exe", &["-NoLogo"]),
        ("Windows PowerShell", "SystemRoot", r"System32\WindowsPowerShell\v1.0\powershell.exe", &["-NoLogo"]),
        ("Command Prompt", "SystemRoot", r"System32\cmd.exe", &[]),
        ("Git Bash", "ProgramFiles", r"Git\bin\bash.exe", &["--login", "-i"]),
        ("Git Bash", "LOCALAPPDATA", r"Programs\Git\bin\bash.exe", &["--login", "-i"]),
        ("Git Bash", "ProgramFiles(x86)", r"Git\bin\bash.exe", &["--login", "-i"]),
    ];
    let mut shells: Vec<Shell> = Vec::new();
    for (name, folder, program, arguments) in known {
        let Some(program) = env::var_os(folder).map(|folder| PathBuf::from(folder).join(program)) else { continue };
        // One from the Store is a link that only the system can follow.
        if program.symlink_metadata().is_ok() && shells.iter().all(|shell| shell.name != name) {
            shells.push(Shell { name: name.into(), program, arguments });
        }
    }
    shells
}

#[cfg(not(windows))]
fn find_shells() -> Vec<Shell> {
    let program = env::var_os("SHELL").map_or_else(|| "/bin/sh".into(), PathBuf::from);
    vec![Shell { name: disk::name(&program), program, arguments: &[] }]
}

/// How many characters fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.rows.into()
    }

    fn columns(&self) -> usize {
        self.columns.into()
    }
}

impl From<Size> for PtySize {
    fn from(size: Size) -> Self {
        Self { rows: size.rows, cols: size.columns, pixel_width: 0, pixel_height: 0 }
    }
}

enum Input {
    Text(Vec<u8>),
    Resize,
    End,
}

/// The console of the shell. Letting go of it ends what is attached to it.
enum Pty {
    NotYet,
    Open(Box<dyn MasterPty + Send>),
    Closed,
}

/// What the threads and the window share, apart from the grid.
pub struct Shared {
    input: SyncSender<Input>,
    pty: Mutex<Pty>,
    size: Mutex<Size>,
    /// Those of the window, for a program that asks.
    pub colors: Mutex<&'static Colors>,
    /// Tells that the grid is not as it was painted.
    pub changed: ExtSendTrigger,
    /// Nothing is told until it was painted again, so a hidden terminal is quiet.
    is_painted: AtomicBool,
    title: Mutex<String>,
    titled: ExtSendTrigger,
    is_title_known: AtomicBool,
}

impl Shared {
    fn tell_change(&self) {
        if self.is_painted.swap(false, SeqCst) {
            register_ext_trigger(self.changed);
        }
    }

    fn set_title(&self, title: String) {
        *self.title.lock().unwrap() = title;
        if self.is_title_known.swap(false, SeqCst) {
            register_ext_trigger(self.titled);
        }
    }

    /// The system can take its time for this.
    fn close(&self) {
        let pty = mem::replace(&mut *self.pty.lock().unwrap(), Pty::Closed);
        drop(pty);
    }
}

/// Hears from the grid while it is being written. It answers the questions that a
/// program may ask, and does nothing else for it: no clipboard, no commands.
#[derive(Clone)]
pub struct Answers(Arc<Shared>);

impl EventListener for Answers {
    fn send_event(&self, event: Event) {
        let shared = &self.0;
        let answer = match event {
            Event::PtyWrite(answer) => answer,
            Event::ColorRequest(index, answer) => {
                let colors = *shared.colors.lock().unwrap();
                let color = colors.terminal(index).to_rgba8();
                answer(Rgb { r: color.r, g: color.g, b: color.b })
            }
            Event::TextAreaSizeRequest(answer) => {
                let size = *shared.size.lock().unwrap();
                answer(WindowSize { num_lines: size.rows, num_cols: size.columns, cell_width: 8, cell_height: 16 })
            }
            Event::Title(title) => return shared.set_title(title),
            Event::ResetTitle => return shared.set_title(String::new()),
            _ => return,
        };
        // Waiting here would keep the shell waiting, which may be why it does not read.
        let _ = shared.input.try_send(Input::Text(answer.into_bytes()));
    }
}

pub type Grid = Term<Answers>;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// It starts once it is known how much fits.
    New,
    /// It starts when someone says so. This is what is left of one from last time.
    Waiting,
    Running,
    /// How it ended, or why it did not start.
    Ended(String),
}

pub struct Terminal {
    pub id: Id,
    pub root: Id,
    /// Where the shell was started, or will be. It may be somewhere else by now.
    pub folder: RwSignal<PathBuf>,
    pub shell: &'static Shell,
    /// Ends when the terminal is closed.
    scope: Scope,
    /// What the program calls itself, or the name of the shell.
    pub title: RwSignal<String>,
    pub state: RwSignal<State>,
    pub has_keyboard: RwSignal<bool>,
    /// What an input method is composing.
    pub unfinished: RwSignal<String>,
    /// Where it is shown now. Everything else stays when it is moved.
    pub view: Cell<Option<ViewId>>,
    pub grid: Arc<FairMutex<Grid>>,
    pub shared: Arc<Shared>,
    waiting: Cell<Option<Receiver<Input>>>,
}

impl Terminal {
    pub fn new(scope: Scope, root: Id, folder: PathBuf, shell: &'static Shell, colors: &'static Colors) -> Rc<Self> {
        let (input, waiting) = sync_channel(INPUTS);
        let size = Size { columns: 80, rows: 24 };
        let (changed, titled) = scope.enter(|| (ExtSendTrigger::new(), ExtSendTrigger::new()));
        let shared = Arc::new(Shared {
            input,
            pty: Mutex::new(Pty::NotYet),
            size: Mutex::new(size),
            colors: Mutex::new(colors),
            changed,
            is_painted: AtomicBool::new(true),
            title: Mutex::default(),
            titled,
            is_title_known: AtomicBool::new(true),
        });
        let config = Config { scrolling_history: HISTORY, osc52: Osc52::Disabled, ..Config::default() };
        let grid = Arc::new(FairMutex::new(Term::new(config, &size, Answers(shared.clone()))));
        let terminal = Rc::new(Self {
            id: next_id(),
            root,
            folder: scope.create_rw_signal(folder),
            shell,
            scope,
            title: scope.create_rw_signal(shell.name.clone()),
            state: scope.create_rw_signal(State::New),
            has_keyboard: scope.create_rw_signal(false),
            unfinished: scope.create_rw_signal(String::new()),
            view: Cell::new(None),
            grid,
            shared,
            waiting: Cell::new(Some(waiting)),
        });
        terminal.follow_title();
        terminal
    }

    /// Show what the program calls itself, but not every step of an animation.
    fn follow_title(self: &Rc<Self>) {
        let (shared, title, name) = (self.shared.clone(), self.title, &self.shell.name);
        let name = name.clone();
        self.scope.enter(|| {
            self.shared.titled.on_delivery(move || {
                let (shared, name) = (shared.clone(), name.clone());
                Timer::after(Duration::from_millis(100), move || {
                    shared.is_title_known.store(true, SeqCst);
                    let new = clean_title(&shared.title.lock().unwrap(), &name);
                    if title.try_with_untracked(|title| title.is_some_and(|title| *title != new)) {
                        title.set(new);
                    }
                });
            });
        });
    }

    pub fn is_live(&self) -> bool {
        self.state.with_untracked(|state| *state == State::Running)
    }

    /// Start the shell of one that waits. It is as large as it was shown last.
    pub fn begin(&self) {
        if let Some(waiting) = self.waiting.take() {
            self.start(waiting);
        }
    }

    /// Make it this large. The first time this also starts the shell.
    pub fn resize(&self, size: Size) {
        let before = mem::replace(&mut *self.shared.size.lock().unwrap(), size);
        if self.state.with_untracked(|state| *state == State::New) {
            self.begin();
        } else if before != size {
            // Without its threads there is only the grid left.
            match self.is_live() {
                true => _ = self.shared.input.try_send(Input::Resize),
                false => resize_grid(&mut self.grid.lock(), size),
            }
        }
    }

    fn start(&self, waiting: Receiver<Input>) {
        self.state.set(State::Running);
        let (state, name) = (self.state, self.shell.name.clone());
        let ended = self.scope.create_sender(move |how| state.set(State::Ended(how)));
        let (shell, folder) = (self.shell, self.folder.get_untracked());
        let (grid, shared) = (self.grid.clone(), self.shared.clone());
        thread::spawn(move || {
            ended(match run(shell, &folder, grid, &shared, waiting) {
                Ok(code) if code < 0x1_0000 => format!("{name} ended with exit code {code}."),
                // The codes that Windows gives are known in this form.
                Ok(code) => format!("{name} ended with exit code {code:#x}."),
                Err(why) => format!("{name} did not start. {why}"),
            });
        });
    }

    /// Send this to the shell as it is.
    pub fn send(&self, input: Vec<u8>) {
        if self.is_live() && !input.is_empty() {
            let _ = self.shared.input.try_send(Input::Text(input));
        }
    }

    /// Send what the user has typed, and show where it arrives.
    pub fn type_in(&self, input: Vec<u8>) {
        let mut grid = self.grid.lock();
        grid.selection = None;
        grid.scroll_display(Scroll::Bottom);
        drop(grid);
        self.repaint();
        self.send(input);
    }

    pub fn repaint(&self) {
        if let Some(view) = self.view.get() {
            view.request_paint();
        }
    }

    /// The grid, to paint it. What changes after this will be told.
    pub fn to_paint(&self) -> impl std::ops::Deref<Target = Grid> {
        self.shared.changed.track();
        self.shared.is_painted.store(true, SeqCst);
        self.grid.lock()
    }

    pub fn focus(&self) {
        if let Some(view) = self.view.get() {
            view.request_focus();
        }
    }

    /// End the shell and whatever runs in it.
    pub fn close(&self) {
        let shared = self.shared.clone();
        thread::spawn(move || shared.close());
        self.scope.dispose();
    }
}

/// Programs that are not told of a name use the path of the shell.
fn clean_title(title: &str, shell: &str) -> String {
    let title: String = title.chars().filter(|letter| !letter.is_control()).take(100).collect();
    let title = title.trim();
    let is_program = title.to_ascii_lowercase().ends_with(".exe");
    if title.is_empty() || is_program { shell.into() } else { title.into() }
}

/// Start the shell and stay until it has ended and everything it wrote is in the
/// grid. The answer is its exit code.
fn run(
    shell: &Shell,
    folder: &Path,
    grid: Arc<FairMutex<Grid>>,
    shared: &Arc<Shared>,
    input: Receiver<Input>,
) -> Result<u32, String> {
    // Without this check it would start in the home folder of the user.
    if !folder.is_dir() {
        return Err(format!("{} is not there any more.", disk::shown(folder)));
    }
    let size = *shared.size.lock().unwrap();
    resize_grid(&mut grid.lock(), size);
    let PtyPair { slave, master } = open_pty(size)?;
    let (reader, writer) = (master.try_clone_reader().map_err(says)?, master.take_writer().map_err(says)?);
    let mut command = CommandBuilder::new(&shell.program);
    command.args(shell.arguments);
    command.cwd(disk::shown(folder));
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "Xvibecode");
    command.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
    // Those of a terminal that Xvibecode was started from.
    for other in ["WT_SESSION", "WT_PROFILE_ID"] {
        command.env_remove(other);
    }
    let mut child = slave.spawn_command(command).map_err(says)?;
    drop(slave);
    let mut pty = shared.pty.lock().unwrap();
    // It can have been closed since.
    if matches!(*pty, Pty::NotYet) {
        *pty = Pty::Open(master);
    }
    drop(pty);

    let (read, reads) = sync_channel(READS);
    let reading = thread::spawn(move || self::read(reader, &read));
    let parsing = thread::spawn({
        let (grid, shared) = (grid.clone(), shared.clone());
        move || parse(&reads, &grid, &shared)
    });
    let writing = thread::spawn({
        let shared = shared.clone();
        move || write(&input, writer, &grid, &shared)
    });
    let status = child.wait();
    // What it left running in this console ends as well. The rest of what was
    // written still arrives.
    shared.close();
    let _ = (reading.join(), parsing.join());
    let _ = shared.input.send(Input::End);
    let _ = writing.join();
    status.map(|status| status.exit_code()).map_err(says)
}

/// The first call looks for a newer conpty.dll next to the program and in every
/// folder that libraries are looked for in. The current one is left out for that
/// time, since it can be a project that nobody trusts.
fn open_pty(size: Size) -> Result<PtyPair, String> {
    #[cfg(windows)]
    prepare_to_start_shells();
    #[cfg(windows)]
    look_for_libraries_here(false);
    let pty = native_pty_system().openpty(size.into());
    #[cfg(windows)]
    look_for_libraries_here(true);
    pty.map_err(says)
}

fn says(error: impl ToString) -> String {
    error.to_string()
}

/// Some programs start others so that Ctrl+C does nothing in them, and that goes on
/// to everything these start. In a shell it has to work.
#[cfg(windows)]
#[allow(unsafe_code)]
fn prepare_to_start_shells() {
    // SAFETY: without a handler the function only sets whether this process and the
    // ones it starts ignore Ctrl+C.
    unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn look_for_libraries_here(allowed: bool) {
    let nowhere: *const u16 = &0;
    let folder = if allowed { std::ptr::null() } else { nowhere };
    // SAFETY: the function takes null or a string that ends in a zero, and only reads it.
    unsafe { windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(folder) };
}

/// With another width the lines wrap at other places, and the grid lets go of what is
/// selected. The same text is selected again, except for a block, which is none then.
/// The top of what is seen stays there too, unless that is the end.
fn resize_grid(grid: &mut Grid, size: Size) {
    let top = Line(-(grid.grid().display_offset() as i32));
    let top = (top < Line(0)).then(|| in_text(grid, Point::new(top, Column(0))));
    let selected = grid.selection.as_ref().and_then(|selection| selection.to_range(&*grid));
    let wraps = size.columns() != grid.columns() && !grid.mode().contains(TermMode::ALT_SCREEN);
    let ends = selected.filter(|range| wraps && !range.is_block);
    let ends = ends.map(|range| [range.start, range.end].map(|end| in_text(grid, end)));
    grid.resize(size);
    if let Some([start, end]) = ends
        && let (Some(start), Some(end)) = (in_grid(grid, start), in_grid(grid, end))
    {
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        grid.selection = Some(selection);
    }
    if let Some(top) = top.and_then(|top| in_grid(grid, top)) {
        let back = grid.grid().display_offset() as i32;
        grid.scroll_display(Scroll::Delta(-top.line.0 - back));
    }
}

/// How many cells of a row have text, and whether its line goes on in the next one.
fn row(grid: &Grid, line: Line) -> (usize, bool) {
    let last = grid.grid()[line][grid.last_column()].flags;
    // A wide character that did not fit leaves a cell.
    let left = usize::from(last.contains(Flags::LEADING_WIDE_CHAR_SPACER));
    (grid.columns() - left, last.contains(Flags::WRAPLINE) && line < grid.bottommost_line())
}

/// The first row of the line that this row is part of.
fn first_row(grid: &Grid, mut line: Line) -> Line {
    while line > grid.topmost_line() && row(grid, line - 1).1 {
        line -= 1;
    }
    line
}

/// A place in the text, however it wraps: how many lines below the one with the cursor,
/// and how many cells into its line.
fn in_text(grid: &Grid, at: Point) -> (i32, usize) {
    let (first, cursor) = (first_row(grid, at.line), first_row(grid, grid.grid().cursor.point.line));
    let ends = |from: Line, to: Line| (from.0..to.0).filter(|line| !row(grid, Line(*line)).1).count() as i32;
    let before: usize = (first.0..at.line.0).map(|line| row(grid, Line(line)).0).sum();
    (ends(cursor, first) - ends(first, cursor), before + at.column.0)
}

fn in_grid(grid: &Grid, (lines, mut cells): (i32, usize)) -> Option<Point> {
    let mut line = first_row(grid, grid.grid().cursor.point.line);
    for _ in 0..-lines {
        // It can have left the lines that are kept.
        line = first_row(grid, (line > grid.topmost_line()).then(|| line - 1)?);
    }
    for _ in 0..lines {
        while row(grid, line).1 {
            line += 1;
        }
        line = (line < grid.bottommost_line()).then(|| line + 1)?;
    }
    loop {
        match row(grid, line) {
            (wide, _) if cells < wide => return Some(Point::new(line, Column(cells))),
            (wide, true) => (line, cells) = (line + 1, cells - wide),
            (_, false) => return Some(Point::new(line, grid.last_column())),
        }
    }
}

fn read(mut from: impl Read, to: &SyncSender<Vec<u8>>) {
    let mut buffer = vec![0; READ];
    while let Ok(length @ 1..) = from.read(&mut buffer) {
        if to.send(buffer[..length].to_vec()).is_err() {
            return;
        }
    }
}

fn parse(from: &Receiver<Vec<u8>>, grid: &FairMutex<Grid>, shared: &Shared) {
    let mut parser = Processor::<StdSyncHandler>::new();
    // Since when there was no pause.
    let mut since = Instant::now();
    loop {
        let asked = Instant::now();
        // A program can ask to be shown only once it is done. It gets a moment.
        let next = match parser.sync_timeout().sync_timeout() {
            Some(end) => from.recv_timeout(end.saturating_duration_since(asked)),
            None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if asked.elapsed() > PICTURE {
            since = Instant::now();
        }
        let mut grid = grid.lock();
        match &next {
            Ok(bytes) => {
                parser.advance(&mut *grid, bytes);
                from.try_iter().take(READS).for_each(|bytes| parser.advance(&mut *grid, &bytes));
            }
            Err(_) => parser.stop_sync(&mut *grid),
        }
        drop(grid);
        // Of a picture that is not finished nothing is in the grid yet, but others before it can be.
        shared.tell_change();
        if next == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        thread::sleep(if since.elapsed() < FLOOD { MOMENT } else { PICTURE });
    }
}

fn write(from: &Receiver<Input>, mut to: impl Write, grid: &FairMutex<Grid>, shared: &Shared) {
    let mut size = *shared.size.lock().unwrap();
    while let Ok(input) = from.recv() {
        match input {
            Input::Text(text) if to.write_all(&text).is_err() => return,
            Input::Text(_) => {}
            Input::Resize => {
                // Several can wait while a divider is dragged. Only the last one counts.
                let wanted = *shared.size.lock().unwrap();
                if mem::replace(&mut size, wanted) != wanted {
                    resize_grid(&mut grid.lock(), wanted);
                    if let Pty::Open(pty) = &*shared.pty.lock().unwrap() {
                        let _ = pty.resize(wanted.into());
                    }
                    shared.tell_change();
                }
            }
            Input::End => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use floem::window::Theme;

    use super::*;
    use crate::theme::ACCENTS;

    #[test]
    fn a_title_is_a_name_and_not_the_path_of_the_shell() {
        let shell = "PowerShell";
        assert_eq!(clean_title(r"C:\Program Files\PowerShell\7\pwsh.exe", shell), shell);
        assert_eq!(clean_title("  \t ", shell), shell);
        assert_eq!(clean_title("✳ Claude\u{7}\n Code", shell), "✳ Claude Code");
        assert_eq!(clean_title(&"x".repeat(5000), shell).len(), 100);
    }

    #[test]
    fn what_is_selected_stays_so_in_any_size() {
        let terminal = Terminal::new(Scope::new(), 0, PathBuf::new(), &shells()[0], ACCENTS[0].colors(Theme::Dark));
        let mut grid = terminal.grid.lock();
        grid.resize(Size { columns: 80, rows: 10 });
        let mut text = String::new();
        for line in 0..40 {
            let more = ["x".repeat(line * 7 % 190), "日本語 ".repeat(line % 23), String::new()];
            text += &format!("<{line}> {}{}|\r\n", more[line % 3], "end");
        }
        Processor::<StdSyncHandler>::new().advance(&mut *grid, text.as_bytes());
        let find = |grid: &Grid, what: &str| {
            let mut found = None;
            for line in grid.topmost_line().0..=grid.bottommost_line().0 {
                let cells: Vec<_> = (0..what.len()).map(|at| grid.grid()[Line(line)][Column(at)].c).collect();
                if cells.iter().collect::<String>() == what {
                    found = Some(Point::new(Line(line), Column(0)));
                }
            }
            found.expect("a line that begins like this")
        };
        let mut selection = Selection::new(SelectionType::Simple, find(&grid, "<11>"), Side::Left);
        selection.update(Point::new(find(&grid, "<36>").line, Column(3)), Side::Right);
        grid.selection = Some(selection);
        let before = grid.selection_to_string().expect("some text");
        assert!(before.starts_with("<11>") && before.ends_with("<36>") && before.contains("日本語"));
        for (columns, rows) in [(31, 10), (200, 4), (80, 30), (7, 3), (120, 25), (80, 10)] {
            resize_grid(&mut grid, Size { columns, rows });
            assert_eq!(grid.selection_to_string().as_ref(), Some(&before), "{columns} x {rows}");
        }
        // So does what is at the top, as long as there is enough below it.
        let top = |grid: &Grid| {
            let line = Line(-(grid.grid().display_offset() as i32));
            (0..4).map(|at| grid.grid()[line][Column(at)].c).collect::<String>()
        };
        let back = -find(&grid, "<12>").line.0;
        grid.scroll_display(Scroll::Delta(back));
        for (columns, rows) in [(31, 10), (200, 4), (45, 12), (80, 10)] {
            resize_grid(&mut grid, Size { columns, rows });
            assert_eq!(top(&grid), "<12>", "{columns} x {rows}");
        }
        grid.scroll_display(Scroll::Bottom);
        resize_grid(&mut grid, Size { columns: 50, rows: 10 });
        assert_eq!(grid.grid().display_offset(), 0);
        resize_grid(&mut grid, Size { columns: 80, rows: 10 });
        // The cursor can be above what is selected.
        Processor::<StdSyncHandler>::new().advance(&mut *grid, b"\x1b[H");
        resize_grid(&mut grid, Size { columns: 60, rows: 12 });
        assert_eq!(grid.selection_to_string(), Some(before));
    }

    #[test]
    fn a_picture_that_is_never_finished_is_shown_after_a_moment() {
        let terminal = Terminal::new(Scope::new(), 0, PathBuf::new(), &shells()[0], ACCENTS[0].colors(Theme::Dark));
        let (to, from) = sync_channel(READS);
        let (grid, shared) = (terminal.grid.clone(), terminal.shared.clone());
        let parsing = thread::spawn(move || parse(&from, &grid, &shared));
        to.send(b"\x1b[?2026hhalf of it".to_vec()).unwrap();
        let first = || terminal.grid.lock().grid()[Line(0)][Column(0)].c;
        let end = Instant::now() + Duration::from_secs(5);
        while first() != 'h' && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(first(), 'h');
        drop(to);
        parsing.join().unwrap();
    }

    #[test]
    fn pictures_are_shown_while_the_next_one_is_on_its_way() {
        let terminal = Terminal::new(Scope::new(), 0, PathBuf::new(), &shells()[0], ACCENTS[0].colors(Theme::Dark));
        let (to, from) = sync_channel(READS);
        let (grid, shared) = (terminal.grid.clone(), terminal.shared.clone());
        let parsing = thread::spawn(move || parse(&from, &grid, &shared));
        let writing = thread::spawn(move || {
            for _ in 0..100 {
                to.send(b"the end\x1b[?2026l\x1b[?2026hthe beginning".to_vec()).unwrap();
                thread::sleep(Duration::from_millis(5));
            }
        });
        let mut told = 0;
        while !writing.is_finished() {
            told += usize::from(!terminal.shared.is_painted.swap(true, SeqCst));
            thread::sleep(Duration::from_millis(5));
        }
        assert!(told > 10, "{told}");
        parsing.join().unwrap();
    }

    #[test]
    fn a_program_cannot_reach_the_clipboard_but_gets_its_other_answers() {
        let (input, waiting) = sync_channel(INPUTS);
        let terminal = Terminal::new(Scope::new(), 0, PathBuf::new(), &shells()[0], ACCENTS[0].colors(Theme::Dark));
        // The answers of this one come here.
        let shared = Arc::new(Shared {
            input,
            pty: Mutex::new(Pty::NotYet),
            size: Mutex::new(Size { columns: 80, rows: 24 }),
            colors: Mutex::new(ACCENTS[0].colors(Theme::Dark)),
            changed: terminal.shared.changed,
            is_painted: AtomicBool::new(false),
            title: Mutex::default(),
            titled: terminal.shared.titled,
            is_title_known: AtomicBool::new(false),
        });
        let config = Config { osc52: Osc52::Disabled, ..Config::default() };
        let mut grid = Term::new(config, &Size { columns: 80, rows: 24 }, Answers(shared));
        let mut parser = Processor::<StdSyncHandler>::new();
        parser.advance(&mut grid, b"\x1b]52;c;aGk=\x07\x1b]52;c;?\x07\x1b[6n\x1b]11;?\x07");
        let answers: Vec<_> = waiting
            .try_iter()
            .map(|input| if let Input::Text(text) = input { String::from_utf8(text).unwrap() } else { String::new() })
            .collect();
        let [place, color] = &answers[..] else { panic!("{answers:?}") };
        assert_eq!(place, "\x1b[1;1R");
        assert!(color.starts_with("\x1b]11;rgb:1d1d/1c1c/2424"), "{color}");
    }
}
