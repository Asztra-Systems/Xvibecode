//! Git, as it is installed. This knows nothing of the window.
//!
//! Every call has a repository of its own and starts in its folder. Nothing goes through a
//! shell, and names of files go to Git byte for byte. Git finds no repository above the
//! folder, and none starts any more once the trust in it has ended.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use xvc_base::{Family, Leftover};

use crate::disk::{self, Contents};

/// More than this of a list of changes is not taken in.
const MOST_STATUS: usize = 64 * 1024 * 1024;
/// More than this of a diff is not shown.
const MOST_DIFF: usize = 4 * 1024 * 1024;
/// Of what Git has to say about a failure.
const MOST_SAID: usize = 4000;
/// Something that Git started can keep its output open for longer than Git runs.
const LINGER: Duration = Duration::from_secs(2);

/// These would lead Git to another repository than the one that is meant. They are set
/// when this program was started from a hook, for example.
const NOT_OURS: [&str; 18] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_EXTERNAL_DIFF",
    "GIT_GLOB_PATHSPECS",
    "GIT_GRAFT_FILE",
    "GIT_ICASE_PATHSPECS",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// The program. Looked for anew each time folders are looked at, as it can be installed
/// while the window is open.
pub fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let on_path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect::<Vec<_>>());
    let usual = [("ProgramFiles", r"Git\cmd"), ("LOCALAPPDATA", r"Programs\Git\cmd")];
    let usual = usual.iter().filter_map(|(folder, rest)| Some(PathBuf::from(std::env::var_os(folder)?).join(rest)));
    // A folder without its whole path would be looked for in the one that is in use.
    let folders = on_path.unwrap_or_default().into_iter().chain(usual).filter(|folder| folder.is_absolute());
    folders.map(|folder| folder.join(name)).find(|program| program.is_file())
}

/// Ends what runs, and keeps the rest from starting.
#[derive(Default)]
pub struct Stop {
    is_stopped: AtomicBool,
    running: Mutex<Option<Family>>,
}

impl Stop {
    pub fn stop(&self) {
        self.is_stopped.store(true, SeqCst);
        if let Some(family) = &*self.running.lock().unwrap() {
            family.stop();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.is_stopped.load(SeqCst)
    }
}

/// Why something did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Stopped,
    /// The folder is not trusted, or not in the window any more.
    Restricted,
    /// It is not as it was when it was asked for.
    Changed(String),
    /// In words for the user, and whether a terminal helps.
    Failed {
        why: String,
        needs_terminal: bool,
    },
}

impl Problem {
    pub fn failed(why: impl Into<String>) -> Self {
        Self::Failed { why: why.into(), needs_terminal: false }
    }

    pub fn text(&self) -> String {
        match self {
            Self::Stopped => "Stopped.".into(),
            Self::Restricted => "Git does not run here, as the folder is not trusted.".into(),
            Self::Changed(why) | Self::Failed { why, .. } => why.clone(),
        }
    }
}

struct Output {
    text: Vec<u8>,
    is_cut: bool,
}

struct Call<'a> {
    arguments: Vec<OsString>,
    input: Option<Vec<u8>>,
    most: usize,
    /// Exit codes that are answers. For a diff, 1 means that there is a difference.
    fine: &'a [i32],
    variables: Vec<(&'static str, String)>,
}

impl Call<'_> {
    fn new<const N: usize>(arguments: [&str; N]) -> Self {
        let arguments = arguments.iter().map(OsString::from).collect();
        Self { arguments, input: None, most: 1024 * 1024, fine: &[0], variables: Vec::new() }
    }

    /// One that only looks. It takes no lock, writes nothing back, and starts no helper
    /// that would stay behind to watch the folder.
    fn look<const N: usize>(arguments: [&str; N]) -> Self {
        let mut call = Self::new([
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "diff.autoRefreshIndex=false",
        ]);
        call.arguments.extend(arguments.iter().map(OsString::from));
        call
    }

    /// The names go in where no length is too much, and no name is taken for an option.
    fn over<'n>(arguments: &[&str], names: impl IntoIterator<Item = &'n Name>) -> Self {
        let mut call = Self::new(["--literal-pathspecs"]);
        call.arguments.extend(arguments.iter().map(OsString::from));
        call.arguments.extend(["--pathspec-from-file=-", "--pathspec-file-nul"].map(OsString::from));
        call.input = Some(names.into_iter().flat_map(|name| name.0.iter().copied().chain([0])).collect());
        call
    }
}

/// One repository, and the only way to start Git in it.
#[derive(Clone)]
pub struct Place {
    program: PathBuf,
    /// Resolved. The working tree, which is what a repository is known by here.
    pub folder: PathBuf,
    /// Where Git keeps what belongs to it. Of a linked working tree that is elsewhere.
    pub git_folder: PathBuf,
    /// Taken away with the trust, and when the folder leaves the window.
    is_allowed: Arc<AtomicBool>,
}

impl Place {
    /// Take the repository whose working tree is exactly this folder.
    pub fn open(program: PathBuf, folder: PathBuf, is_allowed: Arc<AtomicBool>, stop: &Stop) -> Result<Self, Problem> {
        let mut place = Self { program, git_folder: folder.join(".git"), folder, is_allowed };
        let found = place.run(Call::look(["rev-parse", "--show-toplevel", "--absolute-git-dir"]), stop)?;
        let found = String::from_utf8_lossy(&found.text).into_owned();
        let mut lines = found.lines().map(fs::canonicalize);
        let (Some(Ok(top)), Some(Ok(git_folder))) = (lines.next(), lines.next()) else {
            return Err(Problem::failed("Git does not say where its working tree is."));
        };
        // Its settings can name any other folder.
        if top != place.folder {
            let why = format!("Its working tree is another folder, {}. Open that one instead.", disk::shown(&top));
            return Err(Problem::failed(why));
        }
        place.git_folder = git_folder;
        Ok(place)
    }

