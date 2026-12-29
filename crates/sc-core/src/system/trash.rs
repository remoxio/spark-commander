//! The system's trash as a panel's place, `trash:`: its items by name, deleted on the date shown;
//! put back where they were, or deleted for good. Linux (every disk's trash) and Windows (the Recycle Bin).

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::Entry;
use crate::vfs::{Fs, Meta, Remote};

pub const URL: &str = "trash:";

/// Whether this system's trash can be listed here.
pub fn offered() -> bool {
    cfg!(any(windows, all(unix, not(target_os = "macos"))))
}

/// Where `trash:` or `trash:/folder` leads in it; not the desktop's own trash:/ (KDE's, by kio-fuse).
pub fn place(text: &str) -> Option<PathBuf> {
    let rest = text.trim().strip_prefix(URL).filter(|_| offered())?;
    match rest {
        "" => Some(PathBuf::from("/")),
        rest if rest.starts_with('/') => Some(PathBuf::from(rest)),
        _ => None,
    }
}

/// The panels' trash place: one, its items as last listed.
pub fn open() -> Arc<dyn Remote> {
    Arc::new(Bin)
}

pub struct Bin;

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
type Item = trash::TrashItem;
#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
type Item = Fake;

/// Elsewhere (macOS): nothing listed.
#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
#[derive(Clone)]
pub struct Fake {
    name: OsString,
    original_parent: PathBuf,
    time_deleted: i64,
}

/// The items by the name shown; two of a name get `name (2)`.
static SHOWN: Mutex<Vec<(OsString, Item)>> = Mutex::new(Vec::new());

fn listed() -> io::Result<Vec<(OsString, Item)>> {
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    let mut items = trash::os_limited::list().map_err(io::Error::other)?;
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    let mut items: Vec<Item> = Vec::new();
    // The newest keeps the plain name.
    items.sort_by_key(|item| std::cmp::Reverse(item.time_deleted));
    let shown = named(items.iter().map(|item| item.name.as_os_str()));
    let listed: Vec<(OsString, Item)> = shown.into_iter().zip(items).collect();
    *SHOWN.lock().unwrap_or_else(|err| err.into_inner()) = listed.clone();
    Ok(listed)
}

/// Each name once: a repeated one as `name (2).ext`.
fn named<'a>(names: impl Iterator<Item = &'a OsStr>) -> Vec<OsString> {
    let mut taken = std::collections::HashSet::new();
    names
        .map(|name| {
            let mut shown = PathBuf::from(name);
            if !taken.insert(shown.clone()) {
                shown = crate::ops::free_name(&shown, |path| taken.contains(path));
                taken.insert(shown.clone());
            }
            shown.into_os_string()
        })
        .collect()
}

/// The item shown as `name`, as last listed.
fn item(name: &OsStr) -> io::Result<Item> {
    let shown = SHOWN.lock().unwrap_or_else(|err| err.into_inner());
    let found = shown.iter().find(|(shown, _)| shown == name).map(|(_, item)| item.clone());
    found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, crate::t!("trash.gone", name = name.to_string_lossy())))
}

/// The first name under the root, and the rest.
fn split(path: &Path) -> Option<(&OsStr, PathBuf)> {
    let mut parts = path.components().filter(|part| !matches!(part, Component::RootDir | Component::Prefix(_)));
    let Some(Component::Normal(first)) = parts.next() else {
        return None;
    };
    Some((first, parts.collect()))
}

/// Where an item's bytes are: Linux beside its .trashinfo, Windows the Recycle Bin's own file.
#[cfg(all(unix, not(target_os = "macos")))]
fn stored(item: &Item) -> Option<PathBuf> {
    let info = Path::new(&item.id);
    let name = info.file_name()?.to_string_lossy().strip_suffix(".trashinfo")?.to_owned();
    Some(info.parent()?.parent()?.join("files").join(name))
}

#[cfg(windows)]
fn stored(item: &Item) -> Option<PathBuf> {
    // shortcut: the shell's parsing name is the $R file on local drives; elsewhere it is not read.
    Some(PathBuf::from(&item.id)).filter(|path| path.is_absolute())
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn stored(_: &Item) -> Option<PathBuf> {
    None
}

/// The bytes on disk of what `path` names in the trash.
fn real(path: &Path) -> io::Result<PathBuf> {
    let (name, rest) = split(path).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let stored = stored(&item(name)?).ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))?;
    Ok(match rest.as_os_str().is_empty() {
        true => stored,
        false => stored.join(rest),
    })
}

fn read_only() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, crate::t!("trash.read_only"))
}

/// Where the items shown as `names` were.
pub fn originals(names: &[OsString]) -> Vec<PathBuf> {
    names.iter().filter_map(|name| item(name).ok()).map(|item| item.original_parent.join(&item.name)).collect()
}

