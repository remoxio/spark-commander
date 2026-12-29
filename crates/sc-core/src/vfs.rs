//! What file operations read and write: the local disk and servers.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::Entry;

/// Suffix of a file until written whole; a broken copy's stays, to go on from.
pub const PART: &str = ".sc-part";
const BUFFER: usize = 1 << 20;
/// How much of a part's end must match the source's there to go on from it.
const OVERLAP: u64 = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub is_dir: bool,
    /// A link is never followed.
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Unix permission bits, where the file system has them.
    pub mode: Option<u32>,
}

pub trait Fs: Send + Sync {
    /// Two values with the same id are one file system, where a move is a rename.
    fn id(&self) -> String;
    fn metadata(&self, path: &Path) -> io::Result<Meta>;
    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>>;
    fn open(&self, path: &Path) -> io::Result<Box<dyn Read + Send>>;
    fn create(&self, path: &Path) -> io::Result<Box<dyn Write + Send>>;
    /// From byte `offset` on, to go on with a broken copy.
    fn open_at(&self, _path: &Path, _offset: u64) -> io::Result<Box<dyn Read + Send>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Written on at its end, to go on with a broken copy.
    fn append(&self, _path: &Path) -> io::Result<Box<dyn Write + Send>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// After writing: the source's time and permissions.
    fn set_meta(&self, path: &Path, meta: &Meta) -> io::Result<()>;
    fn mkdir(&self, path: &Path) -> io::Result<()>;
    /// A file, a link, or an empty folder.
    fn remove(&self, path: &Path, is_dir: bool) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Nothing can be written, renamed or made in it (the trash).
    fn read_only(&self) -> bool {
        false
    }
    /// Copies a link as a link, where the file system can.
    fn copy_link(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// A server's file system, as a panel lists it.
pub trait Remote: Fs {
    /// `sftp://user@host`: titles show it, and typing it again reconnects.
    fn url(&self) -> String;
    /// Where a fresh connection starts.
    fn home(&self) -> PathBuf;
    /// `..` first, except at the root.
    fn entries(&self, dir: &Path) -> io::Result<Vec<Entry>>;
    /// Listings under way ask the server for no more: Esc on a slow folder.
    fn stop_listing(&self) {}
}

/// Copies via a part renamed when whole, so `target` survives failure; a broken part is resumed.
pub fn copy_file(
    from: &dyn Fs,
    source: &Path,
    to: &dyn Fs,
    target: &Path,
    meta: &Meta,
    copied: &mut dyn FnMut(u64, bool) -> io::Result<()>,
) -> io::Result<()> {
    copy_file_with(from, source, to, target, meta, &mut |part, target| replace(to, part, target), copied)
}

/// As `copy_file`; `place` puts the whole part in the target's place.
pub fn copy_file_with(
    from: &dyn Fs,
    source: &Path,
    to: &dyn Fs,
    target: &Path,
    meta: &Meta,
    place: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    copied: &mut dyn FnMut(u64, bool) -> io::Result<()>,
) -> io::Result<()> {
    let part = part_of(from, source, meta, target);
    let mut write = || -> io::Result<()> {
        let (mut reader, mut writer) = match resumable(from, source, to, &part, meta) {
            Some((reader, writer, done)) => {
                copied(done, true)?;
                (reader, writer)
            }
            None => (from.open(source)?, to.create(&part)?),
        };
        let mut buffer = vec![0; BUFFER];
        loop {
            let read = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            writer.write_all(&buffer[..read])?;
            copied(read as u64, false)?;
        }
        writer.flush()?;
        drop(writer);
        place(&part, target)?;
        let _ = to.set_meta(target, meta);
        Ok(())
    };
    let written = write();
    if written.as_ref().is_err_and(|err| err.kind() == io::ErrorKind::Interrupted) {
        let _ = to.remove(&part, false);
    }
    written
}

/// Whether `copy` on `to` holds what `source` on `from` does; on this computer read back from the disk, not the system's cache.
pub fn same_content(from: &dyn Fs, source: &Path, to: &dyn Fs, copy: &Path, stop: &mut dyn FnMut() -> io::Result<()>) -> io::Result<bool> {
    let mut theirs = from.open(source)?;
    let mut ours = match to.id() == "local" {
        true => uncached(copy)?,
        false => to.open(copy)?,
    };
    let (mut a, mut b) = (vec![0; BUFFER], vec![0; BUFFER]);
    loop {
        stop()?;
        let (read, got) = (fill(&mut *theirs, &mut a)?, fill(&mut *ours, &mut b)?);
        if a[..read] != b[..got] {
            return Ok(false);
        }
        if read == 0 {
            return Ok(true);
        }
    }
}

/// Reads until `buffer` is full or the file ends.
fn fill(reader: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// This computer's file written out to its disk, then read from the disk past the system's cache.
fn uncached(path: &Path) -> io::Result<Box<dyn Read + Send>> {
    let file = File::options().read(true).write(true).open(path)?;
    #[cfg(target_os = "linux")]
    // SAFETY: a valid descriptor. Only this file's data is written out, no journal commit: fsync took 5 ms a file on btrfs.
    unsafe {
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        let all = libc::SYNC_FILE_RANGE_WAIT_BEFORE | libc::SYNC_FILE_RANGE_WRITE | libc::SYNC_FILE_RANGE_WAIT_AFTER;
        if libc::sync_file_range(fd, 0, 0, all) != 0 {
            file.sync_all()?;
        }
        // Drops the now clean pages.
        libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: a valid descriptor; reads through it skip the cache.
    unsafe {
        file.sync_all()?;
        libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_NOCACHE, 1);
    }
    // Windows: NTFS writes out what is cached before a read that skips the cache.
    #[cfg(windows)]
    if let Ok(direct) = Unbuffered::open(path) {
        return Ok(Box::new(direct));
    }
    Ok(Box::new(file))
}

/// Windows' reads past its cache: whole sectors into a buffer aligned to them.
#[cfg(windows)]
struct Unbuffered {
    file: File,
    buffer: Vec<u8>,
    /// Where in `buffer` the aligned part starts, and what of it is read and not yet given.
    start: usize,
    at: usize,
    len: usize,
    end: bool,
}

#[cfg(windows)]
impl Unbuffered {
    /// Sectors are at most this big.
    const ALIGN: usize = 4096;

    fn open(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = File::options().read(true).custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING.0).open(path)?;
        let buffer = vec![0; BUFFER + Self::ALIGN];
        let start = buffer.as_ptr().align_offset(Self::ALIGN);
        Ok(Unbuffered { file, buffer, start, at: 0, len: 0, end: false })
    }
}

#[cfg(windows)]
impl Read for Unbuffered {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at == self.len {
            // After a short read the file is at its end, where an unaligned read would fail.
            if self.end {
                return Ok(0);
            }
            self.len = self.file.read(&mut self.buffer[self.start..self.start + BUFFER])?;
            (self.at, self.end) = (0, self.len < BUFFER);
        }
        let n = out.len().min(self.len - self.at);
        out[..n].copy_from_slice(&self.buffer[self.start + self.at..][..n]);
        self.at += n;
        Ok(n)
    }
}

/// The part file beside `target`, named by the source's `meta` so only that file resumes it.
pub fn part_of(from: &dyn Fs, source: &Path, meta: &Meta, target: &Path) -> PathBuf {
    // Nanoseconds where the file system keeps them: an edit in the same second is another file.
    let time = meta.modified.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |since| since.as_nanos());
    let id = from.id();
    let identity = [id.as_bytes(), source.as_os_str().as_encoded_bytes(), &meta.size.to_le_bytes(), &time.to_le_bytes()];
    // FNV-1a: the same name in every build, as a part must be found again.
    let hash = identity.iter().flat_map(|bytes| bytes.iter()).fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3));
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{:08x}{PART}", hash as u32));
    target.with_file_name(name)
}