    fn run(&self, call: Call, stop: &Stop) -> Result<Output, Problem> {
        if !self.is_allowed.load(SeqCst) {
            return Err(Problem::Restricted);
        }
        let mut command = Command::new(&self.program);
        command.args(&call.arguments).current_dir(disk::shown(&self.folder));
        command.stdin(if call.input.is_some() { Stdio::piped() } else { Stdio::null() });
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        NOT_OURS.iter().for_each(|name| _ = command.env_remove(name));
        // Nothing above the folder is meant, even if its own repository is gone by now.
        let above = self.folder.parent().map(disk::shown).unwrap_or_default();
        command.env("GIT_CEILING_DIRECTORIES", above);
        // Nobody could answer in a console that is not there. A window of the credential
        // manager still opens.
        command.env("GIT_TERMINAL_PROMPT", "0").env("LC_MESSAGES", "C");
        command.envs(call.variables);
        // A test uses nothing that belongs to whoever runs it.
        #[cfg(test)]
        command
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_NOSYSTEM", "1");
        without_console(&mut command);

        let mut child = {
            let mut running = stop.running.lock().unwrap();
            if stop.is_stopped() {
                return Err(Problem::Stopped);
            }
            let child = command.spawn().map_err(|error| Problem::failed(format!("Git did not start. {error}")))?;
            // The `git` on the path of Windows only starts another one, which would go on without
            // it. If this program ends before them, they still finish what they do.
            let family = Family::new(Leftover::Finish).ok();
            *running = family.filter(|family| family.adopt(&child).is_ok());
            child
        };
        let (text, said) = (gather(child.stdout.take(), call.most), gather(child.stderr.take(), MOST_SAID * 4));
        if let (Some(mut to), Some(input)) = (child.stdin.take(), call.input) {
            // It may not want all of it.
            std::thread::spawn(move || _ = to.write_all(&input));
        }
        // One that has more to say than is wanted waits for a reader and would never end.
        let mut is_cut = false;
        let ended = loop {
            if text.is_full() && !is_cut {
                is_cut = true;
                stop.running.lock().unwrap().as_ref().inspect(|family| family.stop());
            }
            if text.done.recv_timeout(Duration::from_millis(10)) == Err(RecvTimeoutError::Disconnected) {
                break child.wait();
            }
            // What it started can keep its output open when it has ended itself.
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(ended)) => break Ok(ended),
                Err(error) => break Err(error),
            }
        };
        *stop.running.lock().unwrap() = None;
        let ((text, is_more), (said, _)) = (text.take(), said.take());
        if stop.is_stopped() {
            return Err(Problem::Stopped);
        }
        let ended = ended.map_err(|error| Problem::failed(error.to_string()))?;
        match ended.code() {
            _ if is_cut => Ok(Output { text, is_cut }),
            // It may have ended before anybody saw that it says too much.
            Some(code) if call.fine.contains(&code) => Ok(Output { text, is_cut: is_more }),
            _ => {
                let said = if said.iter().all(u8::is_ascii_whitespace) { text } else { said };
                Err(explain(&String::from_utf8_lossy(&said)))
            }
        }
    }

    // Looking

    pub fn status(&self, stop: &Stop) -> Result<Status, Problem> {
        let mut call = Call::look(["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"]);
        call.most = MOST_STATUS;
        let output = self.run(call, stop)?;
        let mut status = Status::read(&output.text, output.is_cut);
        let is_there = |(name, _): &&(&str, _)| self.git_folder.join(name).exists();
        status.going_on = GOING_ON.iter().find(is_there).map(|(_, what)| *what);
        Ok(status)
    }

    /// The remotes, and what each branch follows.
    pub fn remotes(&self, stop: &Stop) -> Result<Remotes, Problem> {
        let list = self.run(Call::look(["remote", "-v"]), stop)?;
        let wanted = r"^(branch\..*\.(remote|merge|pushremote)|remote\.pushdefault|core\.sshcommand)$";
        let mut call = Call::look(["config", "-z", "--get-regexp", wanted]);
        // Nothing of that is set.
        call.fine = &[0, 1];
        let settings = self.run(call, stop)?;
        Ok(Remotes::read(&String::from_utf8_lossy(&list.text), &settings.text))
    }

    /// The difference between two versions of a file. The whole file is around it, unless
    /// that would be too much.
    pub fn diff(&self, name: &Name, from: Option<&Name>, side: &Side, stop: &Stop) -> Result<Diff, Problem> {
        for around in ["-U1000000", "-U3"] {
            let mut call = Call::look([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--find-renames",
                "--submodule=short",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                around,
            ]);
            call.most = MOST_DIFF;
            let path = name.path().ok_or_else(|| Problem::failed("Its name is not one that Windows can write."))?;
            // Without this a file with the name "-" would mean what comes in.
            let itself = Path::new(".").join(&path);
            let mut add = |words: &[&str]| call.arguments.extend(words.iter().map(OsString::from));
            match side {
                Side::Staged => add(&["--cached", "--"]),
                Side::Unstaged => add(&["--"]),
                Side::Conflict => add(&["HEAD", "--"]),
                Side::Untracked => {
                    add(&["--no-index", "--", "/dev/null"]);
                    call.arguments.push(itself.into());
                    call.fine = &[0, 1];
                }
                Side::Unsaved(text) => {
                    add(&["--no-index", "--"]);
                    call.arguments.extend([itself.into(), OsString::from("-")]);
                    call.fine = &[0, 1];
                    call.input = Some(text.bytes());
                }
            }
            if matches!(side, Side::Staged | Side::Unstaged | Side::Conflict) {
                call.arguments.push(path.into());
                call.arguments.extend(from.and_then(Name::path).map(OsString::from));
            }
            let output = self.run(call, stop)?;
            if !output.is_cut {
                return Ok(Diff::read(&output.text));
            }
        }
        Err(Problem::failed("The difference is too large to be shown here."))
    }

    /// What is ignored, as far as the two files in the usual places say.
    /// With the text of them, to see whether they changed.
    pub fn ignored(&self) -> (String, Gitignore) {
        let files = [self.git_folder.join("info").join("exclude"), self.folder.join(".gitignore")];
        let text = files.map(|file| fs::read_to_string(file).unwrap_or_default()).join("\n");
        let mut rules = GitignoreBuilder::new(&self.folder);
        // A line that is no rule leaves the others as they are.
        text.lines().for_each(|line| _ = rules.add_line(None, line));
        let ignored = rules.build().unwrap_or_else(|_| Gitignore::empty());
        (text, ignored)
    }

    // Changing the index and adding commits

    pub fn stage(&self, names: &[Name], stop: &Stop) -> Result<(), Problem> {
        self.run(Call::over(&["add"], names), stop).map(|_| ())
    }

    /// Take these back to how they are in HEAD, in the index alone. Before the first commit
    /// that means to take them out of it. Nothing in the working tree changes.
    pub fn unstage(&self, names: &[Name], stop: &Stop) -> Result<(), Problem> {
        self.run(Call::over(&["reset", "-q"], names), stop).map(|_| ())
    }

    /// Commit the index as it was seen, and nothing if it is another one by now.
    pub fn commit(&self, message: &str, seen: &Stamp, stop: &Stop) -> Result<(), Problem> {
        let now = self.status(stop)?;
        if now.is_cut {
            return Err(Problem::failed("There are too many changes to be sure of what is staged. Use a terminal."));
        }
        if now.stamp() != *seen {
            return Err(Problem::Changed("What is staged is not what you looked at any more. Look again.".into()));
        }
        let mut call = Call::new(["commit", "-q", "--cleanup=whitespace", "-F", "-"]);
        call.input = Some(message.as_bytes().to_vec());
        self.run(call, stop).map(|_| ())
    }

    // Remotes

    pub fn fetch(&self, remote: &str, stop: &Stop) -> Result<(), Problem> {
        let mut call = Call::new(["fetch", "--", remote]);
        call.variables = self.remotes(stop)?.ssh();
        self.run(call, stop).map(|_| ())
    }

    /// Only forward. With commits on both sides nothing happens.
    pub fn pull(&self, branch: &str, stop: &Stop) -> Result<(), Problem> {
        self.is_still_on(branch, stop)?;
        let remotes = self.remotes(stop)?;
        let Some((remote, theirs)) = remotes.follows(branch) else {
            return Err(Problem::Changed(format!("{branch} does not follow a branch of a remote any more.")));
        };
        let theirs = format!("refs/heads/{theirs}");
        let mut call = Call::new(["pull", "-q", "--ff-only", "--no-rebase", "--no-autostash", "--", remote, &theirs]);
        call.variables = remotes.ssh();
        self.run(call, stop).map(|_| ())
    }

    pub fn push(&self, branch: &str, to: &Target, stop: &Stop) -> Result<(), Problem> {
        self.is_still_on(branch, stop)?;
        let remotes = self.remotes(stop)?;
        // Without a plus sign in front, Git adds commits there and never takes one away.
        let what = format!("refs/heads/{branch}:refs/heads/{}", to.branch);
        let mut call = Call::new(["push", "-q"]);
        call.arguments.extend(to.is_new.then(|| "--set-upstream".into()));
        call.arguments.extend(["--", &to.remote, &what].map(OsString::from));
        call.variables = remotes.ssh();
        self.run(call, stop).map(|_| ())
    }

    fn is_still_on(&self, branch: &str, stop: &Stop) -> Result<(), Problem> {
        let mut call = Call::look(["symbolic-ref", "-q", "HEAD"]);
        call.fine = &[0, 1];
        let now = String::from_utf8_lossy(&self.run(call, stop)?.text).trim().to_owned();
        if now == format!("refs/heads/{branch}") {
            return Ok(());
        }
        Err(Problem::Changed(format!("{branch} is not the current branch any more, so nothing was done.")))
    }
}

/// What a file in Git's folder says about work that is not finished.
const GOING_ON: [(&str, &str); 6] = [
    ("rebase-merge", "A rebase"),
    ("rebase-apply", "A rebase"),
    ("MERGE_HEAD", "A merge"),
    ("CHERRY_PICK_HEAD", "A cherry-pick"),
    ("REVERT_HEAD", "A revert"),
    ("BISECT_LOG", "A bisect"),
];

// Processes

struct Gathered {
    text: Arc<Mutex<Vec<u8>>>,
    most: usize,
    done: Receiver<()>,
}

