//! Undo/Redo of copies, moves, renames, trashing; overwritten local files return from the trash.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;

use crate::ops::{Kind, Operation, Overwrite, Queue, Target, Task};
use crate::remote::{Address, Ask};
use crate::vfs::{self, Fs};

/// A step's file system; a server is kept by address so Undo holds no connection open.
#[derive(Clone)]
pub enum Place {
    Here,
    Server { url: String, open: Weak<dyn Fs> },
}

impl Place {
    pub fn of(fs: &Arc<dyn Fs>) -> Self {
        // A server's id is its address.
        match fs.id().as_str() {
            "local" => Place::Here,
            url => Place::Server { url: url.to_owned(), open: Arc::downgrade(fs) },
        }
    }

    /// A tab's open connection, else a new one, `ask` answering its login. Blocks.
    fn open(&self, ask: &Ask) -> io::Result<Arc<dyn Fs>> {
        match self {
            Place::Here => Ok(Arc::new(vfs::Local)),
            Place::Server { url, open } => match open.upgrade() {
                Some(fs) => Ok(fs),
                None => {
                    let address = Address::parse(url).ok_or_else(|| io::Error::other(crate::t!("ops.undo.not_a_server", url = url)))?;
                    let (server, _) = crate::remote::connect(&address, ask.clone())?;
                    Ok(server)
                }
            },
        }
    }
}

#[derive(Clone)]
pub enum Step {
    /// Undone: copies trashed, `replaced` back from the trash, where it went since `at`.
    Copied { fs: Place, made: Vec<PathBuf>, replaced: Vec<PathBuf>, at: SystemTime },
    /// Undone: `(was, now)` moved back, `restore` out of the trash; `replaces`: what Redo goes over.
    Moved { from: Place, to: Place, moves: Vec<(PathBuf, PathBuf)>, restore: Vec<PathBuf>, replaces: Vec<PathBuf>, at: SystemTime },
    /// Moved to the trash at `at`: restored, once `displaced`, in their place since, went to the trash.
    Trashed { paths: Vec<PathBuf>, at: SystemTime, displaced: Vec<PathBuf> },
}

pub struct Undo {
    /// What was done: "Copy 3 items to /home/me".
    pub title: String,
    pub step: Step,
    /// The copy split into jobs it is of: the next job's step joins it.
    pub batch: Option<u64>,
}

impl Step {
    /// `other`, a later job of the same copy, added to this; given back if of another kind.
    fn join(&mut self, other: Step) -> Option<Step> {
        match (self, other) {
            (Step::Copied { made, replaced, at, .. }, Step::Copied { made: more, replaced: also, at: then, .. }) => {
                made.extend(more);
                replaced.extend(also);
                *at = (*at).min(then);
            }
            (Step::Moved { moves, restore, replaces, at, .. }, Step::Moved { moves: more, restore: also, replaces: too, at: then, .. }) => {
                moves.extend(more);
                restore.extend(also);
                replaces.extend(too);
                *at = (*at).min(then);
            }
            (_, other) => return Some(other),
        }
        None
    }
}

/// How many are kept.
const KEPT: usize = 20;

static DONE: Mutex<Vec<Undo>> = Mutex::new(Vec::new());
/// What was undone, newest last, for Redo; something new done drops it.
static UNDONE: Mutex<Vec<Undo>> = Mutex::new(Vec::new());

fn keep(list: &Mutex<Vec<Undo>>, undo: Undo) {
    let mut list = list.lock().unwrap();
    list.push(undo);
    if list.len() > KEPT {
        list.remove(0);
    }
}

pub fn remember(title: String, step: Step) {
    remember_in(title, step, None);
}

