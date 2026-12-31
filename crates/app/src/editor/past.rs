//! Past versions of the Editor's files: ten of each, whoever replaced them.
//!
//! The work is a thread's (reading, packing, the database:
//! `opentern_core::versions`). It keeps a copy of every file as it is, so
//! what another program or an agent's command replaces isn't lost with the
//! write: it watches the folder, and looks it over at launch, when an agent
//! starts a turn and around each of its steps. The app's own saves tell it
//! what they replaced. Nothing here holds up a save or can fail one: what goes
//! wrong is in the diagnostics log.
//!
//! Rules: autosaves are one version until five minutes without one, a save by
//! hand or somebody else's change; so are another program's writes a minute
//! apart or less, except across an agent's steps.

use super::diff;
use super::encoding::{self, Encoding};
use super::text::Text;
use super::write_whole;
use crate::app::App;
use crate::i18n::msg;
use crate::scripting::{Lang, scan_files};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use notify::{EventKind, RecursiveMode, Watcher, event::ModifyKind};
use opentern_core::versions::{self, By, Stat, Version, Versions};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// A file is read once nothing wrote to it for this long, or after this long
/// anyway: one being written isn't kept half done.
const SETTLED: Duration = Duration::from_millis(300);
const AT_LAST: Duration = Duration::from_secs(2);
/// A big file that's written to all the time (a data logger's) is left alone
/// this many times as long as taking it in took, so it's never much work.
const REST: u32 = 20;
/// The most of files not seen before that one look reads.
const MOST_READ: u64 = 256 << 20;
/// Folders watched one by one (Linux).
const FOLDERS: usize = 2_000;

/// What a file held.
#[derive(Clone)]
pub(crate) enum Held {
    Bytes(Vec<u8>),
    /// An open file's text, cheap to pass on.
    Text(Text, Encoding),
}

impl Held {
    fn bytes(self) -> Vec<u8> {
        match self {
            Held::Bytes(b) => b,
            Held::Text(t, enc) => encoding::encode(&t, enc).0,
        }
    }
}

/// A version to look at: its bytes, and its text beside what's there now.
pub(crate) struct View {
    pub id: i64,
    pub bytes: Vec<u8>,
    /// The file holds just this now.
    pub same: bool,
    pub text: Option<Lines>,
}

pub(crate) struct Lines {
    pub text: String,
    /// Each line's place in `text`, its end left out.
    pub at: Vec<std::ops::Range<usize>>,
    pub marks: diff::Marks,
    /// The longest line, in characters.
    pub widest: usize,
}

enum Msg {
    Folder(PathBuf),
    /// Look the folder over.
    Look,
    /// The app wrote a file: what was replaced (first what was on disk,
    /// written at `was`), and what's there now.
    Saved {
        name: String,
        was: Option<SystemTime>,
        old: Vec<Held>,
        new: Held,
        at: Option<SystemTime>,
        by: By,
    },
    /// A file may have changed; an agent wrote it.
    Sync(String),
    Wrote(String),
    Moved(String, String),
    /// An agent's step began (the file it named), and ended (well).
    Call(String, Option<String>),
    Answer(String, bool),
    List(String, Sender<Vec<Version>>),
    View(String, i64, Option<Held>, Sender<Option<View>>),
    /// From the watcher.
    Touched(Vec<PathBuf>, bool),
    End,
}

/// What the thread has found, for the menus.
#[derive(Default)]
struct Found {
    names: Mutex<HashSet<String>>,
    rev: AtomicU64,
}

pub(crate) struct Past {
    tx: Sender<Msg>,
    folder: PathBuf,
    found: Arc<Found>,
}

impl Drop for Past {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::End);
    }
}

impl Past {
    fn start(dir: PathBuf, folder: PathBuf, ctx: &egui::Context) -> Past {
        let (tx, rx) = unbounded();
        let found = Arc::new(Found::default());
        let w = Worker::new(dir, folder.clone(), found.clone(), ctx, tx.clone());
        let _ = std::thread::Builder::new()
            .name("opentern-versions".into())
            .spawn(move || w.run(rx));
        Past { tx, folder, found }
    }

    /// Whether a file has past versions.
    pub(crate) fn has(&self, file: &str) -> bool {
        self.found.names.lock().is_ok_and(|n| n.contains(file))
    }

    /// Another number once any file's versions changed.
    pub(crate) fn rev(&self) -> u64 {
        self.found.rev.load(Ordering::Acquire)
    }