/// Read all of it on a thread of its own, but keep no more than `most`.
fn gather(from: Option<impl Read + Send + 'static>, most: usize) -> Gathered {
    let text = Arc::new(Mutex::new(Vec::new()));
    let (tell, done) = channel();
    let kept = text.clone();
    std::thread::spawn(move || {
        let (mut part, Some(mut from)) = (vec![0; 64 * 1024], from) else { return };
        while let Ok(read) = from.read(&mut part)
            && read > 0
        {
            let mut kept = kept.lock().unwrap();
            let room = (most + 1).saturating_sub(kept.len());
            kept.extend_from_slice(&part[..read.min(room)]);
        }
        drop(tell);
    });
    Gathered { text, most, done }
}

impl Gathered {
    fn is_full(&self) -> bool {
        self.text.lock().unwrap().len() > self.most
    }

    /// With whether there was more than was wanted.
    fn take(self) -> (Vec<u8>, bool) {
        _ = self.done.recv_timeout(LINGER);
        let mut text = std::mem::take(&mut *self.text.lock().unwrap());
        let is_more = text.len() > self.most;
        text.truncate(self.most);
        (text, is_more)
    }
}

#[cfg(windows)]
fn without_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn without_console(_: &mut Command) {}

// Status

/// The name of a file in a repository, as Git has it: from its top, with slashes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(pub Vec<u8>);