/// Puts `part` in `target`'s place; the old file waits aside and comes back on failure.
pub fn replace(fs: &dyn Fs, part: &Path, target: &Path) -> io::Result<()> {
    match fs.metadata(target) {
        Err(_) => return fs.rename(part, target),
        Ok(meta) if meta.is_dir && !meta.is_link => return Err(io::Error::other(crate::t!("panel.error.folder_in_the_way"))),
        Ok(_) => {}
    }
    let aside = (0..)
        .map(|n| {
            let mut name = target.file_name().unwrap_or_default().to_os_string();
            name.push(format!(".sc-old{n}"));
            target.with_file_name(name)
        })
        .find(|aside| fs.metadata(aside).is_err())
        .expect("some number is free");
    fs.rename(target, &aside)?;
    if let Err(err) = fs.rename(part, target) {
        let _ = fs.rename(&aside, target);
        return Err(err);
    }
    let _ = fs.remove(&aside, false);
    Ok(())
}

/// A part to resume (shorter, same tail; a changed source has another part name) and the source reader at its end.
type Resumed = (Box<dyn Read + Send>, Box<dyn Write + Send>, u64);

fn resumable(from: &dyn Fs, source: &Path, to: &dyn Fs, part: &Path, meta: &Meta) -> Option<Resumed> {
    let done = to.metadata(part).ok()?.size;
    if done == 0 || done >= meta.size {
        return None;
    }
    let overlap = done.min(OVERLAP);
    let (mut theirs, mut ours) = (vec![0; overlap as usize], vec![0; overlap as usize]);
    let mut reader = from.open_at(source, done - overlap).ok()?;
    reader.read_exact(&mut theirs).ok()?;
    to.open_at(part, done - overlap).ok()?.read_exact(&mut ours).ok()?;
    if theirs != ours {
        return None;
    }
    Some((reader, to.append(part).ok()?, done))
}