/// As `remember`; a step of the newest one's `batch` joins it, which takes `title`.
pub fn remember_in(title: String, step: Step, batch: Option<u64>) {
    let mut done = DONE.lock().unwrap();
    let left = match done.last_mut().filter(|last| batch.is_some() && last.batch == batch) {
        Some(last) => {
            let left = last.step.join(step);
            if left.is_none() {
                last.title = title.clone();
            }
            left
        }
        None => Some(step),
    };
    drop(done);
    if let Some(step) = left {
        keep(&DONE, Undo { title, step, batch });
    }
    // Tests run side by side: one's copy would drop another's Redo.
    #[cfg(not(test))]
    UNDONE.lock().unwrap().clear();
}

/// The newest, to undo now.
pub fn take() -> Option<Undo> {
    DONE.lock().unwrap().pop()
}

/// The newest undone, to do again now.
pub fn take_undone() -> Option<Undo> {
    UNDONE.lock().unwrap().pop()
}

/// What undoes `step` in its turn; none for a server's copies, removed for good.
fn reverse(step: &Step) -> Option<Step> {
    let now = SystemTime::now();
    Some(match step {
        // Moved to the trash: back from it.
        Step::Copied { fs: Place::Here, made, replaced, .. } => Step::Trashed { paths: made.clone(), at: now, displaced: replaced.clone() },
        Step::Copied { .. } => return None,
        Step::Moved { from, to, moves, restore, replaces, .. } => Step::Moved {
            from: to.clone(),
            to: from.clone(),
            moves: moves.iter().map(|(was, now)| (now.clone(), was.clone())).collect(),
            restore: replaces.clone(),
            replaces: restore.clone(),
            at: now,
        },
        // Back from the trash: to it again.
        Step::Trashed { paths, displaced, .. } => Step::Copied { fs: Place::Here, made: paths.clone(), replaced: displaced.clone(), at: now },
    })
}

/// Undoes or redoes `undo`, moves via `queue` unrecorded; false when queued, not done yet.
pub fn run(undo: Undo, queue: &Queue, redo: bool, ask: Ask) -> io::Result<bool> {
    let Undo { title: what, step, .. } = undo;
    let reversed = reverse(&step);
    let kept = (what.clone(), step.clone());
    let queued = matches!(step, Step::Moved { .. });
    let title = match redo {
        true => crate::t!("ops.redo.title", what = what),
        false => crate::t!("ops.undo.title", what = what),
    };
    let done = match step {
        // One gone already (a try before failed after it) is left out. Removed for good there, so what changed since stays.
        Step::Copied { fs: fs @ Place::Server { .. }, made, at, .. } => {
            let since = at.checked_sub(vfs::CLOCK_SLACK).unwrap_or(at);
            let undone = fs.open(&ask).and_then(|fs| {
                let mut kept = Vec::new();
                for path in made.iter().filter(|path| fs.metadata(path).is_ok()) {
                    if vfs::remove_unchanged(&*fs, path, since)? {
                        kept.push(crate::t!("ops.undo.kept_changed", path = path.display()));
                    }
                }
                match kept.is_empty() {
                    true => Ok(()),
                    false => Err(io::Error::other(kept.join("\n"))),
                }
            });
            crate::activity::note(title, &undone);
            undone
        }
        // Found in the trash before the copies go there, as they have the same names.
        Step::Copied { made, replaced, at, .. } => {
            let undone = in_trash(&replaced, at).and_then(|back| {
                made.iter().filter(|path| std::fs::symlink_metadata(path).is_ok()).try_for_each(|path| to_trash(path))?;
                put_back(back)
            });
            crate::activity::note(title, &undone);
            undone
        }
        // A failure before anything is queued keeps it to try again, as the others.
        Step::Moved { from, to, moves, restore, at, .. } => (|| {
            let (from, to) = (from.open(&ask)?, to.open(&ask)?);
            // One no longer where it went (its move back skipped or cancelled) stays where it is.
            let moves: Vec<(PathBuf, PathBuf)> = moves.into_iter().filter(|(_, now)| to.metadata(now).is_ok()).collect();
            // A merged folder's, moved one by one, went with its last: made again.
            for parent in moves.iter().filter_map(|(was, _)| was.parent()) {
                make_dirs(&*from, parent)?;
            }
            for (was, now) in moves {
                // The same name goes into its folder; a renamed one gets its name back.
                let target = match (was.file_name() == now.file_name(), was.parent()) {
                    (true, Some(parent)) => Target::Into(parent.to_owned()),
                    _ => Target::As(was),
                };
                let back = Operation { kind: Kind::Move, from: to.clone(), sources: vec![now], to: from.clone(), target, overwrite: Overwrite::Ask };
                queue.push_reversal(back);
            }
            // After the moves back, the queue doing one at a time.
            if !restore.is_empty() {
                let run = move |_: &mut crate::ops::Report| in_trash(&restore, at).and_then(put_back).map(|()| String::new());
                queue.push_task(Task { title: crate::t!("ops.undo.restore_title", title = title), run: Box::new(run) });
            }
            Ok(())
        })(),
        // The queue notes its moves back.
        Step::Trashed { paths, at, displaced } => {
            let undone = in_trash(&paths, at).and_then(|back| {
                if back.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::NotFound, crate::t!("ops.undo.not_in_trash")));
                }
                displaced.iter().try_for_each(|path| to_trash(path))?;
                put_back(back)
            });
            crate::activity::note(title, &undone);
            undone
        }
    };
    match &done {
        Ok(()) => {
            if let Some(step) = reversed {
                keep(if redo { &DONE } else { &UNDONE }, Undo { title: what, step, batch: None });
            }
        }
        Err(_) => keep(if redo { &UNDONE } else { &DONE }, Undo { title: kept.0, step: kept.1, batch: None }),
    }
    done.map(|()| !queued)
}