impl Name {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }

    /// Nothing if this system cannot have such a file.
    pub fn path(&self) -> Option<PathBuf> {
        let name = str::from_utf8(&self.0).ok()?;
        Some(name.split('/').filter(|part| !part.is_empty()).collect())
    }

    pub fn in_folder(folder: &Path, path: &Path) -> Option<Self> {
        let parts: Option<Vec<_>> = path.strip_prefix(folder).ok()?.iter().map(|part| part.to_str()).collect();
        Some(Self(parts?.join("/").into_bytes()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl What {
    fn read(letter: u8) -> Option<Self> {
        match letter {
            b'.' => None,
            b'A' | b'C' => Some(Self::Added),
            b'D' => Some(Self::Deleted),
            b'R' => Some(Self::Renamed),
            _ => Some(Self::Modified),
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflict => "!",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Untracked => "untracked",
            Self::Conflict => "in conflict",
        }
    }
}

/// One file that differs somewhere. Between HEAD and the index and between the index and
/// the working tree are two different things.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Change {
    pub name: Name,
    /// The name it had before.
    pub from: Option<Name>,
    pub staged: Option<What>,
    pub unstaged: Option<What>,
    /// What the index has: a mode and the hash of the bytes.
    index: String,
    /// A repository of its own inside of this one, which is not to be added by accident.
    pub is_repository: bool,
}

/// What a commit would be made of. If two are the same, so are the commits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    head: Option<String>,
    branch: Option<String>,
    staged: BTreeMap<Name, String>,
}

impl Stamp {
    /// Whether they differ in nothing but these files.
    pub fn differs_only_in(&self, other: &Self, names: &[Name]) -> bool {
        // There can be thousands on both sides.
        let names: HashSet<_> = names.iter().collect();
        let is_other = |(name, _): &(&Name, &String)| !names.contains(name);
        let is_same = self.staged.iter().filter(is_other).eq(other.staged.iter().filter(is_other));
        self.head == other.head && self.branch == other.branch && is_same
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The last commit. Nothing before the first one.
    pub head: Option<String>,
    /// Nothing if HEAD is detached.
    pub branch: Option<String>,
    /// What it follows, with the name of the remote.
    pub upstream: Option<String>,
    /// Commits that only this branch has, and those that only the other one has. Nothing if
    /// the other one is not there.
    pub apart: Option<(usize, usize)>,
    pub changes: Vec<Change>,
    /// "A merge", for example.
    pub going_on: Option<&'static str>,
    /// There are more than were taken in.
    pub is_cut: bool,
}

impl Status {
    fn read(text: &[u8], is_cut: bool) -> Self {
        let mut status = Self { is_cut, ..Self::default() };
        let mut entries: Vec<&[u8]> = text.split(|byte| *byte == 0).collect();
        // After the last end there is nothing, or a part of what was cut off.
        entries.pop();
        let mut entries = entries.into_iter();
        while let Some(entry) = entries.next() {
            match entry.first() {
                Some(b'#') => status.read_header(&String::from_utf8_lossy(entry)),
                Some(b'1' | b'2' | b'u') => {
                    let from = if entry[0] == b'2' { entries.next() } else { None };
                    status.changes.extend(read_change(entry, from));
                }
                Some(b'?') => {
                    let name = entry.get(2..).unwrap_or_default();
                    status.changes.push(Change {
                        name: Name(name.to_vec()),
                        from: None,
                        staged: None,
                        unstaged: Some(What::Untracked),
                        index: String::new(),
                        is_repository: name.ends_with(b"/"),
                    });
                }
                _ => {}
            }
        }
        status
    }

    fn read_header(&mut self, line: &str) {
        let Some((key, value)) = line.trim_start_matches("# ").split_once(' ') else { return };
        match key {
            "branch.oid" => self.head = (value != "(initial)").then(|| value.to_owned()),
            "branch.head" => self.branch = (value != "(detached)").then(|| value.to_owned()),
            "branch.upstream" => self.upstream = Some(value.to_owned()),
            "branch.ab" => {
                let mut counts = value.split(' ').map(|count| count.trim_start_matches(['+', '-']).parse().ok());
                self.apart = counts.next().flatten().zip(counts.next().flatten());
            }
            _ => {}
        }
    }

    pub fn stamp(&self) -> Stamp {
        let staged = self.changes.iter().filter(|change| change.staged.is_some());
        let mut all: BTreeMap<_, _> =
            staged.clone().map(|change| (change.name.clone(), change.index.clone())).collect();
        // With only one name of a renamed file, something would seem to come from elsewhere.
        all.extend(staged.filter_map(|change| Some((change.from.clone()?, String::new()))));
        Stamp { head: self.head.clone(), branch: self.branch.clone(), staged: all }
    }

    pub fn change(&self, name: &Name) -> Option<&Change> {
        self.changes.iter().find(|change| change.name == *name)
    }
}

/// An entry has fields between spaces, and then a name in which a space means nothing.
fn read_change(entry: &[u8], from: Option<&[u8]>) -> Option<Change> {
    let count = match entry[0] {
        b'1' => 8,
        b'2' => 9,
        _ => 10,
    };
    let mut fields = entry.splitn(count + 1, |byte| *byte == b' ');
    let start: Vec<&[u8]> = fields.by_ref().take(count).collect();
    let name = Name(fields.next()?.to_vec());
    let flags = start.get(1).filter(|flags| flags.len() == 2)?;
    if entry[0] == b'u' {
        let conflict = Some(What::Conflict);
        let index = start[2..].iter().map(|field| String::from_utf8_lossy(field)).collect::<Vec<_>>().join(" ");
        return Some(Change { name, from: None, staged: None, unstaged: conflict, index, is_repository: false });
    }
    let (staged, unstaged) = (What::read(flags[0]), What::read(flags[1]));
    let field = |at: usize| String::from_utf8_lossy(start[at]).into_owned();
    // The mode and the hash that the index has.
    let index = format!("{} {}", field(4), field(7));
    // A copy leaves the file that it was made of alone.
    let is_moved = staged == Some(What::Renamed) || unstaged == Some(What::Renamed);
    let from = from.filter(|_| is_moved).map(|from| Name(from.to_vec()));
    Some(Change { name, from, staged, unstaged, index, is_repository: false })
}

// Differences

/// Which two versions are compared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    /// HEAD and the index.
    Staged,
    /// The index and the working tree.
    Unstaged,
    /// HEAD and the working tree, in which both versions are.
    Conflict,
    /// Nothing and the working tree.
    Untracked,
    /// The working tree and what the editor has.
    Unsaved(Contents),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Same,
    Added,
    Removed,
    /// Something is left out here, or said about the line above.
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub mark: Mark,
    /// Its number before and after. 0 if it is not there.
    pub old: usize,
    pub new: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// Every line of it, without a mark in front.
    pub text: String,
    pub lines: Vec<Line>,
    /// Where each stretch of changed lines starts.
    pub changes: Vec<usize>,
    /// What there is to say if no line is different, or besides that.
    pub note: Option<String>,
}

impl Diff {
    pub fn nothing() -> Self {
        Self::read(b"")
    }

    fn read(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut diff = Self::default();
        let mut notes: Vec<String> = Vec::new();
        let (mut old, mut new) = (0, 0);
        // How many lines are still to come of this part, before and after.
        let mut left = (0, 0);
        let mut mode = "";
        for line in text.split_terminator('\n') {
            if left == (0, 0) {
                if let Some(part) = line.strip_prefix("@@ -") {
                    let mut ranges = part.split(" @@").next().unwrap_or_default().split(" +").map(range);
                    let (Some(before), Some(after)) = (ranges.next(), ranges.next()) else { continue };
                    if !diff.lines.is_empty() || before.0 > 1 {
                        diff.push(Mark::Note, 0, 0, "⋯");
                    }
                    (old, new, left) = (before.0, after.0, (before.1, after.1));
                } else if line.starts_with('\\') {
                    diff.push(Mark::Note, 0, 0, "No line break at the end");
                } else if line.starts_with("Binary files ") {
                    notes.push("This is a binary file, so its lines cannot be compared.".into());
                } else if let Some(name) = line.strip_prefix("rename from ") {
                    notes.push(format!("Renamed from {name}."));
                } else if let Some(old) = line.strip_prefix("old mode ") {
                    mode = old;
                } else if let Some(new) = line.strip_prefix("new mode ") {
                    notes.push(format!("Its mode changes from {mode} to {new}."));
                } else if line.starts_with("new file mode ") && !text.contains("\n@@ ") && !text.contains("\nBinary ") {
                    notes.push("This is a new and empty file.".into());
                }
                continue;
            }
            // One setting of Git leaves out the space of an empty line.
            let (sign, rest) = line.split_at_checked(1).unwrap_or((" ", ""));
            let rest = rest.strip_suffix('\r').unwrap_or(rest);
            match sign {
                "+" => {
                    diff.push(Mark::Added, 0, new, rest);
                    (new, left.1) = (new + 1, left.1.saturating_sub(1));
                }
                "-" => {
                    diff.push(Mark::Removed, old, 0, rest);
                    (old, left.0) = (old + 1, left.0.saturating_sub(1));
                }
                "\\" => diff.push(Mark::Note, 0, 0, "No line break at the end"),
                _ => {
                    diff.push(Mark::Same, old, new, rest);
                    (old, new) = (old + 1, new + 1);
                    left = (left.0.saturating_sub(1), left.1.saturating_sub(1));
                }
            }
        }
        if diff.are_only_line_ends() {
            notes.push("The lines are the same, only how they end differs.".into());
        }
        if diff.lines.is_empty() && notes.is_empty() {
            notes.push("There is no difference.".into());
        }
        diff.note = (!notes.is_empty()).then(|| notes.join(" "));
        diff
    }

    fn push(&mut self, mark: Mark, old: usize, new: usize, text: &str) {
        let is_changed = |mark: Mark| matches!(mark, Mark::Added | Mark::Removed);
        if is_changed(mark) && !self.lines.last().is_some_and(|last| is_changed(last.mark)) {
            self.changes.push(self.lines.len());
        }
        if !self.lines.is_empty() {
            self.text.push('\n');
        }
        // The editor would make another line of it.
        self.text.extend(text.chars().map(|letter| if letter == '\r' { '␍' } else { letter }));
        self.lines.push(Line { mark, old, new });
    }

    fn are_only_line_ends(&self) -> bool {
        let of = |mark: Mark| {
            let lines = self.text.split('\n').zip(&self.lines);
            lines.filter(move |(_, line)| line.mark == mark).map(|(text, _)| text)
        };
        !self.changes.is_empty() && of(Mark::Added).eq(of(Mark::Removed))
    }
}

/// "3,7" or "3", which is where a part starts and how many lines it has.
fn range(text: &str) -> (usize, usize) {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    (start.parse().unwrap_or(0), count.parse().unwrap_or(0))
}

// Remotes

/// Where a push goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub remote: String,
    pub branch: String,
    /// The branch follows it from then on.
    pub is_new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Push {
    To(Target),
    /// Not without asking: the branch follows nothing yet, or one with another name.
    Ask(Vec<Target>),
    NoRemote,
}

/// The remote and the branch there that a branch follows, and where it is pushed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Follows {
    remote: Option<String>,
    branch: Option<String>,
    push: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remotes {
    /// A name, and where it fetches from and pushes to. The last two can have a password in
    /// them and are never shown as they are.
    all: Vec<(String, String, String)>,
    branches: BTreeMap<String, Follows>,
    push_default: Option<String>,
    has_ssh: bool,
}

impl Remotes {
    fn read(list: &str, settings: &[u8]) -> Self {
        let mut remotes = Self::default();
        for line in list.lines() {
            let Some((name, rest)) = line.split_once('\t') else { continue };
            let at = remotes.all.iter().position(|(known, ..)| known == name).unwrap_or_else(|| {
                remotes.all.push((name.to_owned(), String::new(), String::new()));
                remotes.all.len() - 1
            });
            if let Some((url, _)) = rest.rsplit_once(" (fetch)") {
                remotes.all[at].1 = url.to_owned();
            } else if let Some((url, _)) = rest.rsplit_once(" (push)") {
                remotes.all[at].2 = url.to_owned();
            }
        }
        for setting in settings.split(|byte| *byte == 0) {
            let setting = String::from_utf8_lossy(setting);
            let Some((key, value)) = setting.split_once('\n') else { continue };
            let value = value.to_owned();
            match key {
                "remote.pushdefault" => remotes.push_default = Some(value),
                "core.sshcommand" => remotes.has_ssh = true,
                _ => {
                    let Some((branch, what)) = key.strip_prefix("branch.").and_then(|key| key.rsplit_once('.')) else {
                        continue;
                    };
                    let branch = remotes.branches.entry(branch.to_owned()).or_default();
                    match what {
                        "remote" => branch.remote = Some(value),
                        "merge" => branch.branch = value.strip_prefix("refs/heads/").map(str::to_owned),
                        _ => branch.push = Some(value),
                    }
                }
            }
        }
        remotes
    }

    pub fn names(&self) -> Vec<String> {
        self.all.iter().map(|(name, ..)| name.clone()).collect()
    }

    fn is_known(&self, name: &str) -> bool {
        self.all.iter().any(|(known, ..)| known == name)
    }

    /// The remote and the branch there that this one follows. A branch can also follow
    /// another one right here, which is no remote.
    pub fn follows(&self, branch: &str) -> Option<(&str, &str)> {
        let follows = self.branches.get(branch)?;
        let remote = follows.remote.as_deref().filter(|remote| self.is_known(remote))?;
        Some((remote, follows.branch.as_deref()?))
    }

    /// Where the branch goes. This is what "git push" does with its usual settings, and a
    /// question where that would refuse.
    pub fn push(&self, branch: &str) -> Push {
        let own = |remote: &str, is_new: bool| Target { remote: remote.into(), branch: branch.into(), is_new };
        let chosen = self.branches.get(branch).and_then(|follows| follows.push.as_ref()).or(self.push_default.as_ref());
        let chosen = chosen.filter(|remote| self.is_known(remote));
        match (self.follows(branch), chosen) {
            (_, _) if self.all.is_empty() => Push::NoRemote,
            (Some((remote, _)), Some(chosen)) if remote != chosen => Push::To(own(chosen, false)),
            (Some((remote, theirs)), _) if theirs == branch => Push::To(own(remote, false)),
            (Some((remote, theirs)), _) => {
                Push::Ask(vec![own(remote, true), Target { branch: theirs.into(), ..own(remote, false) }])
            }
            (None, Some(chosen)) => Push::Ask(vec![own(chosen, true)]),
            (None, None) => Push::Ask(self.all.iter().map(|(name, ..)| own(name, true)).collect()),
        }
    }

    /// The address without what may be secret in it.
    pub fn address(&self, remote: &str) -> String {
        let push = self.all.iter().find(|(name, ..)| name == remote).map(|(.., push)| push.as_str());
        without_secrets(push.unwrap_or_default())
    }

    /// GitHub, if a branch or else the first remote is there.
    pub fn github(&self, branch: Option<&str>) -> Option<GitHub> {
        let followed = branch.and_then(|branch| self.follows(branch)).map(|(remote, _)| remote);
        let first = ["origin"].into_iter().chain(self.all.iter().map(|(name, ..)| name.as_str()));
        let of =
            |remote: &str| self.all.iter().find(|(name, ..)| name == remote).and_then(|(_, url, _)| GitHub::read(url));
        match followed {
            Some(remote) => of(remote),
            None => first.into_iter().find_map(of),
        }
    }

    /// A question from ssh would wait for an answer in a console that nobody sees. So it is
    /// told to ask nothing, unless the user has chosen another way to start it.
    fn ssh(&self) -> Vec<(&'static str, String)> {
        let is_chosen =
            self.has_ssh || ["GIT_SSH", "GIT_SSH_COMMAND"].iter().any(|name| std::env::var_os(name).is_some());
        if is_chosen { Vec::new() } else { vec![("GIT_SSH_COMMAND", "ssh -o BatchMode=yes".into())] }
    }
}

/// A repository on GitHub. Its parts are checked, so an address made of them leads there
/// and nowhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHub {
    owner: String,
    name: String,
}

