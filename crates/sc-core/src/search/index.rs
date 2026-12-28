//! The names of the whole computer, read once and kept in the cache folder: searched in milliseconds, no administrator needed.
//! Read again in the background when older than `FRESH`; a found path is checked on disk before it is shown.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

/// Read again in the background past this age.
const FRESH: Duration = Duration::from_secs(15 * 60);
/// More is a snapshot folder or a loop: stop there.
const MOST: usize = 20_000_000;
const NO_PARENT: u32 = u32::MAX;
const MAGIC: &[u8; 8] = b"SCINDEX1";

pub struct Index {
    pub built: SystemTime,
    entries: Vec<Entry>,
    /// Every name, one after another; a root's is its whole path.
    names: String,
}

#[derive(Clone, Copy)]
struct Entry {
    parent: u32,
    start: u32,
    len: u32,
    is_dir: bool,
}

impl Index {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn name(&self, at: usize) -> &str {
        let entry = self.entries[at];
        &self.names[entry.start as usize..(entry.start + entry.len) as usize]
    }

    pub fn is_dir(&self, at: usize) -> bool {
        self.entries[at].is_dir
    }

    pub fn path(&self, at: usize) -> PathBuf {
        let mut parts = vec![at];
        let mut up = self.entries[at].parent;
        while up != NO_PARENT {
            parts.push(up as usize);
            up = self.entries[up as usize].parent;
        }
        parts.iter().rev().map(|&at| self.name(at)).collect()
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = Vec::with_capacity(self.names.len() + self.entries.len() * 13 + 32);
        out.extend_from_slice(MAGIC);
        let secs = self.built.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
        out.extend_from_slice(&secs.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u64).to_le_bytes());
        for entry in &self.entries {
            out.extend_from_slice(&entry.parent.to_le_bytes());
            out.extend_from_slice(&entry.start.to_le_bytes());
            out.extend_from_slice(&entry.len.to_le_bytes());
            out.push(entry.is_dir as u8);
        }
        out.extend_from_slice(self.names.as_bytes());
        // Written whole, then put in place: a reader never sees half.
        let part = path.with_extension("part");
        fs::File::create(&part)?.write_all(&out)?;
        fs::rename(part, path)
    }

    fn load(path: &Path) -> io::Result<Index> {
        let mut data = Vec::new();
        fs::File::open(path)?.read_to_end(&mut data)?;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "index");
        let n = |at: usize, len: usize| -> io::Result<u64> {
            let bytes = data.get(at..at + len).ok_or_else(bad)?;
            Ok(bytes.iter().rev().fold(0, |n, &b| n << 8 | u64::from(b)))
        };
        if data.get(..8) != Some(MAGIC) {
            return Err(bad());
        }
        let built = SystemTime::UNIX_EPOCH + Duration::from_secs(n(8, 8)?);
        let count = n(16, 8)? as usize;
        let names_at = 24usize.checked_add(count.checked_mul(13).ok_or_else(bad)?).ok_or_else(bad)?;
        let names = String::from_utf8(data.get(names_at..).ok_or_else(bad)?.to_vec()).map_err(|_| bad())?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let at = 24 + i * 13;
            let entry = Entry { parent: n(at, 4)? as u32, start: n(at + 4, 4)? as u32, len: n(at + 8, 4)? as u32, is_dir: data[at + 12] != 0 };
            let fits = (entry.start as usize + entry.len as usize) <= names.len() && names.is_char_boundary(entry.start as usize);
            let parent_ok = entry.parent == NO_PARENT || (entry.parent as usize) < i;
            if !fits || !parent_ok || !names.is_char_boundary((entry.start + entry.len) as usize) {
                return Err(bad());
            }
            entries.push(entry);
        }
        Ok(Index { built, entries, names })
    }
}

/// The index kept: read from the cache folder once, replaced when read again.
static KEPT: Mutex<Option<Arc<Index>>> = Mutex::new(None);
/// One reading at a time.
static READING: AtomicBool = AtomicBool::new(false);

#[cfg(not(test))]
fn file() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("sparkcommander").join("names.index"))
}