    /// A file's versions, the newest first.
    pub(crate) fn list(&self, file: &str) -> Receiver<Vec<Version>> {
        let (tx, rx) = bounded(1);
        let _ = self.tx.send(Msg::List(file.into(), tx));
        rx
    }

    /// A version beside `now` (none: what's on disk).
    pub(crate) fn view(&self, file: &str, id: i64, now: Option<Held>) -> Receiver<Option<View>> {
        let (tx, rx) = bounded(1);
        let _ = self.tx.send(Msg::View(file.into(), id, now, tx));
        rx
    }
}

struct Worker {
    /// The workspace.
    dir: PathBuf,
    /// The files folder, as the watcher may call it, and as the database does.
    folder: PathBuf,
    real: PathBuf,
    key: String,
    store: Option<Versions>,
    /// The last thing tried went wrong, and the log has it.
    failed: bool,
    found: Arc<Found>,
    ctx: egui::Context,
    tx: Sender<Msg>,
    watcher: Option<notify::RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    /// Files (and the folder) written to: first and last when.
    dirty: HashMap<String, (Instant, Instant)>,
    /// Files that took a while to take in: not again before then (`REST`).
    resting: HashMap<String, Instant>,
    rescan: Option<(Instant, Instant)>,
    /// Agents' steps under way: the file named, and since when (ms).
    calls: HashMap<String, (Option<String>, i64)>,
    changed: bool,
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn nanos(t: Option<SystemTime>) -> i64 {
    let d = t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    d.map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

fn stat_of(m: &std::fs::Metadata) -> Stat {
    Stat {
        at: nanos(m.modified().ok()),
        size: m.len(),
    }
}

/// When `(first, last)` written to is time to look.
fn due((first, last): (Instant, Instant)) -> Instant {
    (last + SETTLED).min(first + AT_LAST)
}

impl Worker {
    fn new(dir: PathBuf, folder: PathBuf, found: Arc<Found>, ctx: &egui::Context, tx: Sender<Msg>) -> Worker {
        Worker {
            dir,
            real: folder.clone(),
            folder,
            key: String::new(),
            store: None,
            failed: false,
            found,
            ctx: ctx.clone(),
            tx,
            watcher: None,
            watched: HashSet::new(),
            dirty: HashMap::new(),
            resting: HashMap::new(),
            rescan: None,
            calls: HashMap::new(),
            changed: false,
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        self.enter();
        loop {
            self.publish();
            let files = self.dirty.iter().map(|(f, w)| self.ready(f, *w));
            let next = files.chain(self.rescan.map(due)).min();
            let msg = match next {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match msg {
                Ok(Msg::End) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(m) => self.take(m),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.settle();
        }
    }

    /// Something with the database; what goes wrong is noted once, until
    /// something goes right.
    fn with<T>(&mut self, f: impl FnOnce(&mut Versions, &str) -> opentern_core::Result<T>) -> Option<T> {
        let r = match &mut self.store {
            Some(v) => f(v, &self.key),
            none => Versions::open(&self.dir).and_then(|v| {
                let v = none.insert(v);
                v.tidy(now_ms())?;
                f(v, &self.key)
            }),
        };
        match r {
            Ok(x) => {
                self.failed = false;
                Some(x)
            }
            Err(e) => {
                if !std::mem::replace(&mut self.failed, true) {
                    crate::diag::note("Past versions weren't kept", &e.to_string());
                }
                None
            }
        }
    }

    /// Notes whether anything changed, for `publish`.
    fn put(&mut self, f: impl FnOnce(&mut Versions, &str) -> opentern_core::Result<bool>) {
        self.changed |= self.with(f).unwrap_or(false);
    }

    fn publish(&mut self) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        if let Some(names) = self.with(|v, k| v.names(k)) {
            if let Ok(mut n) = self.found.names.lock() {
                *n = names;
            }
            self.found.rev.fetch_add(1, Ordering::Release);
            self.ctx.request_repaint();
        }
    }

    /// Starts on a files folder.
    fn enter(&mut self) {
        self.key = self.folder.to_string_lossy().into_owned();
        self.dirty.clear();
        self.resting.clear();
        (self.rescan, self.watcher) = (None, None);
        self.watched.clear();
        if let Ok(mut n) = self.found.names.lock() {
            n.clear();
        }
        self.look();
        // What's there from last time.
        self.changed |= self.store.is_some();
    }

    fn take(&mut self, m: Msg) {
        match m {
            Msg::Folder(f) => {
                self.folder = f;
                self.enter();
            }
            Msg::Look => self.look(),
            Msg::Saved {
                name,
                was,
                old,
                new,
                at,
                by,
            } => self.saved(&name, was, old, new, at, by),
            Msg::Sync(name) => self.sync(&name, By::Other),
            Msg::Wrote(name) => self.sync(&name, By::Agent),
            Msg::Moved(from, to) => {
                let ms = now_ms();
                self.put(|v, k| v.moved(k, &from, &to, ms));
                self.rescan = Some((Instant::now(), Instant::now()));
            }
            Msg::Call(id, name) => {
                self.look();
                self.step();
                // (Ones whose answer never came.)
                if self.calls.len() > 200 {
                    self.calls.clear();
                }
                self.calls.insert(id, (name, now_ms() + 1));
            }
            Msg::Answer(id, well) => {
                let Some((name, since)) = self.calls.remove(&id) else {
                    return;
                };
                self.look();
                if let Some(name) = name.filter(|_| well) {
                    self.put(|v, k| v.agent_wrote(k, &name, since));
                }
                self.step();
            }
            Msg::List(name, tx) => {
                self.sync(&name, By::Other);
                self.publish();
                let list = self.with(|v, k| v.list(k, &name)).unwrap_or_default();
                let _ = tx.send(list);
                self.ctx.request_repaint();
            }
            Msg::View(name, id, now, tx) => {
                let path = self.folder.join(&name);
                let view = self.with(|v, _| v.read(id)).map(|b| view(id, b, now, &path));
                let _ = tx.send(view);
                self.ctx.request_repaint();
            }
            Msg::Touched(paths, moved) => self.touched(paths, moved),
            Msg::End => {}
        }
    }

    /// What an agent's next step does is a change of its own.
    fn step(&mut self) {
        if self.store.is_some() {
            self.with(|v, k| v.new_stretch(k));
        }
    }

    fn saved(
        &mut self,
        name: &str,
        was: Option<SystemTime>,
        old: Vec<Held>,
        new: Held,
        at: Option<SystemTime>,
        by: By,
    ) {
        self.dirty.remove(name);
        let ms = now_ms();
        let on_disk = nanos(was);
        for (i, held) in old.into_iter().enumerate() {
            // What was on disk is here already, if it's what was seen last.
            if i == 0 && self.with(|v, k| v.holds(k, name, on_disk)) == Some(true) {
                continue;
            }
            let b = held.bytes();
            let (at, who) = if i == 0 {
                (on_disk, By::Other)
            } else {
                (ms * 1_000_000, by)
            };
            let size = b.len() as u64;
            self.put(|v, k| v.changed(k, name, Some(&b), Stat { at, size }, who, ms));
        }
        let b = new.bytes();
        let stat = Stat {
            at: nanos(at),
            size: b.len() as u64,
        };
        self.put(|v, k| v.changed(k, name, Some(&b), stat, by, ms));
        // (The folder was made just now.)
        if self.watched.is_empty() {
            self.look();
        }
    }

    /// Takes in a file as it is on disk, if it isn't as last seen.
    fn sync(&mut self, name: &str, by: By) {
        self.dirty.remove(name);
        let path = self.folder.join(name);
        let ms = now_ms();
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                // (Not when the whole folder is away: a drive unplugged.)
                if e.kind() == std::io::ErrorKind::NotFound && self.folder.is_dir() && self.store.is_some() {
                    self.put(|v, k| v.gone(k, name, ms));
                }
                return;
            }
        };
        let stat = stat_of(&meta);
        if !meta.is_file() || self.with(|v, k| v.seen(k, name)).flatten() == Some(stat) {
            return;
        }
        let most = versions::Limits::default().raw;
        let bytes = match stat.size > most {
            true => None,
            false => match std::fs::read(&path) {
                Ok(b) => Some(b),
                Err(_) => return,
            },
        };
        // Written to meanwhile: once it's done.
        if std::fs::metadata(&path).map(|m| stat_of(&m)).ok() != Some(stat) {
            let now = Instant::now();
            self.dirty.insert(name.into(), (now, now));
            return;
        }
        self.put(|v, k| v.changed(k, name, bytes.as_deref(), stat, by, ms));
    }

    /// Looks the folder over: what changed, what's new and what's gone.
    fn look(&mut self) {
        self.rescan = None;
        if !self.folder.is_dir() {
            return;
        }
        let (files, dirs) = scan_files(&self.folder);
        self.watch(&dirs);
        // Nothing to keep, nothing made.
        if files.is_empty() && self.store.is_none() && !self.dir.join(versions::FILE).exists() {
            return;
        }
        let Some(known) = self.with(|v, k| v.known(k)) else {
            return;
        };
        let mut new = Vec::new();
        for f in &files {
            let Ok(stat) = std::fs::metadata(self.folder.join(f)).map(|m| stat_of(&m)) else {
                continue;
            };
            match known.get(f) {
                None => new.push((stat.size, f.as_str())),
                Some(k) if *k != stat => self.sync(f, By::Other),
                Some(_) => {}
            }
        }
        // (A folder of thousands of pictures isn't read through.)
        let left = too_much(&mut new);
        for (_, f) in new {
            self.sync(f, By::Other);
        }
        for f in left {
            if let Ok(m) = std::fs::metadata(self.folder.join(f)) {
                let (stat, ms) = (stat_of(&m), now_ms());
                self.put(|v, k| v.changed(k, f, None, stat, By::Other, ms));
            }
        }
        // (Ones the look leaves out, like hidden ones, are still there.)
        let there: HashSet<&String> = files.iter().collect();
        for f in known.keys().filter(|f| !there.contains(f)) {
            self.sync(f, By::Other);
        }
    }

    /// Watches the folder. On Linux each one in it that the Editor shows, by
    /// itself: a hidden one can hold thousands (`.venv`).
    fn watch(&mut self, dirs: &[String]) {
        if self.watcher.is_none() {
            let tx = self.tx.clone();
            self.watcher = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
                let Ok(e) = r else { return };
                let moved = match e.kind {
                    EventKind::Access(_) => return,
                    EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) => true,
                    _ => false,
                };
                let _ = tx.send(Msg::Touched(e.paths, moved));
            })
            .ok();
            self.watched.clear();
            self.real = self.folder.canonicalize().unwrap_or_else(|_| self.folder.clone());
        }
        let Some(w) = &mut self.watcher else { return };
        let one_by_one = cfg!(target_os = "linux");
        let mode = match one_by_one {
            true => RecursiveMode::NonRecursive,
            false => RecursiveMode::Recursive,
        };
        let all: Vec<PathBuf> = std::iter::once(self.folder.clone())
            .chain(dirs.iter().filter(|_| one_by_one).map(|d| self.folder.join(d)))
            .take(FOLDERS)
            .collect();
        self.watched.retain(|d| all.contains(d));
        for d in all {
            if !self.watched.contains(&d) && w.watch(&d, mode).is_ok() {
                self.watched.insert(d);
            }
        }
    }

    fn touched(&mut self, paths: Vec<PathBuf>, moved: bool) {
        let now = Instant::now();
        let again = |x: Option<(Instant, Instant)>| (x.map_or(now, |x| x.0), now);
        for p in paths {
            let rel = p.strip_prefix(&self.folder).or_else(|_| p.strip_prefix(&self.real));
            let Ok(rel) = rel else { continue };
            let parts: Option<Vec<&str>> = rel.iter().map(|c| c.to_str()).collect();
            let Some(parts) = parts else { continue };
            let name = parts.join("/");
            let out = parts
                .iter()
                .any(|c| *c == "__pycache__" || *c == ".git" || c.starts_with('.'));
            if out && self.with(|v, k| v.seen(k, &name)).flatten().is_none() {
                continue;
            }
            if Lang::of_file(&name).is_some() && !p.is_dir() {
                let e = again(self.dirty.get(&name).copied());
                self.dirty.insert(name, e);
            } else if moved {
                // A folder: whatever is in it.
                self.watched.remove(&self.folder.join(&name));
                self.rescan = Some(again(self.rescan));
            }
        }
    }

    /// When a file written to is taken in.
    fn ready(&self, file: &str, w: (Instant, Instant)) -> Instant {
        let rest = self.resting.get(file).copied();
        rest.map_or(due(w), |r| r.max(due(w)))
    }

    /// Sees to what's had time to settle.
    fn settle(&mut self) {
        let now = Instant::now();
        if self.rescan.is_some_and(|r| due(r) <= now) {
            self.look();
        }
        let done: Vec<String> = self
            .dirty
            .iter()
            .filter(|(f, w)| self.ready(f, **w) <= now)
            .map(|(f, _)| f.clone())
            .collect();
        self.resting.retain(|_, r| *r > now);
        for f in done {
            let from = Instant::now();
            self.sync(&f, By::Other);
            let took = from.elapsed();
            if took >= SETTLED / 10 {
                self.resting.insert(f, Instant::now() + took * REST);
            }
        }
    }
}