/// `dir`, with the folders above it, made where gone.
fn make_dirs(fs: &dyn Fs, dir: &Path) -> io::Result<()> {
    if dir.as_os_str().is_empty() || fs.metadata(dir).is_ok() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        make_dirs(fs, parent)?;
    }
    fs.mkdir(dir)
}

/// Trashes `path` as F8; macOS's variant uses the system call, which says where, for Undo.
#[cfg(all(not(test), not(target_os = "macos")))]
pub fn to_trash(path: &Path) -> io::Result<()> {
    trash::delete(path).map_err(io::Error::other)
}

/// Where this app put things in the trash: `(was, there, when)`.
#[cfg(any(test, target_os = "macos"))]
pub(crate) static TRASHED: Mutex<Vec<(PathBuf, PathBuf, SystemTime)>> = Mutex::new(Vec::new());

/// Tests' trash: a folder of their own, the user's left alone.
#[cfg(test)]
pub fn to_trash(path: &Path) -> io::Result<()> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let bin = std::env::temp_dir().join(format!("sc-test-trash-{}", std::process::id()));
    std::fs::create_dir_all(&bin)?;
    let there = bin.join(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string());
    std::fs::rename(path, &there)?;
    TRASHED.lock().unwrap().push((path.to_owned(), there, SystemTime::now()));
    Ok(())
}

#[cfg(all(not(test), target_os = "macos"))]
pub fn to_trash(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let path = std::path::absolute(path)?;
    let text = path.to_str().ok_or_else(|| io::Error::other("the name is not UTF-8"))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(text));
    let mut there = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut there))
        .map_err(|err| io::Error::other(err.localizedDescription().to_string()))?;
    if let Some(there) = there.and_then(|url| url.path()) {
        TRASHED.lock().unwrap().push((path, PathBuf::from(there.to_string()), SystemTime::now()));
    }
    Ok(())
}

/// `path`, just put in the trash since `at`, back where it was.
pub fn take_back(path: &Path, at: SystemTime) -> io::Result<()> {
    put_back(in_trash_newest(&[path.to_owned()], at, true)?)
}