/// Tests keep the user's cache folder as it is.
#[cfg(test)]
fn file() -> Option<PathBuf> {
    None
}

/// Tests: `root` alone kept, as if it were the whole computer.
#[cfg(test)]
pub(super) fn keep_only(root: &Path) {
    let skip = Skip { paths: Vec::new(), names: &[], mounts: None };
    let index = build(&[root.to_owned()], &skip, &AtomicBool::new(false), &mut |_| {});
    *KEPT.lock().unwrap() = Some(Arc::new(index));
}

/// The folder being read now, for searches waiting.
static AT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The index to search: the kept one, read again in the background when old.
/// None yet: read in the background, apart from any search, which waits for it, told each `folder`, until `stop`.
pub fn current(stop: &AtomicBool, folder: &mut dyn FnMut(&Path)) -> io::Result<Arc<Index>> {
    let kept = {
        let mut kept = KEPT.lock().unwrap_or_else(|err| err.into_inner());
        if kept.is_none() {
            *kept = file().and_then(|file| Index::load(&file).ok()).map(Arc::new);
        }
        kept.clone()
    };
    let old = kept.as_ref().is_none_or(|index| index.built.elapsed().is_ok_and(|age| age > FRESH));
    if old && !READING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            let _ = read_again();
            *AT.lock().unwrap_or_else(|err| err.into_inner()) = None;
            READING.store(false, Ordering::Release);
        });
    }
    if let Some(index) = kept {
        return Ok(index);
    }
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some(index) = KEPT.lock().unwrap_or_else(|err| err.into_inner()).clone() {
            return Ok(index);
        }
        if !READING.load(Ordering::Acquire) {
            return Err(io::Error::other("index"));
        }
        if let Some(at) = AT.lock().unwrap_or_else(|err| err.into_inner()).clone() {
            folder(&at);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The whole computer read and kept.
fn read_again() -> io::Result<()> {
    let never = AtomicBool::new(false);
    let index = Arc::new(build(&roots(), &Skip::here(), &never, &mut |dir| {
        *AT.lock().unwrap_or_else(|err| err.into_inner()) = Some(dir.to_owned());
    }));
    *KEPT.lock().unwrap_or_else(|err| err.into_inner()) = Some(index.clone());
    if let Some(file) = file() {
        fs::create_dir_all(file.parent().expect("in a folder"))?;
        index.save(&file)?;
    }
    Ok(())
}

/// Where the reading starts: Linux and macOS at /, Windows at each fixed drive.
fn roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::core::HSTRING;
        const FIXED: u32 = 3;
        (b'A'..=b'Z')
            .map(|letter| PathBuf::from(format!("{}:\\", letter as char)))
            // SAFETY: a valid string, read only.
            .filter(|root| unsafe { GetDriveTypeW(&HSTRING::from(root.as_os_str())) } == FIXED)
            .collect()
    }
    #[cfg(not(windows))]
    vec![PathBuf::from("/")]
}

/// Folders not read into: the system's own, caches, other computers' shares, snapshots.
struct Skip {
    paths: Vec<PathBuf>,
    /// Folders by this name anywhere: listed, not read into.
    names: &'static [&'static str],
    /// Linux: where a folder on another file system or btrfs subvolume is read into: only at these mount points; a snapshot is none.
    mounts: Option<Vec<PathBuf>>,
}