/// A server's file in a temporary folder, for the viewer and editors.
pub fn fetch(fs: &dyn Fs, path: &Path) -> io::Result<PathBuf> {
    fetch_until(fs, path, &AtomicBool::new(false))
}

/// As `fetch`, given up once `stop` is set.
pub fn fetch_until(fs: &dyn Fs, path: &Path, stop: &AtomicBool) -> io::Result<PathBuf> {
    let meta = fs.metadata(path)?;
    let dir = crate::archive::fresh_scratch()?;
    let local = dir.join(path.file_name().unwrap_or_default());
    let copied = copy_file(fs, path, &Local, &local, &meta, &mut |_, _| match stop.load(Ordering::Relaxed) {
        true => Err(io::Error::new(io::ErrorKind::Interrupted, "stopped")),
        false => Ok(()),
    });
    if copied.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    copied.map(|()| local)
}

/// The edited temporary file back to the server.
pub fn upload(local: &Path, fs: &dyn Fs, path: &Path) -> io::Result<()> {
    let meta = Local.metadata(local)?;
    copy_file(&Local, local, fs, path, &meta, &mut |_, _| Ok(()))
}

/// A server's time this much before a moment of this computer's counts as after it: its clock runs off, FTP's LIST tells minutes.
// shortcut: a clock off by more, or LIST times in another zone, still hides a change; a listing kept from then would not.
pub const CLOCK_SLACK: Duration = Duration::from_secs(120);

/// As `remove_all`, but what has a time from `since` on stays, with the folders over it; true: some stayed.
/// A folder's own new time stays it whole: a file put in it may keep its old one.
pub fn remove_unchanged(fs: &dyn Fs, path: &Path, since: SystemTime) -> io::Result<bool> {
    let meta = fs.metadata(path)?;
    if meta.modified.is_some_and(|time| time >= since) {
        return Ok(true);
    }
    let folder = meta.is_dir && !meta.is_link;
    let mut kept = false;
    if folder {
        for name in fs.list(path)? {
            kept |= remove_unchanged(fs, &path.join(name), since)?;
        }
    }
    if !kept {
        fs.remove(path, folder)?;
    }
    Ok(kept)
}

/// Removes a folder and all in it, or a file.
pub fn remove_all(fs: &dyn Fs, path: &Path) -> io::Result<()> {
    let meta = fs.metadata(path)?;
    if meta.is_dir && !meta.is_link {
        for name in fs.list(path)? {
            remove_all(fs, &path.join(name))?;
        }
    }
    fs.remove(path, meta.is_dir && !meta.is_link)
}

/// `from`'s link made at `to`, beside it first: `clear` takes what is there only once one can be made.
pub fn link_over(fs: &dyn Fs, from: &Path, to: &Path, clear: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let beside = to.with_file_name(format!(".{name}.sc-link-{}", std::process::id()));
    fs.copy_link(from, &beside)?;
    let placed = clear(to).and_then(|()| fs.rename(&beside, to));
    if placed.is_err() {
        let _ = fs.remove(&beside, false);
    }
    placed
}