/// `paths`' trash items since `at`, the first of each (a later same-named one is another's).
fn in_trash(paths: &[PathBuf], at: SystemTime) -> io::Result<Vec<TrashedItem>> {
    in_trash_newest(paths, at, false)
}

#[cfg(all(not(test), any(windows, all(unix, not(target_os = "macos")))))]
type TrashedItem = trash::TrashItem;
#[cfg(any(test, target_os = "macos"))]
type TrashedItem = (PathBuf, PathBuf);
#[cfg(all(not(test), not(any(windows, unix))))]
type TrashedItem = ();

/// `paths`' trash items since `at`, the newest or first of each; gone ones left out.
#[cfg(all(not(test), any(windows, all(unix, not(target_os = "macos")))))]
fn in_trash_newest(paths: &[PathBuf], at: SystemTime, newest: bool) -> io::Result<Vec<trash::TrashItem>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let since = at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64) - 2;
    let mut items: Vec<trash::TrashItem> = trash::os_limited::list().map_err(io::Error::other)?;
    items.retain(|item| item.time_deleted >= since && paths.contains(&item.original_path()));
    items.sort_by_key(|item| if newest { -item.time_deleted } else { item.time_deleted });
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.original_path()));
    Ok(items)
}

#[cfg(all(not(test), any(windows, all(unix, not(target_os = "macos")))))]
fn put_back(items: Vec<trash::TrashItem>) -> io::Result<()> {
    match items.is_empty() {
        true => Ok(()),
        false => trash::os_limited::restore_all(items).map_err(io::Error::other),
    }
}

#[cfg(any(test, target_os = "macos"))]
fn in_trash_newest(paths: &[PathBuf], at: SystemTime, newest: bool) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let since = at - std::time::Duration::from_secs(2);
    let trashed = TRASHED.lock().unwrap();
    let mut found: Vec<(PathBuf, PathBuf)> = Vec::new();
    let order: Box<dyn Iterator<Item = &(PathBuf, PathBuf, SystemTime)>> = match newest {
        true => Box::new(trashed.iter().rev()),
        false => Box::new(trashed.iter()),
    };
    for (was, there, when) in order {
        if *when >= since && paths.contains(was) && there.exists() && !found.iter().any(|(seen, _)| seen == was) {
            found.push((was.clone(), there.clone()));
        }
    }
    Ok(found)
}

/// Each back where it was; one there since stays, and that one is not put back.
#[cfg(any(test, target_os = "macos"))]
fn put_back(items: Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    for (was, there) in items {
        if std::fs::symlink_metadata(&was).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: something of this name is there now", was.display())));
        }
        if let Some(parent) = was.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&there, &was)?;
        TRASHED.lock().unwrap().retain(|(_, kept, _)| *kept != there);
    }
    Ok(())
}

#[cfg(all(not(test), not(any(windows, unix))))]
fn in_trash_newest(_: &[PathBuf], _: SystemTime, _: bool) -> io::Result<Vec<()>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "the trash here cannot be undone"))
}