impl GitHub {
    pub fn read(remote: &str) -> Option<Self> {
        let rest = |scheme: &str| {
            let is_it = remote.get(..scheme.len())?.eq_ignore_ascii_case(scheme);
            is_it.then(|| &remote[scheme.len()..])
        };
        let (host, path) = if let Some(rest) = rest("https://").or_else(|| rest("http://")) {
            let (host, path) = rest.split_once('/')?;
            (host.strip_suffix(":443").unwrap_or(host), path)
        } else if let Some(rest) = rest("ssh://") {
            let (host, path) = rest.split_once('/')?;
            (host.strip_suffix(":22").or(host.strip_suffix(":443")).unwrap_or(host), path)
        } else if remote.contains("://") {
            return None;
        } else {
            // The short way to write it for ssh.
            remote.split_once(':')?
        };
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host).to_ascii_lowercase();
        if !["github.com", "www.github.com", "ssh.github.com"].contains(&host.as_str()) {
            return None;
        }
        let path = path.trim_start_matches('/').trim_end_matches('/');
        let (owner, name) = path.split_once('/')?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        let is_plain = |text: &str, others: &[u8], most: usize| {
            let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || others.contains(&byte);
            (1..=most).contains(&text.len()) && text.bytes().all(is_plain)
        };
        let is_name = is_plain(owner, b"-_", 64) && is_plain(name, b"-_.", 100) && !matches!(name, "." | "..");
        is_name.then(|| Self { owner: owner.into(), name: name.into() })
    }

    pub fn repository(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.name)
    }

    pub fn pull_requests(&self) -> String {
        format!("{}/pulls", self.repository())
    }

    /// Compare a branch with the one that the repository has set for that.
    pub fn compare(&self, branch: &str) -> String {
        let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte);
        let encode = |byte: u8| if is_plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") };
        format!("{}/compare/{}?expand=1", self.repository(), branch.bytes().map(encode).collect::<String>())
    }
}

// What went wrong

/// Take out what stands before the @ of an address, as that can be a password.
pub fn without_secrets(text: &str) -> String {
    let mut clean = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        clean.push_str(before);
        let end =
            after.find(|letter: char| letter.is_whitespace() || "/'\"<>?#".contains(letter)).unwrap_or(after.len());
        // A password that nobody encoded can have a slash in it.
        let word = after.find(|letter: char| letter.is_whitespace() || "'\"<>".contains(letter)).unwrap_or(after.len());
        rest = match after[..end].rfind('@').or_else(|| after[..word].rfind('@')) {
            Some(at) => &after[at + 1..],
            None => after,
        };
    }
    clean + rest
}