/// Puts the items back where they were; one whose place is taken stays, and says so.
pub fn restore(names: &[OsString]) -> io::Result<()> {
    let items: Vec<Item> = names.iter().map(|name| item(name)).collect::<io::Result<_>>()?;
    if let Some(taken) = items.iter().map(|item| item.original_parent.join(&item.name)).find(|path| path.symlink_metadata().is_ok()) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, crate::t!("trash.restore_taken", path = taken.display())));
    }
    for parent in items.iter().map(|item| &item.original_parent) {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    trash::os_limited::restore_all(items).map_err(io::Error::other)?;
    Ok(())
}

/// Deletes the items for good.
pub fn purge(names: &[OsString]) -> io::Result<()> {
    let items: Vec<Item> = names.iter().map(|name| item(name)).collect::<io::Result<_>>()?;
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    trash::os_limited::purge_all(items).map_err(io::Error::other)?;
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    let _ = items;
    Ok(())
}

/// Empties the trash.
pub fn empty() -> io::Result<()> {
    let names: Vec<OsString> = listed()?.into_iter().map(|(name, _)| name).collect();
    purge(&names)
}

fn deleted(item: &Item) -> Option<SystemTime> {
    (item.time_deleted >= 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(item.time_deleted as u64))
}

impl Fs for Bin {
    fn id(&self) -> String {
        URL.to_owned()
    }

    fn metadata(&self, path: &Path) -> io::Result<Meta> {
        if split(path).is_none() {
            return Ok(Meta { is_dir: true, ..Meta::default() });
        }
        let real = real(path)?;
        let meta = std::fs::symlink_metadata(&real)?;
        Ok(Meta { is_dir: meta.is_dir(), is_link: meta.is_symlink(), size: meta.len(), modified: meta.modified().ok(), mode: None })
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        match split(dir) {
            None => Ok(listed()?.into_iter().map(|(name, _)| name).collect()),
            Some(_) => Ok(std::fs::read_dir(real(dir)?)?.flatten().map(|entry| entry.file_name()).collect()),
        }
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(std::fs::File::open(real(path)?)?))
    }

    fn create(&self, _: &Path) -> io::Result<Box<dyn Write + Send>> {
        Err(read_only())
    }

    fn set_meta(&self, _: &Path, _: &Meta) -> io::Result<()> {
        Err(read_only())
    }

    fn mkdir(&self, _: &Path) -> io::Result<()> {
        Err(read_only())
    }

    /// An item deleted for good; inside a trashed folder nothing is.
    fn remove(&self, path: &Path, _: bool) -> io::Result<()> {
        match split(path) {
            Some((name, rest)) if rest.as_os_str().is_empty() => purge(&[name.to_owned()]),
            _ => Err(read_only()),
        }
    }

    fn rename(&self, _: &Path, _: &Path) -> io::Result<()> {
        Err(read_only())
    }

    fn read_only(&self) -> bool {
        true
    }
}

impl Remote for Bin {
    fn url(&self) -> String {
        URL.to_owned()
    }

    fn home(&self) -> PathBuf {
        PathBuf::from("/")
    }

    /// The root's items dated when deleted; a trashed folder's files as they are.
    fn entries(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        if split(dir).is_some() {
            return crate::read_dir(&real(dir)?);
        }
        let entries = listed()?.into_iter().map(|(name, item)| {
            let meta = stored(&item).and_then(|path| std::fs::symlink_metadata(path).ok());
            let (hidden, system, attributes) = crate::attributes(&name, meta.as_ref());
            Entry {
                is_dir: meta.as_ref().is_some_and(|meta| meta.is_dir()),
                size: meta.as_ref().filter(|meta| meta.is_file()).map_or(0, |meta| meta.len()),
                modified: deleted(&item),
                hidden,
                system,
                attributes,
                tags: Vec::new(),
                online: false,
                name,
            }
        });
        Ok(entries.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_once_and_finds_the_way_in() {
        let names = ["a.txt", "b", "a.txt", "a.txt"].map(OsString::from);
        assert_eq!(named(names.iter().map(OsString::as_os_str)), ["a.txt", "b", "a (2).txt", "a (3).txt"].map(OsString::from));
        assert_eq!(split(Path::new("/")), None);
        if offered() {
            assert_eq!(place(" trash: "), Some(PathBuf::from("/")));
            assert_eq!(place("trash:/Temp2"), Some(PathBuf::from("/Temp2")));
            assert_eq!(place("trashcan:/x"), None);
        }
        assert_eq!(split(Path::new("/x")), Some((OsStr::new("x"), PathBuf::new())));
        assert_eq!(split(Path::new("/x/y/z")), Some((OsStr::new("x"), PathBuf::from("y/z"))));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn finds_the_bytes_beside_the_info() {
        let item = Item { id: "/home/me/.local/share/Trash/info/a.2.txt.trashinfo".into(), name: "a.txt".into(), original_parent: "/home/me".into(), time_deleted: 0 };
        assert_eq!(stored(&item), Some(PathBuf::from("/home/me/.local/share/Trash/files/a.2.txt")));
    }
}