/// Sorts files by size, and takes out those past what one look reads.
fn too_much<'a>(new: &mut Vec<(u64, &'a str)>) -> Vec<&'a str> {
    new.sort();
    let mut sum = 0;
    let fit = new.iter().take_while(|(size, _)| {
        sum += size;
        sum <= MOST_READ
    });
    let fit = fit.count();
    new.split_off(fit).into_iter().map(|(_, f)| f).collect()
}

/// A version's bytes beside what the file holds now.
fn view(id: i64, bytes: Vec<u8>, now: Option<Held>, path: &Path) -> View {
    let now = now.map(Held::bytes).or_else(|| std::fs::read(path).ok());
    let same = now.as_ref() == Some(&bytes);
    let text = encoding::decode(bytes.clone()).map(|(text, _)| {
        let now = now.and_then(encoding::decode).map(|x| x.0);
        let a: Vec<&str> = text.split('\n').collect();
        let marks = match &now {
            Some(n) => diff::marks(&a, &n.split('\n').collect::<Vec<_>>()),
            None => diff::marks(&a, &a),
        };
        let mut from = 0;
        let mut at = Vec::with_capacity(a.len());
        for l in &a {
            at.push(from..from + l.trim_end_matches('\r').len());
            from += l.len() + 1;
        }
        let widest = a.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        Lines {
            at,
            marks,
            widest,
            text,
        }
    });
    View { id, bytes, same, text }
}