impl Skip {
    fn here() -> Skip {
        let home = std::env::home_dir().unwrap_or_default();
        #[cfg(target_os = "linux")]
        let mut paths: Vec<PathBuf> =
            ["/proc", "/sys", "/dev", "/run", "/tmp", "/var/tmp", "/var/cache", "/var/lib/docker", "/var/lib/containers", "/var/lib/flatpak/repo", "/snap", "/.snapshots"]
                .map(PathBuf::from)
                .into_iter()
                .chain([home.join(".cache"), home.join(".local/share/Trash"), home.join(".local/share/containers")])
                .collect();
        #[cfg(target_os = "linux")]
        let (not_local, local) = mounts();
        #[cfg(target_os = "linux")]
        paths.extend(not_local);
        #[cfg(target_os = "macos")]
        let paths: Vec<PathBuf> = ["/System", "/private/var", "/dev", "/cores", "/Volumes/Macintosh HD", "/Volumes/Recovery"]
            .map(PathBuf::from)
            .into_iter()
            .chain([home.join("Library/Caches"), home.join(".Trash")])
            .collect();
        #[cfg(windows)]
        let paths: Vec<PathBuf> = {
            let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join(r"AppData\Local"));
            vec![windir.join("WinSxS"), windir.join("Installer"), local.join("Temp"), local.join(r"Microsoft\Windows\INetCache")]
        };
        let _ = &home;
        #[cfg(target_os = "linux")]
        let mounts = Some(local);
        #[cfg(not(target_os = "linux"))]
        let mounts = None;
        Skip { paths, names: &[".git", "$Recycle.Bin", "System Volume Information", ".snapshots", "lost+found"], mounts }
    }

    fn skips(&self, path: &Path, name: &str) -> bool {
        self.names.contains(&name) || self.paths.iter().any(|skipped| skipped == path)
    }

    /// A folder whose device is not its parent's: read into only at a mount point.
    fn crosses(&self, path: &Path, device: Option<u64>, parent: Option<u64>) -> bool {
        self.mounts.as_ref().is_some_and(|mounts| device != parent && !mounts.iter().any(|mount| mount == path))
    }
}