/// Creates `path` and the folders above it that are missing.
pub fn create_all(fs: &dyn Fs, path: &Path) -> io::Result<()> {
    if fs.metadata(path).is_ok_and(|meta| meta.is_dir) {
        return Ok(());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        create_all(fs, parent)?;
    }
    fs.mkdir(path)
}

pub struct Local;

impl Fs for Local {
    fn id(&self) -> String {
        "local".into()
    }

    fn metadata(&self, path: &Path) -> io::Result<Meta> {
        let meta = fs::symlink_metadata(path)?;
        #[cfg(unix)]
        let mode = Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()));
        #[cfg(not(unix))]
        let mode = None;
        Ok(Meta {
            is_dir: meta.is_dir(),
            is_link: meta.is_symlink(),
            size: meta.len(),
            modified: meta.modified().ok(),
            mode,
        })
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        fs::read_dir(dir)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect()
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(File::open(path)?))
    }

    fn create(&self, path: &Path) -> io::Result<Box<dyn Write + Send>> {
        Ok(Box::new(File::create(path)?))
    }

    fn open_at(&self, path: &Path, offset: u64) -> io::Result<Box<dyn Read + Send>> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Box::new(file))
    }

    fn append(&self, path: &Path) -> io::Result<Box<dyn Write + Send>> {
        Ok(Box::new(File::options().append(true).open(path)?))
    }

    fn set_meta(&self, path: &Path, meta: &Meta) -> io::Result<()> {
        if let Some(modified) = meta.modified {
            // Unix sets times through any handle, so folders and read-only files get them too.
            let file = match cfg!(unix) {
                true => File::open(path)?,
                false => File::options().write(true).open(path)?,
            };
            file.set_modified(modified)?;
        }
        #[cfg(unix)]
        if let Some(mode) = meta.mode {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    fn remove(&self, path: &Path, is_dir: bool) -> io::Result<()> {
        match is_dir {
            true => fs::remove_dir(path),
            false => fs::remove_file(path),
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    #[cfg(unix)]
    fn copy_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    }
}

/// For the servers' tests: a broken upload and download each resume from their part.
#[cfg(test)]
pub(crate) fn resumes_both_ways(server: &dyn Fs, dir: &Path) {
    let local = std::env::temp_dir().join(format!("sc-resume-server-{}", std::process::id()));
    fs::create_dir_all(&local).unwrap();
    let data: Vec<u8> = (0..3 * BUFFER + 123).map(|at| (at % 251) as u8).collect();
    let source = local.join("big.bin");
    fs::write(&source, &data).unwrap();
    let broken = |_: u64, _: bool| -> io::Result<()> { Err(io::ErrorKind::ConnectionReset.into()) };
    let mut heard = Vec::new();
    let up = dir.join("resume-up.bin");
    let meta = Local.metadata(&source).unwrap();
    assert!(copy_file(&Local, &source, server, &up, &meta, &mut { broken }).is_err());
    copy_file(&Local, &source, server, &up, &meta, &mut |bytes, _| Ok(heard.push(bytes))).unwrap();
    assert_eq!(heard[0], BUFFER as u64, "the upload went on");
    let down = local.join("down.bin");
    let meta = server.metadata(&up).unwrap();
    assert!(copy_file(server, &up, &Local, &down, &meta, &mut { broken }).is_err());
    // A server's reads come in smaller pieces than the buffer.
    let part = fs::metadata(part_of(server, &up, &meta, &down)).unwrap().len();
    heard.clear();
    copy_file(server, &up, &Local, &down, &meta, &mut |bytes, _| Ok(heard.push(bytes))).unwrap();
    assert!(part > 0 && heard[0] == part, "the download went on from {part}: {heard:?}");
    assert_eq!(fs::read(&down).unwrap(), data);
    server.remove(&up, false).unwrap();
    fs::remove_dir_all(&local).unwrap();
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// This computer's files as a server's: another id, no links made, nothing to the trash.
    pub(crate) struct NoLinks;

    impl Fs for NoLinks {
        fn id(&self) -> String {
            "sftp://me@nolinks.invalid".into()
        }
        fn metadata(&self, path: &Path) -> io::Result<Meta> {
            Local.metadata(path)
        }
        fn list(&self, dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
            Local.list(dir)
        }
        fn open(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
            Local.open(path)
        }
        fn create(&self, path: &Path) -> io::Result<Box<dyn Write + Send>> {
            Local.create(path)
        }
        fn set_meta(&self, path: &Path, meta: &Meta) -> io::Result<()> {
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

    #[test]
    #[cfg(unix)]
    fn a_link_goes_over_only_once_it_can_be_made() {
        let dir = std::env::temp_dir().join(format!("sc-link-over-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("elsewhere", dir.join("link")).unwrap();
        fs::write(dir.join("there"), "kept").unwrap();
        let clear = |path: &Path| fs::remove_file(path);
        assert!(link_over(&NoLinks, &dir.join("link"), &dir.join("there"), clear).is_err());
        assert_eq!(fs::read_to_string(dir.join("there")).unwrap(), "kept", "left as it was");
        link_over(&Local, &dir.join("link"), &dir.join("there"), clear).unwrap();
        assert_eq!(fs::read_link(dir.join("there")).unwrap(), Path::new("elsewhere"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "nothing left beside");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_copy_goes_on_and_a_cancelled_one_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("sc-resume-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (source, target) = (dir.join("big.bin"), dir.join("copy.bin"));
        let data: Vec<u8> = (0..3 * BUFFER + 123).map(|at| (at % 251) as u8).collect();
        fs::write(&source, &data).unwrap();
        let meta = Local.metadata(&source).unwrap();
        let part = part_of(&Local, &source, &meta, &target);
        let edited = Meta { modified: meta.modified.map(|time| time + std::time::Duration::from_millis(1)), ..meta.clone() };
        assert_ne!(part_of(&Local, &source, &edited, &target), part, "changed within the second: not resumed");
        let fail = |kind: io::ErrorKind| move |_: u64, _: bool| -> io::Result<()> { Err(kind.into()) };

        // Broken after the first buffer: the part stays, and the next copy goes on from it.
        assert!(copy_file(&Local, &source, &Local, &target, &meta, &mut fail(io::ErrorKind::ConnectionReset)).is_err());
        assert_eq!(fs::metadata(&part).unwrap().len(), BUFFER as u64);
        let mut heard = Vec::new();
        copy_file(&Local, &source, &Local, &target, &meta, &mut |bytes, resumed| Ok(heard.push((bytes, resumed)))).unwrap();
        assert_eq!(heard[0], (BUFFER as u64, true));
        assert_eq!(heard.iter().map(|(bytes, _)| bytes).sum::<u64>(), data.len() as u64);
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(!part.exists());

        // A part that is not this source's start: from the beginning.
        fs::write(&part, vec![7u8; 1000]).unwrap();
        copy_file(&Local, &source, &Local, &target, &meta, &mut |_, _| Ok(())).unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);

        // The source changed since the part was written, though its end matches: its part is another, from the beginning.
        assert!(copy_file(&Local, &source, &Local, &target, &meta, &mut fail(io::ErrorKind::ConnectionReset)).is_err());
        let mut changed = data.clone();
        changed[0] = 255;
        fs::write(&source, &changed).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        File::options().write(true).open(&source).unwrap().set_modified(later).unwrap();
        let meta = Local.metadata(&source).unwrap();
        let mut heard = Vec::new();
        copy_file(&Local, &source, &Local, &target, &meta, &mut |_, resumed| Ok(heard.push(resumed))).unwrap();
        assert!(!heard[0]);
        assert_eq!(fs::read(&target).unwrap(), changed);
        fs::remove_file(&part).unwrap();
        let part = part_of(&Local, &source, &meta, &target);

        // A copy that cannot take the target's place leaves the target as it was.
        fs::write(&target, "old").unwrap();
        assert!(replace(&Local, &dir.join("gone.part"), &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "nothing set aside is left");

        // Cancelled: no part left.
        assert!(copy_file(&Local, &source, &Local, &target, &meta, &mut fail(io::ErrorKind::Interrupted)).is_err());
        assert!(!part.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