impl App {
    /// Starts the keeping, and follows the files folder (each logic pass).
    pub(crate) fn tend_past(&mut self) {
        let folder = self.scripts_dir();
        match &mut self.past {
            Some(p) if p.folder == folder => {}
            Some(p) => {
                p.folder = folder.clone();
                let _ = p.tx.send(Msg::Folder(folder));
            }
            None => self.past = Some(Past::start(self.store.dir().to_path_buf(), folder, &self.egui_ctx)),
        }
    }

    fn tell_past(&self, m: Msg) {
        if let Some(p) = &self.past {
            let _ = p.tx.send(m);
        }
    }

    /// The app wrote a file: `old` is what was replaced, first what was on
    /// disk (written at `was`), then what wasn't saved.
    pub(super) fn past_saved(&self, file: &str, was: Option<SystemTime>, old: Vec<Held>, new: Held, by: By) {
        let path = self.scripts_dir().join(file);
        let at = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        self.tell_past(Msg::Saved {
            name: file.into(),
            was,
            old,
            new,
            at,
            by,
        });
    }

    /// A file was written or deleted without its old contents at hand.
    pub(super) fn past_sync(&self, file: &str) {
        self.tell_past(Msg::Sync(file.into()));
    }

    /// The app wrote a file for an agent.
    pub(crate) fn past_wrote(&self, file: &str) {
        self.tell_past(Msg::Wrote(file.into()));
    }