/// Mount points: of what is not a local disk (other computers' shares, the system's own trees, phones, images), and of local disks.
#[cfg(target_os = "linux")]
fn mounts() -> (Vec<PathBuf>, Vec<PathBuf>) {
    const LOCAL: &[&str] = &["ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "zfs", "jfs", "hfsplus", "apfs", "bcachefs"];
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let (mut not_local, mut local) = (Vec::new(), Vec::new());
    for line in mounts.lines() {
        let mut fields = line.split(' ');
        let (Some(_), Some(point), Some(kind)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let point = PathBuf::from(point.replace("\\040", " "));
        match LOCAL.contains(&kind) {
            true => local.push(point),
            false if point != Path::new("/") => not_local.push(point),
            false => {}
        }
    }
    (not_local, local)
}

/// The device a folder is on; Linux only, where it tells snapshots apart.
fn device(path: &Path) -> Option<u64> {
    #[cfg(target_os = "linux")]
    return fs::symlink_metadata(path).ok().map(|meta| std::os::unix::fs::MetadataExt::dev(&meta));
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        None
    }
}

/// The roots' trees, a thread a core; links not followed.
fn build(roots: &[PathBuf], skip: &Skip, stop: &AtomicBool, folder: &mut dyn FnMut(&Path)) -> Index {
    struct Made {
        entries: Vec<Entry>,
        names: String,
    }
    let made = Mutex::new(Made { entries: Vec::new(), names: String::new() });
    let add = |made: &mut Made, parent: u32, name: &str, is_dir: bool| -> u32 {
        let at = made.entries.len() as u32;
        made.entries.push(Entry { parent, start: made.names.len() as u32, len: name.len() as u32, is_dir });
        made.names.push_str(name);
        at
    };
    let mut queue = Vec::new();
    {
        let made = &mut *made.lock().expect("made");
        for root in roots.iter().filter(|root| root.is_dir()) {
            queue.push((root.clone(), add(made, NO_PARENT, &root.to_string_lossy(), true), device(root)));
        }
    }
    // Folders still to read, and how many are being read.
    let queue = Mutex::new((queue, 0usize));
    let ready = Condvar::new();
    let (sent, heard) = std::sync::mpsc::channel::<PathBuf>();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let sent = sent.clone();
            let (queue, ready, made) = (&queue, &ready, &made);
            scope.spawn(move || loop {
                let mut state = queue.lock().expect("queue");
                let (dir, at, dir_device) = loop {
                    if let Some(next) = state.0.pop() {
                        state.1 += 1;
                        break next;
                    }
                    if state.1 == 0 {
                        return;
                    }
                    state = ready.wait(state).expect("queue");
                };
                drop(state);
                let _ = sent.send(dir.clone());
                let listed: Vec<(String, bool, PathBuf)> = match stop.load(Ordering::Relaxed) {
                    true => Vec::new(),
                    false => fs::read_dir(&dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        // shortcut: a name that is not UTF-8 is kept as shown, so its path is not found again on disk; rare on today's systems.
                        .filter_map(|entry| Some((entry.file_name().to_string_lossy().into_owned(), entry.file_type().ok()?.is_dir(), entry.path())))
                        .collect(),
                };
                let mut deeper = Vec::new();
                {
                    let made = &mut *made.lock().expect("made");
                    for (name, is_dir, path) in listed {
                        if made.entries.len() >= MOST {
                            break;
                        }
                        let child = add(made, at, &name, is_dir);
                        if is_dir && !skip.skips(&path, &name) {
                            deeper.push((path, child));
                        }
                    }
                }
                // Devices read outside the lock: a stat a folder.
                let deeper: Vec<(PathBuf, u32, Option<u64>)> = deeper
                    .into_iter()
                    .map(|(path, child)| {
                        let own = if skip.mounts.is_some() { device(&path) } else { None };
                        (path, child, own)
                    })
                    .filter(|(path, _, own)| !skip.crosses(path, *own, dir_device))
                    .collect();
                let mut state = queue.lock().expect("queue");
                let pushed = deeper.len();
                state.0.extend(deeper);
                state.1 -= 1;
                match state.0.is_empty() && state.1 == 0 {
                    true => ready.notify_all(),
                    false => (0..pushed.min(threads)).for_each(|_| ready.notify_one()),
                }
            });
        }
        drop(sent);
        for dir in heard {
            folder(&dir);
        }
    });
    let made = made.into_inner().expect("made");
    Index { built: SystemTime::now(), entries: made.entries, names: made.names }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This computer, timed: `cargo test -p sc-core reads_this_computer -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reads_this_computer() {
        let start = std::time::Instant::now();
        let index = build(&roots(), &Skip::here(), &AtomicBool::new(false), &mut |_| {});
        let mut top: std::collections::HashMap<PathBuf, usize> = std::collections::HashMap::new();
        for at in 0..index.len() {
            let path = index.path(at);
            let mut parts = path.components();
            let first: PathBuf = parts.by_ref().take(3).collect();
            *top.entry(first).or_default() += 1;
        }
        let mut top: Vec<_> = top.into_iter().collect();
        top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        println!("{} names, {} MB of names, in {:?}; most under {:?}", index.len(), index.names.len() >> 20, start.elapsed(), &top[..top.len().min(12)]);
        let words = ["rprt".to_owned()];
        let start = std::time::Instant::now();
        let found = (0..index.len()).filter(|&at| super::super::rank(index.name(at), &words).is_some()).count();
        println!("rprt: {found} in {:?} on one thread", start.elapsed());
    }

    #[test]
    fn reads_a_tree_skips_what_it_should_and_keeps_it() {
        let root = std::env::temp_dir().join(format!("sc-index-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for path in ["a/report.txt", "a/b/notes.md", ".git/objects/x", "skipped/inside.txt", "ünïcödé/é.txt"] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let skip = Skip { paths: vec![root.join("skipped")], names: &[".git"], mounts: None };
        let index = build(&[root.clone()], &skip, &AtomicBool::new(false), &mut |_| {});
        let mut paths: Vec<String> = (0..index.len()).map(|at| index.path(at).strip_prefix(&root).unwrap().display().to_string().replace('\\', "/")).collect();
        paths.sort();
        assert_eq!(paths, ["", ".git", "a", "a/b", "a/b/notes.md", "a/report.txt", "skipped", "ünïcödé", "ünïcödé/é.txt"]);
        let at = (0..index.len()).find(|&at| index.name(at) == "notes.md").unwrap();
        assert!(!index.is_dir(at) && index.path(at).exists());
        // Kept and read back the same.
        let file = root.join("names.index");
        index.save(&file).unwrap();
        let back = Index::load(&file).unwrap();
        assert_eq!(back.len(), index.len());
        assert!((0..back.len()).all(|at| back.path(at) == index.path(at) && back.is_dir(at) == index.is_dir(at)));
        fs::write(&file, b"SCINDEX1 broken").unwrap();
        assert!(Index::load(&file).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