#[cfg(all(not(test), not(any(windows, unix))))]
fn put_back(_: Vec<()>) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This computer's files as a server's would be: another id.
    struct Server;

    impl Fs for Server {
        fn id(&self) -> String {
            "sftp://me@server.invalid".into()
        }
        fn metadata(&self, path: &Path) -> io::Result<vfs::Meta> {
            Local.metadata(path)
        }
        fn list(&self, dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
            Local.list(dir)
        }
        fn open(&self, path: &Path) -> io::Result<Box<dyn io::Read + Send>> {
            Local.open(path)
        }
        fn create(&self, path: &Path) -> io::Result<Box<dyn io::Write + Send>> {
            Local.create(path)
        }
        fn set_meta(&self, path: &Path, meta: &vfs::Meta) -> io::Result<()> {
            Local.set_meta(path, meta)
        }
        fn mkdir(&self, path: &Path) -> io::Result<()> {
            Local.mkdir(path)
        }
        fn remove(&self, path: &Path, is_dir: bool) -> io::Result<()> {
            Local.remove(path, is_dir)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            Local.rename(from, to)
        }
    }

    /// A step keeps no server's connection open; it uses the one a tab keeps.
    #[test]
    fn keeps_servers_by_address() {
        let server: Arc<dyn Fs> = Arc::new(Server);
        let place = Place::of(&server);
        assert_eq!(Arc::strong_count(&server), 1, "not held");
        assert!(Arc::ptr_eq(&place.open(&no_ask()).unwrap(), &server), "the open one");
        assert!(matches!(Place::of(&(Arc::new(Local) as Arc<dyn Fs>)), Place::Here));
        match &place {
            Place::Server { url, .. } => assert_eq!(url, "sftp://me@server.invalid"),
            Place::Here => panic!("a server's"),
        }
    }

    /// Tests' servers ask nothing.
    fn no_ask() -> Ask {
        Arc::new(|_| crate::remote::Reply::Cancel)
    }
    use crate::vfs::Local;
    use std::time::Duration;

    /// The undo list is the whole process's, other tests' too: this one's by its title.
    fn taken(title: &str) -> Option<Undo> {
        taken_from(&DONE, title)
    }

    fn taken_from(list: &Mutex<Vec<Undo>>, title: &str) -> Option<Undo> {
        let mut list = list.lock().unwrap();
        let at = list.iter().position(|undo| undo.title == title)?;
        Some(list.remove(at))
    }

    fn finish(queue: &Queue) {
        while !queue.jobs().iter().all(|job| job.status.finished()) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn moves_back_what_was_moved_and_renamed() {
        let dir = std::env::temp_dir().join(format!("sc-undo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("into")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        let queue = Queue::default();
        let local = || -> Arc<dyn Fs> { Arc::new(Local) };
        let moved = Operation { kind: Kind::Move, from: local(), sources: vec![dir.join("a.txt")], to: local(), target: Target::Into(dir.join("into")), overwrite: Overwrite::Ask };
        let title = moved.title();
        queue.push(moved);
        finish(&queue);
        assert!(dir.join("into/a.txt").exists());
        let renamed = Operation { kind: Kind::Move, from: local(), sources: vec![dir.join("b.txt")], to: local(), target: Target::As(dir.join("c.txt")), overwrite: Overwrite::Ask };
        let renamed_title = renamed.title();
        queue.push(renamed);
        finish(&queue);
        for title in [title, renamed_title.clone()] {
            run(taken(&title).expect("remembered"), &queue, false, no_ask()).unwrap();
        }
        finish(&queue);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a", "back in its folder");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b", "its name back");
        assert!(!dir.join("into/a.txt").exists() && !dir.join("c.txt").exists());
        // The move back is not remembered in its turn.
        assert!(DONE.lock().unwrap().iter().all(|undo| !undo.title.contains(&*dir.to_string_lossy())));
        // Redo renames it again, and Undo can undo that.
        run(taken_from(&UNDONE, &renamed_title).expect("undone"), &queue, true, no_ask()).unwrap();
        finish(&queue);
        assert!(dir.join("c.txt").exists() && !dir.join("b.txt").exists(), "renamed again");
        assert!(taken(&renamed_title).is_some(), "to undo again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_move_out_of_an_archive_is_not_undone_into_its_scratch() {
        let (taken_out, dir) = (crate::archive::fresh_scratch().unwrap(), std::env::temp_dir().join(format!("sc-undo-archive-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(taken_out.join("member.txt"), "m").unwrap();
        let local = || -> Arc<dyn Fs> { Arc::new(Local) };
        let moved = Operation { kind: Kind::Move, from: local(), sources: vec![taken_out.join("member.txt")], to: local(), target: Target::Into(dir.clone()), overwrite: Overwrite::Ask };
        let (title, queue) = (moved.title(), Queue::default());
        queue.push(moved);
        finish(&queue);
        assert!(dir.join("member.txt").exists() && taken(&title).is_none(), "moved, not to undo");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_move_back_that_cannot_start_stays_to_undo() {
        let dir = std::env::temp_dir().join(format!("sc-undo-blocked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("now.txt"), "n").unwrap();
        // Its folder was in one where a file is now.
        std::fs::write(dir.join("gone"), "").unwrap();
        let title = format!("Move {}", dir.display());
        let moves = vec![(dir.join("gone/sub/x.txt"), dir.join("now.txt"))];
        let step = Step::Moved { from: Place::Here, to: Place::Here, moves, restore: Vec::new(), replaces: Vec::new(), at: SystemTime::now() };
        assert!(run(Undo { title: title.clone(), step, batch: None }, &Queue::default(), false, no_ask()).is_err());
        assert!(taken(&title).is_some(), "kept to try again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_split_copys_steps_join() {
        let (early, late) = (SystemTime::UNIX_EPOCH, SystemTime::now());
        let copied = |name: &str, at| Step::Copied { fs: Place::Here, made: vec![name.into()], replaced: Vec::new(), at };
        let mut step = copied("a", late);
        assert!(step.join(copied("b", early)).is_none());
        let Step::Copied { made, at, .. } = &step else { unreachable!() };
        assert_eq!((made.clone(), *at), (vec![PathBuf::from("a"), PathBuf::from("b")], early));
        let trashed = Step::Trashed { paths: Vec::new(), at: late, displaced: Vec::new() };
        assert!(step.join(trashed).is_some());
    }

    #[test]
    fn undoing_a_copy_to_a_server_keeps_what_changed_there_since() {
        crate::l10n::set_language(Some("en"));
        let dir = std::env::temp_dir().join(format!("sc-undo-server-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("up/sub")).unwrap();
        let old = SystemTime::now() - std::time::Duration::from_secs(1000);
        for file in ["up/copied.txt", "up/sub/copied.txt", "alone.txt"] {
            std::fs::write(dir.join(file), "c").unwrap();
            std::fs::File::options().write(true).open(dir.join(file)).unwrap().set_modified(old).unwrap();
        }
        // Since the copy: a file written in sub (the server's clock a minute slow).
        let at = SystemTime::now() - std::time::Duration::from_secs(30);
        std::fs::write(dir.join("up/sub/later.txt"), "l").unwrap();
        std::fs::File::options().write(true).open(dir.join("up/sub/later.txt")).unwrap().set_modified(at - std::time::Duration::from_secs(60)).unwrap();
        for folder in ["up/sub", "up"] {
            std::fs::File::open(dir.join(folder)).unwrap().set_modified(old).unwrap();
        }
        let server: Arc<dyn Fs> = Arc::new(crate::vfs::tests::NoLinks);
        let step = Step::Copied { fs: Place::of(&server), made: vec![dir.join("up"), dir.join("alone.txt")], replaced: Vec::new(), at };
        let err = run(Undo { title: "Copy".into(), step, batch: None }, &Queue::default(), false, no_ask()).unwrap_err();
        assert!(err.to_string().contains("up") && !err.to_string().contains("alone"), "{err}");
        assert!(dir.join("up/sub/later.txt").exists(), "the later file stays, its folders too");
        assert!(!dir.join("up/copied.txt").exists() && !dir.join("up/sub/copied.txt").exists() && !dir.join("alone.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_try_again_leaves_out_what_is_gone() {
        let dir = std::env::temp_dir().join(format!("sc-undo-again-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b"), "b").unwrap();
        let step = Step::Copied { fs: Place::Here, made: vec![dir.join("a"), dir.join("b")], replaced: Vec::new(), at: SystemTime::now() };
        assert!(run(Undo { title: "Copy".into(), step, batch: None }, &Queue::default(), false, no_ask()).unwrap());
        assert!(!dir.join("b").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn takes_back_the_version_it_put_in_the_trash() {
        let dir = std::env::temp_dir().join(format!("sc-undo-twice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.txt");
        let at = SystemTime::now();
        std::fs::write(&file, "first").unwrap();
        to_trash(&file).unwrap();
        // Later, another file of that name goes to the trash too.
        std::fs::write(&file, "second").unwrap();
        to_trash(&file).unwrap();
        put_back(in_trash(std::slice::from_ref(&file), at).unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "first");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn takes_back_what_went_over_files() {
        use std::fs::{create_dir_all, read_to_string, write};
        let dir = std::env::temp_dir().join(format!("sc-undo-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (src, dst) = (dir.join("src"), dir.join("dst"));
        for folder in [src.join("sub"), dst.join("sub"), src.join("merged"), dst.join("merged")] {
            create_dir_all(folder).unwrap();
        }
        for (path, text) in [("src/a.txt", "new a"), ("src/sub/b.txt", "new b"), ("src/sub/c.txt", "new c"), ("dst/a.txt", "old a"), ("dst/sub/b.txt", "old b"), ("dst/sub/keep.txt", "keep")] {
            write(dir.join(path), text).unwrap();
        }
        let read = |path: &str| read_to_string(dir.join(path)).ok();
        let queue = Queue::default();
        let local = || -> Arc<dyn Fs> { Arc::new(Local) };
        let copy = Operation { kind: Kind::Copy, from: local(), sources: vec![src.join("a.txt"), src.join("sub")], to: local(), target: Target::Into(dst.clone()), overwrite: Overwrite::All };
        let title = copy.title();
        queue.push(copy);
        finish(&queue);
        let new = |read: &dyn Fn(&str) -> Option<String>| {
            assert_eq!(read("dst/a.txt").as_deref(), Some("new a"));
            assert_eq!(read("dst/sub/b.txt").as_deref(), Some("new b"));
            assert_eq!(read("dst/sub/c.txt").as_deref(), Some("new c"));
        };
        let old = |read: &dyn Fn(&str) -> Option<String>| {
            assert_eq!(read("dst/a.txt").as_deref(), Some("old a"), "back from the trash");
            assert_eq!(read("dst/sub/b.txt").as_deref(), Some("old b"), "in a merged folder too");
            assert_eq!(read("dst/sub/c.txt"), None, "a new one in a merged folder goes");
        };
        new(&read);
        run(taken(&title).expect("remembered"), &queue, false, no_ask()).unwrap();
        old(&read);
        run(taken_from(&UNDONE, &title).expect("undone"), &queue, true, no_ask()).unwrap();
        new(&read);
        run(taken(&title).expect("redone"), &queue, false, no_ask()).unwrap();
        old(&read);
        assert_eq!(read("dst/sub/keep.txt").as_deref(), Some("keep"), "what was there alone stays");

        // A move over a file, and into a folder there already, which then goes from the source.
        write(dir.join("src/merged/m.txt"), "moved").unwrap();
        write(dir.join("dst/merged/m.txt"), "old m").unwrap();
        write(dir.join("src/merged/n.txt"), "n").unwrap();
        let moved = Operation { kind: Kind::Move, from: local(), sources: vec![src.join("merged")], to: local(), target: Target::Into(dst.clone()), overwrite: Overwrite::All };
        let title = moved.title();
        queue.push(moved);
        finish(&queue);
        assert!(!src.join("merged").exists());
        assert_eq!(read("dst/merged/m.txt").as_deref(), Some("moved"));
        run(taken(&title).expect("remembered"), &queue, false, no_ask()).unwrap();
        finish(&queue);
        assert_eq!(read("src/merged/m.txt").as_deref(), Some("moved"), "moved back");
        assert_eq!(read("src/merged/n.txt").as_deref(), Some("n"));
        assert_eq!(read("dst/merged/m.txt").as_deref(), Some("old m"), "then back from the trash");
        assert_eq!(read("dst/merged/n.txt"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