    pub(super) fn past_moved(&self, from: &str, to: &str) {
        self.tell_past(Msg::Moved(from.into(), to.into()));
    }

    /// An agent's turn begins.
    pub(crate) fn past_look(&self) {
        self.tell_past(Msg::Look);
    }

    /// An agent's step that may write files begins; `file` is the one it named.
    pub(crate) fn past_call(&self, id: &str, file: Option<String>) {
        self.tell_past(Msg::Call(id.into(), file));
    }

    pub(crate) fn past_answer(&self, id: &str, well: bool) {
        self.tell_past(Msg::Answer(id.into(), well));
    }

    /// "Past versions" can be chosen for this file.
    pub(crate) fn has_past(&self, file: &str) -> bool {
        self.past.as_ref().is_some_and(|p| p.has(file))
    }

    /// What an open file's text is now, unsaved changes too.
    pub(crate) fn held_now(&self, file: &str) -> Option<Held> {
        let docs = self.editor.docs.iter().chain(&self.editor.aside);
        docs.into_iter()
            .find(|d| d.key == file && d.lang != Lang::Image)
            .map(|d| Held::Text(d.text.clone(), d.encoding))
    }

    /// Puts a version back: a save like any other. What was on disk and what
    /// wasn't saved are versions then, and Undo takes it back.
    pub(crate) fn restore_version(&mut self, file: &str, bytes: Vec<u8>) -> Result<(), String> {
        if self.typing_view(file).is_some() {
            self.typing_finish();
        }
        self.open_in_editor(file);
        let ctx = self.egui_ctx.clone();
        let path = self.scripts_dir().join(file);
        let was = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let at = self.doc_index(file).filter(|i| {
            let d = &self.editor.docs[*i];
            d.lang != Lang::Image && !d.readonly
        });
        let mut old = Vec::new();
        if let Some(i) = at {
            self.editor.docs[i].commit_cell(&ctx);
            self.editor.docs[i].poll_table(&ctx, true);
        }
        match at.map(|i| &self.editor.docs[i]) {
            Some(d) if d.mtime == was => old.push(Held::Text(d.saved.clone(), d.encoding)),
            _ => old.extend(std::fs::read(&path).ok().map(Held::Bytes)),
        }
        if let Some(d) = at.map(|i| &self.editor.docs[i])
            && d.dirty()
        {
            // (With nothing on disk to go first.)
            if old.is_empty() {
                old.push(Held::Bytes(Vec::new()));
            }
            old.push(Held::Text(d.text.clone(), d.encoding));
        }
        write_whole(&path, &bytes).map_err(|e| msg!("Couldn't save: {e}"))?;
        self.past_saved(file, was, old, Held::Bytes(bytes.clone()), By::User);
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some(i) = at {
            let sel = self.code_selection(&ctx, egui::Id::new(("code", file)));
            let now = ctx.input(|i| i.time);
            let d = &mut self.editor.docs[i];
            match encoding::decode(bytes) {
                Some(text) => {
                    d.history.note(&d.text, sel, now);
                    d.reload(text, mtime);
                    d.warned = None;
                }
                // It isn't text: nothing to show.
                None => self.close_doc(i),
            }
        }
        self.typing.mine(file, mtime);
        self.file_written(file);
        self.editor.status = msg!("Restored {file}.");
        Ok(())
    }
}