/// What Git said, with what that means here and what helps before it.
fn explain(said: &str) -> Problem {
    let said = without_secrets(said.trim());
    let has = |any: &[&str]| any.iter().any(|part| said.contains(part));
    let (why, needs_terminal) = if has(&["index.lock", ".lock': File exists"]) {
        (
            "The repository is locked. Another Git program is using it, or one ended without cleaning up. Nothing was changed.",
            false,
        )
    } else if has(&[
        "Please tell me who you are",
        "unable to auto-detect email",
        "empty ident name",
        "no email was given",
    ]) {
        (
            "Git does not know your name yet. In a terminal, set it with git config --global user.name and user.email. Nothing was committed.",
            true,
        )
    } else if has(&["dubious ownership"]) {
        ("The folder belongs to another user of this computer, so Git leaves it alone.", true)
    } else if has(&["[rejected]", "non-fast-forward", "fetch first"]) {
        ("The remote has commits that are not here, so nothing was pushed. Fetch, and look at them first.", false)
    } else if has(&["Not possible to fast-forward", "Diverging branches", "divergent branches"]) {
        (
            "Both sides have commits that the other one lacks, so nothing was pulled. Merge or rebase in a terminal.",
            true,
        )
    } else if has(&["would be overwritten by"]) {
        ("Files with changes here would have been overwritten, so nothing was pulled. Commit them first.", false)
    } else if has(&[
        "Authentication failed",
        "could not read Username",
        "could not read Password",
        "terminal prompts disabled",
        "Permission denied (",
        "Host key verification failed",
        "Invalid username or",
        "Invalid credentials",
    ]) {
        ("The remote wants to know who you are. Do the same once in a terminal, where you can answer.", true)
    } else if has(&[
        "Could not resolve host",
        "Failed to connect",
        "Connection timed out",
        "Connection refused",
        "Could not connect",
        "Couldn't connect",
    ]) {
        ("The remote cannot be reached.", false)
    } else if has(&[
        "does not appear to be a git repository",
        "Repository not found",
        "Could not read from remote repository",
    ]) {
        ("The remote is not there, or not for you.", false)
    } else {
        ("", false)
    };
    // The hints are about commands that nobody has typed here.
    let lines = said.lines().filter(|line| !line.starts_with("hint:"));
    let said = lines.collect::<Vec<_>>().join("\n").replace('\t', "    ");
    let mut said: String = said.trim().chars().take(MOST_SAID).collect();
    if said.is_empty() {
        said = "Git gave no reason.".into();
    }
    let why = if why.is_empty() { said } else { format!("{why}\n\n{said}") };
    Problem::Failed { why, needs_terminal }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Git as a user would type it, for what a test needs around it.
    pub fn git(folder: &Path, arguments: &[&str]) -> String {
        let mut command = Command::new(find().expect("Git is installed"));
        command.args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ]);
        command.args(arguments).current_dir(disk::shown(folder)).env("GIT_CONFIG_GLOBAL", "NUL");
        let output = command.env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(output.status.success(), "git {arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    /// A new repository with an identity of its own, and nothing in it.
    pub fn make(folder: &Path) {
        fs::create_dir_all(folder).unwrap();
        git(folder, &["init", "-q"]);
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.invalid"), ("core.autocrlf", "false")]
        {
            git(folder, &["config", key, value]);
        }
    }

    struct Test {
        folder: TempDir,
        stop: Stop,
    }

    impl Test {
        fn new() -> Self {
            Self { folder: tempfile::tempdir().unwrap(), stop: Stop::default() }
        }

        fn repository(&self, name: &str) -> Place {
            let folder = self.folder.path().join(name);
            make(&folder);
            self.place(&folder).unwrap()
        }

        fn place(&self, folder: &Path) -> Result<Place, Problem> {
            let (folder, allowed) = (fs::canonicalize(folder).unwrap(), Arc::new(AtomicBool::new(true)));
            Place::open(find().unwrap(), folder, allowed, &self.stop)
        }

        /// A bare one that nobody else knows, set up as the remote of this one.
        fn remote(&self, place: &Place) -> PathBuf {
            let folder = self.folder.path().join("remote.git");
            fs::create_dir(&folder).unwrap();
            git(&folder, &["init", "-q", "--bare"]);
            git(&place.folder, &["remote", "add", "origin", &disk::shown(&folder)]);
            folder
        }

        /// Every change: its letters in the index and in the working tree, and its name.
        fn status(&self, place: &Place) -> Vec<String> {
            let letter = |what: Option<What>| what.map_or(".", What::letter);
            let line = |change: &Change| {
                format!("{}{} {}", letter(change.staged), letter(change.unstaged), change.name.text())
            };
            place.status(&self.stop).unwrap().changes.iter().map(line).collect()
        }

        fn commit_all(&self, place: &Place, message: &str) {
            git(&place.folder, &["add", "-A"]);
            git(&place.folder, &["commit", "-q", "-m", message]);
        }

        fn commit(&self, place: &Place, message: &str) -> Result<(), Problem> {
            place.commit(message, &place.status(&self.stop).unwrap().stamp(), &self.stop)
        }

        fn diff(&self, place: &Place, name: &str, side: &Side) -> Diff {
            let change = place.status(&self.stop).unwrap().change(&named(name)).cloned();
            place.diff(&named(name), change.and_then(|change| change.from).as_ref(), side, &self.stop).unwrap()
        }
    }

    fn named(name: &str) -> Name {
        Name(name.as_bytes().to_vec())
    }

    fn put(place: &Place, name: &str, text: &str) {
        let path = place.folder.join(named(name).path().unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn why(result: Result<(), Problem>) -> String {
        result.unwrap_err().text()
    }

    /// The lines of a diff with the signs that are usual for it.
    fn marked(diff: &Diff) -> Vec<String> {
        let sign = |mark: Mark| match mark {
            Mark::Same => " ",
            Mark::Added => "+",
            Mark::Removed => "-",
            Mark::Note => "~",
        };
        diff.text.split('\n').zip(&diff.lines).map(|(text, line)| format!("{}{text}", sign(line.mark))).collect()
    }

    #[test]
    fn the_first_commit_has_what_was_staged() {
        let test = Test::new();
        let place = test.repository("new");
        assert_eq!(place.status(&test.stop).unwrap(), Status { branch: Some("main".into()), ..Status::default() });
        // Each of these means something else to a shell, to Git or to both.
        let names = ["-lead.txt", "[a-z] *.txt", "ünï ✓ 名前.txt", ":(top) x", "sp ace/in it.txt", "-"];
        let names: Vec<&str> = names.into_iter().filter(|name| !cfg!(windows) || !name.contains(['*', ':'])).collect();
        names.iter().for_each(|name| put(&place, name, name));
        put(&place, "a-other.txt", "not meant");
        put(&place, "[ab]-x.txt", "meant");
        let mut wanted: Vec<_> = names.iter().map(|name| named(name)).collect();
        wanted.push(named("[ab]-x.txt"));
        put(&place, "a-x.txt", "a pattern would find this one");
        place.stage(&wanted, &test.stop).unwrap();
        let staged = |test: &Test| test.status(&place).iter().filter(|line| line.starts_with('A')).count();
        assert_eq!(staged(&test), wanted.len());
        assert!(test.status(&place).contains(&".U a-x.txt".into()));
        place.unstage(&wanted[..1], &test.stop).unwrap();
        assert_eq!(staged(&test), wanted.len() - 1, "without a commit to go back to");
        place.stage(&wanted[..1], &test.stop).unwrap();
        test.commit(&place, "First line\n\n# not a comment\nüber ✓\n").unwrap();
        assert_eq!(git(&place.folder, &["log", "--format=%B"]).trim(), "First line\n\n# not a comment\nüber ✓");
        assert_eq!(git(&place.folder, &["ls-files", "-z"]).split_terminator('\0').count(), wanted.len());
        assert_eq!(test.status(&place), [".U a-other.txt", ".U a-x.txt"]);
    }

    #[test]
    fn a_commit_takes_the_index_and_not_what_was_written_since() {
        let (test, other) = (Test::new(), Test::new());
        let (place, second) = (test.repository("app"), other.repository("app"));
        for place in [&place, &second] {
            put(place, "src/main.rs", "one\n");
            test.commit_all(place, "start");
            put(place, "src/main.rs", "one\nstaged\n");
        }
        let main = [named("src/main.rs")];
        place.stage(&main, &test.stop).unwrap();
        put(&place, "src/main.rs", "one\nstaged\nlater\n");
        let of_second =
            (git(&second.folder, &["rev-parse", "HEAD"]), fs::read(second.git_folder.join("index")).unwrap());
        assert_eq!(test.status(&place), ["MM src/main.rs"]);

        let staged = test.diff(&place, "src/main.rs", &Side::Staged);
        assert_eq!((marked(&staged), staged.changes), (vec![" one".into(), "+staged".into()], vec![1]));
        let line = |mark, old, new| Line { mark, old, new };
        assert_eq!(staged.lines, [line(Mark::Same, 1, 1), line(Mark::Added, 0, 2)]);
        let unstaged = test.diff(&place, "src/main.rs", &Side::Unstaged);
        assert_eq!(marked(&unstaged), [" one", " staged", "+later"]);
        let editor = Side::Unsaved(Contents { text: "ONE\nstaged\nlater\n".into(), bom: false });
        assert_eq!(marked(&test.diff(&place, "src/main.rs", &editor)), ["-one", "+ONE", " staged", " later"]);

        test.commit(&place, "staged").unwrap();
        assert_eq!(git(&place.folder, &["show", "HEAD:src/main.rs"]), "one\nstaged\n");
        assert_eq!(fs::read_to_string(place.folder.join("src/main.rs")).unwrap(), "one\nstaged\nlater\n");
        assert_eq!(test.status(&place), [".M src/main.rs"]);
        let now = (git(&second.folder, &["rev-parse", "HEAD"]), fs::read(second.git_folder.join("index")).unwrap());
        assert_eq!(now, of_second, "the other one with the same names");
        assert_eq!(fs::read_to_string(second.folder.join("src/main.rs")).unwrap(), "one\nstaged\n");
    }

    #[test]
    fn an_index_that_changed_since_it_was_seen_is_not_committed() {
        let test = Test::new();
        let place = test.repository("app");
        ["a", "b"].iter().for_each(|name| put(&place, name, "1\n"));
        place.stage(&[named("a")], &test.stop).unwrap();
        let seen = place.status(&test.stop).unwrap().stamp();
        // The same file with other bytes looks the same in a list.
        put(&place, "a", "2\n");
        git(&place.folder, &["add", "a"]);
        let now = place.status(&test.stop).unwrap().stamp();
        assert!(matches!(place.commit("x", &seen, &test.stop), Err(Problem::Changed(_))));
        assert_eq!(place.status(&test.stop).unwrap().head, None);
        assert!(now.differs_only_in(&seen, &[named("a")]) && !now.differs_only_in(&seen, &[named("b")]));
        git(&place.folder, &["checkout", "-q", "-b", "other"]);
        assert!(matches!(place.commit("x", &now, &test.stop), Err(Problem::Changed(_))), "nor on another branch");
    }

    #[test]
    fn deletions_and_renames_go_in_and_out_of_the_index() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "old name.txt", "one\ntwo\nthree\n");
        put(&place, "gone.txt", "gone\n");
        test.commit_all(&place, "start");
        fs::rename(place.folder.join("old name.txt"), place.folder.join("-new.txt")).unwrap();
        fs::remove_file(place.folder.join("gone.txt")).unwrap();
        assert_eq!(test.status(&place), [".D gone.txt", ".D old name.txt", ".U -new.txt"]);
        let all = ["gone.txt", "old name.txt", "-new.txt"].map(named);
        place.stage(&all, &test.stop).unwrap();
        assert_eq!(test.status(&place), ["R. -new.txt", "D. gone.txt"]);
        let status = place.status(&test.stop).unwrap();
        assert_eq!(status.changes[0].from, Some(named("old name.txt")));
        let renamed = test.diff(&place, "-new.txt", &Side::Staged);
        assert_eq!((renamed.note.as_deref(), renamed.lines.len()), (Some("Renamed from old name.txt."), 0));
        assert_eq!(marked(&test.diff(&place, "gone.txt", &Side::Staged)), ["-gone"]);
        place.unstage(&[named("-new.txt"), named("old name.txt")], &test.stop).unwrap();
        assert_eq!(test.status(&place), ["D. gone.txt", ".D old name.txt", ".U -new.txt"]);
        place.stage(&all[1..], &test.stop).unwrap();
        test.commit(&place, "move").unwrap();
        assert_eq!(git(&place.folder, &["show", "--name-status", "--format=", "HEAD"]).lines().count(), 2);
        assert!(test.status(&place).is_empty());
    }

    #[test]
    fn looking_leaves_no_trace() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "a.txt", "one\n");
        test.commit_all(&place, "start");
        // Git would like to write down that the file is the same after all.
        put(&place, "a.txt", "one\n");
        let state = || {
            let mut all: Vec<_> = fs::read_dir(&place.git_folder).unwrap().map(|entry| entry.unwrap().path()).collect();
            all.sort();
            let written = |path: &PathBuf| fs::metadata(path).unwrap().modified().unwrap();
            all.iter().map(|path| (path.clone(), written(path))).collect::<Vec<_>>()
        };
        let before = state();
        assert!(test.status(&place).is_empty());
        test.diff(&place, "a.txt", &Side::Unstaged);
        place.remotes(&test.stop).unwrap();
        assert_eq!(state(), before);
    }

    #[test]
    fn what_was_cut_off_is_never_taken_for_all_of_it() {
        let take = |most| gather(Some(&b"four"[..]), most).take();
        assert_eq!((take(4), take(3)), ((b"four".to_vec(), false), (b"fou".to_vec(), true)));
    }

    #[test]
    fn every_kind_of_difference_can_be_shown() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "same.txt", "one\ntwo\n");
        put(&place, "bytes", "a\0b");
        test.commit_all(&place, "start");
        put(&place, "same.txt", "one\r\ntwo\r\n");
        put(&place, "bytes", "a\0c");
        put(&place, "-", "new\nfile");
        put(&place, "empty", "");
        let ends = test.diff(&place, "same.txt", &Side::Unstaged);
        assert_eq!(ends.note.as_deref(), Some("The lines are the same, only how they end differs."));
        assert!(test.diff(&place, "bytes", &Side::Unstaged).note.unwrap().contains("binary"));
        let new = test.diff(&place, "-", &Side::Untracked);
        assert_eq!(
            (marked(&new), new.note),
            (vec!["+new".into(), "+file".into(), "~No line break at the end".into()], None)
        );
        assert!(test.diff(&place, "empty", &Side::Untracked).note.unwrap().contains("empty"));
        assert!(test.diff(&place, "same.txt", &Side::Staged).note.unwrap().contains("no difference"));
        // Around a change in a very long file only a few lines are shown, and nothing at all
        // of one that is new and too long.
        let long: String = (0..400_000).map(|line| format!("line {line}\n")).collect();
        put(&place, "long", &long);
        test.commit_all(&place, "long");
        put(&place, "long", &long.replace("line 200000\n", "LINE\n"));
        let part = test.diff(&place, "long", &Side::Unstaged);
        assert_eq!((part.lines.len(), part.lines[0].mark, part.changes), (9, Mark::Note, vec![4]));
        put(&place, "more", &long);
        let problem = place.diff(&named("more"), None, &Side::Untracked, &test.stop).unwrap_err();
        assert!(problem.text().contains("too large"));
    }

    #[test]
    fn a_conflict_is_told_from_other_changes() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "a.txt", "one\n");
        test.commit_all(&place, "start");
        git(&place.folder, &["checkout", "-q", "-b", "side"]);
        put(&place, "a.txt", "side\n");
        test.commit_all(&place, "side");
        git(&place.folder, &["checkout", "-q", "main"]);
        put(&place, "a.txt", "main\n");
        test.commit_all(&place, "main");
        let mut merge = Command::new(find().unwrap());
        merge.args(["merge", "side"]).current_dir(disk::shown(&place.folder)).env("GIT_CONFIG_GLOBAL", "NUL");
        assert!(!merge.output().unwrap().status.success());
        assert_eq!(test.status(&place), [".! a.txt"]);
        assert_eq!(place.status(&test.stop).unwrap().going_on, Some("A merge"));
        let both = marked(&test.diff(&place, "a.txt", &Side::Conflict));
        assert!(both.contains(&" main".into()) && both.contains(&"+side".into()), "{both:?}");
        assert!(test.commit(&place, "too early").is_err());
        put(&place, "a.txt", "both\n");
        place.stage(&[named("a.txt")], &test.stop).unwrap();
        test.commit(&place, "merged").unwrap();
        assert_eq!(git(&place.folder, &["log", "-1", "--format=%p"]).split_whitespace().count(), 2);
    }

    #[test]
    fn commits_go_to_the_remote_and_come_from_it_only_forward() {
        let test = Test::new();
        let place = test.repository("mine");
        put(&place, "a.txt", "one\n");
        test.commit_all(&place, "one");
        let nothing = place.remotes(&test.stop).unwrap();
        assert_eq!((nothing.push("main"), nothing.names()), (Push::NoRemote, vec![]));
        let remote = test.remote(&place);
        let new = Target { remote: "origin".into(), branch: "main".into(), is_new: true };
        assert_eq!(place.remotes(&test.stop).unwrap().push("main"), Push::Ask(vec![new.clone()]));
        place.push("main", &new, &test.stop).unwrap();
        let status = place.status(&test.stop).unwrap();
        assert_eq!((status.upstream.as_deref(), status.apart), (Some("origin/main"), Some((0, 0))));
        let to = Target { is_new: false, ..new };
        assert_eq!(place.remotes(&test.stop).unwrap().push("main"), Push::To(to.clone()));

        // Someone else has it as well.
        git(test.folder.path(), &["clone", "-q", "remote.git", "theirs"]);
        let theirs = test.place(&test.folder.path().join("theirs")).unwrap();
        put(&theirs, "b.txt", "theirs\n");
        test.commit_all(&theirs, "theirs");
        git(&theirs.folder, &["push", "-q"]);
        place.fetch("origin", &test.stop).unwrap();
        assert_eq!(place.status(&test.stop).unwrap().apart, Some((0, 1)));
        assert!(!place.folder.join("b.txt").exists());
        place.pull("main", &test.stop).unwrap();
        assert!(place.folder.join("b.txt").exists());

        // Now both go on by themselves.
        put(&theirs, "b.txt", "more\n");
        test.commit_all(&theirs, "more of theirs");
        git(&theirs.folder, &["push", "-q"]);
        put(&place, "a.txt", "mine\n");
        test.commit_all(&place, "mine");
        put(&place, "a.txt", "not committed\n");
        let head = || git(&place.folder, &["rev-parse", "HEAD"]);
        let (before, there) = (head(), git(&remote, &["rev-parse", "main"]));
        assert!(why(place.push("main", &to, &test.stop)).starts_with("The remote has commits that are not here"));
        assert!(why(place.pull("main", &test.stop)).starts_with("Both sides have commits"));
        assert_eq!((head(), git(&remote, &["rev-parse", "main"])), (before, there));
        assert_eq!(fs::read_to_string(place.folder.join("a.txt")).unwrap(), "not committed\n");
        assert_eq!(git(&place.folder, &["stash", "list"]), "");
        assert_eq!(place.status(&test.stop).unwrap().apart, Some((1, 1)));
        // What was asked for is about a branch.
        git(&place.folder, &["checkout", "-q", "-b", "other"]);
        assert!(why(place.push("main", &to, &test.stop)).contains("not the current branch"));
        assert!(why(place.pull("main", &test.stop)).contains("not the current branch"));
        fs::remove_dir_all(&remote).unwrap();
        assert!(why(place.fetch("origin", &test.stop)).starts_with("The remote is not there"));
    }

    #[test]
    fn a_push_asks_where_git_would_refuse() {
        let of = |settings: &str| {
            let list = "origin\thttps://one (fetch)\norigin\thttps://one (push)\nfork\tx (fetch) [blob:none]\nfork\ty (push)\n";
            Remotes::read(list, settings.replace('|', "\n").replace(';', "\0").as_bytes())
        };
        let to = |remote: &str, branch: &str, is_new| Target { remote: remote.into(), branch: branch.into(), is_new };
        let plain = of("branch.a.b.remote|origin;branch.a.b.merge|refs/heads/a.b;");
        assert_eq!(plain.push("a.b"), Push::To(to("origin", "a.b", false)), "with dots in its name");
        assert_eq!(plain.push("new"), Push::Ask(vec![to("origin", "new", true), to("fork", "new", true)]));
        let other = of("branch.new.remote|origin;branch.new.merge|refs/heads/main;");
        assert_eq!(other.push("new"), Push::Ask(vec![to("origin", "new", true), to("origin", "main", false)]));
        let fork = of("branch.new.remote|origin;branch.new.merge|refs/heads/main;remote.pushdefault|fork;");
        assert_eq!(fork.push("new"), Push::To(to("fork", "new", false)));
        let local = of("branch.new.remote|.;branch.new.merge|refs/heads/main;");
        assert_eq!(local.follows("new"), None);
        assert_eq!((plain.address("fork"), plain.names()), ("y".into(), vec!["origin".into(), "fork".into()]));
    }

    #[test]
    fn git_is_not_started_once_the_trust_has_ended() {
        let test = Test::new();
        let place = test.repository("app");
        place.is_allowed.store(false, SeqCst);
        assert_eq!(place.status(&test.stop), Err(Problem::Restricted));
        assert_eq!(why(place.stage(&[named("a")], &test.stop)), Problem::Restricted.text());
        place.is_allowed.store(true, SeqCst);
        test.stop.stop();
        assert_eq!(place.status(&test.stop), Err(Problem::Stopped));
    }

    #[test]
    fn only_the_repository_of_the_folder_itself_is_taken() {
        let test = Test::new();
        let place = test.repository("outer");
        let inner = place.folder.join("inner");
        fs::create_dir(&inner).unwrap();
        assert!(test.place(&inner).is_err(), "the one around it is not meant");
        make(&inner);
        assert_eq!(test.place(&inner).unwrap().folder, inner);
        assert_eq!(test.status(&place), [".U inner/"]);
        assert!(place.status(&test.stop).unwrap().changes[0].is_repository);
        // Settings that come with a repository can name another working tree.
        git(&inner, &["config", "core.worktree", &disk::shown(&place.folder)]);
        assert!(test.place(&inner).err().unwrap().text().starts_with("Its working tree is another folder"));
        // A second working tree of the same repository keeps its data elsewhere.
        put(&place, "a.txt", "one\n");
        git(&place.folder, &["add", "a.txt"]);
        git(&place.folder, &["commit", "-q", "-m", "one"]);
        git(&place.folder, &["worktree", "add", "-q", "../linked"]);
        let linked = test.place(&test.folder.path().join("linked")).unwrap();
        assert_ne!(linked.git_folder, linked.folder.join(".git"));
        assert_eq!(linked.status(&test.stop).unwrap().branch.as_deref(), Some("linked"));
    }

    #[test]
    fn a_failure_is_explained_and_changes_nothing() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "a.txt", "one\n");
        fs::write(place.git_folder.join("index.lock"), "").unwrap();
        assert!(why(place.stage(&[named("a.txt")], &test.stop)).starts_with("The repository is locked."));
        assert!(place.git_folder.join("index.lock").exists(), "it may belong to someone");
        fs::remove_file(place.git_folder.join("index.lock")).unwrap();
        place.stage(&[named("a.txt")], &test.stop).unwrap();
        git(&place.folder, &["config", "user.useConfigOnly", "true"]);
        git(&place.folder, &["config", "--unset", "user.email"]);
        assert!(why(test.commit(&place, "x")).starts_with("Git does not know your name yet."));
        git(&place.folder, &["config", "user.email", "test@example.invalid"]);
        fs::write(place.git_folder.join("hooks/pre-commit"), "#!/bin/sh\necho 'the hook says no' >&2\nexit 1\n")
            .unwrap();
        // Elsewhere it would have to be made executable.
        #[cfg(windows)]
        assert_eq!(why(test.commit(&place, "x")), "the hook says no");
        assert_eq!(test.status(&place), ["A. a.txt"]);
    }

    #[test]
    fn stopping_ends_all_that_was_started() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "a.txt", "one\n");
        place.stage(&[named("a.txt")], &test.stop).unwrap();
        fs::write(place.git_folder.join("hooks/pre-commit"), "#!/bin/sh\ntouch started\nsleep 60\ntouch ended\n")
            .unwrap();
        let (seen, stop) = (place.status(&test.stop).unwrap().stamp(), Arc::new(Stop::default()));
        let commit = std::thread::spawn({
            let (place, stop) = (place.clone(), stop.clone());
            move || place.commit("x", &seen, &stop)
        });
        let since = std::time::Instant::now();
        while !place.folder.join("started").exists() && since.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let since = std::time::Instant::now();
        stop.stop();
        assert_eq!(commit.join().unwrap(), Err(Problem::Stopped));
        assert!(since.elapsed() < Duration::from_secs(10));
        assert_eq!(place.status(&test.stop).unwrap().head, None);
    }

    #[cfg(windows)]
    #[test]
    fn what_git_leaves_running_goes_on() {
        let test = Test::new();
        let place = test.repository("app");
        put(&place, "a.txt", "one\n");
        place.stage(&[named("a.txt")], &test.stop).unwrap();
        fs::write(
            place.git_folder.join("hooks/post-commit"),
            "#!/bin/sh\n(touch started; sleep 1; touch ended) >/dev/null 2>&1 &\n",
        )
        .unwrap();
        test.commit(&place, "x").unwrap();
        let since = std::time::Instant::now();
        while !place.folder.join("ended").exists() {
            assert!(since.elapsed() < Duration::from_secs(20), "it was cut off");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn github_is_known_by_its_exact_name() {
        let address = |remote: &str| GitHub::read(remote).map(|found| found.repository());
        let right = Some("https://github.com/some-one/a.repo".to_owned());
        for remote in [
            "https://github.com/some-one/a.repo.git",
            "https://github.com/some-one/a.repo",
            "https://github.com/some-one/a.repo/",
            "HTTPS://GitHub.com:443/some-one/a.repo.git",
            "https://user:secret@github.com/some-one/a.repo.git",
            "http://www.github.com/some-one/a.repo",
            "git@github.com:some-one/a.repo.git",
            "github.com:some-one/a.repo",
            "ssh://git@github.com/some-one/a.repo.git",
            "ssh://git@github.com:22/some-one/a.repo.git",
            "ssh://git@ssh.github.com:443/some-one/a.repo.git",
        ] {
            assert_eq!(address(remote), right, "{remote}");
        }
        for remote in [
            "https://github.com.example.com/a/b",
            "https://github.com@example.com/a/b",
            "https://example.com/github.com/a/b",
            "https://gitlab.com/a/b.git",
            "https://github.com/a",
            "https://github.com/a/b/c",
            "https://github.com/a/..",
            "https://github.com/a/b?x=1",
            "https://github.com/a/b#c",
            "https://github.com/a b/c",
            "https://github.com:8080/a/b",
            "file:///github.com/a/b",
            "ext::sh -c calc github.com:a/b",
            "javascript://github.com/a/b",
            r"C:\github.com\a\b",
            "../github.com/a/b",
            "",
        ] {
            assert_eq!(address(remote), None, "{remote}");
        }
        let found = GitHub::read("git@github.com:a/b.git").unwrap();
        assert_eq!(found.pull_requests(), "https://github.com/a/b/pulls");
        let compare = found.compare("fix/#12 50% ü&x=1");
        assert_eq!(compare, "https://github.com/a/b/compare/fix/%2312%2050%25%20%C3%BC%26x%3D1?expand=1");
    }

    #[test]
    fn a_password_in_an_address_is_never_shown() {
        for (text, clean) in [
            ("fatal: 'https://me:tok@en@host/x.git/' no", "fatal: 'https://host/x.git/' no"),
            ("https://token@host/a and ssh://git@host:22/b", "https://host/a and ssh://host:22/b"),
            ("https://me:pa/ss@host/a", "https://host/a"),
            ("https://host/a", "https://host/a"),
            ("mail me@host", "mail me@host"),
        ] {
            assert_eq!(without_secrets(text), clean);
        }
        assert!(!explain("fatal: unable to access 'https://me:secret@host/': x").text().contains("secret"));
    }
}