/// The `versions` still's script, as it was at each save: when (minutes
/// ago), and what an agent wrote.
fn samples() -> Vec<(i64, bool, String)> {
    let v = |len: &str, more: &str| {
        format!(
            "//@version=6\nindicator(\"Momentum\", overlay = true)\n\n// Two averages and the trend between them.\nfast = ta.ema(close, {len})\nslow = ta.ema(close, 55)\n{more}\nplot(fast, \"Fast\", color.teal)\nplot(slow, \"Slow\", color.orange)\n"
        )
    };
    let up = "up = fast > slow\nbgcolor(up ? color.new(color.teal, 92) : na)\n";
    let atr = "atr = ta.atr(14)\nup = fast - slow > 0.25 * atr\nbgcolor(up ? color.new(color.teal, 92) : na)\nalertcondition(ta.crossover(fast, slow), \"Turned up\")\n";
    vec![
        (60 * 24 * 12, false, v("9", "")),
        (60 * 26, false, v("13", "")),
        (60 * 3, false, v("13", up)),
        (95, true, v("21", up)),
        (40, false, v("21", &format!("{up}label.new(bar_index, high, \"up\")\n"))),
        (4, false, v("21", atr)),
    ]
}

impl App {
    /// The `versions` stills: a script with a few past versions, open, and
    /// the dialog or its row's menu.
    pub(crate) fn still_past(&mut self, menu: bool) {
        const FILE: &str = "momentum.pine";
        self.tend_past();
        let dir = self.scripts_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE);
        // (The first look at the folder is over before these are written.)
        if let Some(p) = &self.past {
            let _ = p.list(FILE).recv();
        }
        for (ago, agent, text) in samples() {
            let at = SystemTime::now() - Duration::from_secs(ago as u64 * 60);
            let _ = std::fs::write(&path, &text);
            let _ = std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(at));
            let by = if agent { By::Agent } else { By::User };
            self.past_saved(FILE, None, Vec::new(), Held::Bytes(text.into_bytes()), by);
        }
        self.open_in_editor(FILE);
        self.editor.started = true;
        self.layout.tab = Some(crate::shell::Tab::Editor);
        match menu {
            true => self.still_menu = Some("file".into()),
            false => self.open_past(FILE),
        }
    }
}

#[cfg(test)]
mod tests;
