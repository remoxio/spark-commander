//! Tags on files, stored with them: macOS as Finder keeps them, Linux in `user.xdg.tags` as Dolphin, Windows in an NTFS stream.
//! Off macOS a tag's colour comes from its name: Red, or its name in the app's language, is red.
// Finder's list is read on macOS and in the tests only.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::Path;
#[cfg(not(target_os = "macos"))]
use std::{io, path::PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub name: String,
    /// Finder's label: 0 none, 1 grey, 2 green, 3 purple, 4 blue, 5 yellow, 6 red, 7 orange.
    pub colour: u8,
}

/// A label's colour as Finder draws it.
pub fn rgb(colour: u8) -> Option<[u8; 3]> {
    Some(match colour {
        1 => [160, 162, 162],
        2 => [155, 220, 121],
        3 => [204, 148, 223],
        4 => [113, 187, 242],
        5 => [248, 214, 110],
        6 => [233, 109, 102],
        7 => [241, 172, 97],
        _ => return None,
    })
}

/// Finder's colour tags in its menu's order, named in the app's language.
pub fn colour_tags() -> Vec<Tag> {
    [6, 7, 5, 2, 4, 3, 1].into_iter().map(|colour| Tag { name: colour_name(colour), colour }).collect()
}

fn colour_name(colour: u8) -> String {
    match colour {
        1 => crate::t!("tags.grey"),
        2 => crate::t!("tags.green"),
        3 => crate::t!("tags.purple"),
        4 => crate::t!("tags.blue"),
        5 => crate::t!("tags.yellow"),
        6 => crate::t!("tags.red"),
        _ => crate::t!("tags.orange"),
    }
}

/// Off macOS: the colour a tag's name gives it, in English or the app's language.
pub fn colour_of(name: &str) -> u8 {
    const ENGLISH: [(&str, u8); 8] = [("grey", 1), ("gray", 1), ("green", 2), ("purple", 3), ("blue", 4), ("yellow", 5), ("red", 6), ("orange", 7)];
    let name = name.trim().to_lowercase();
    let english = ENGLISH.iter().find(|(english, _)| *english == name).map(|&(_, colour)| colour);
    english.or_else(|| (1..=7).find(|&colour| colour_name(colour).to_lowercase() == name)).unwrap_or(0)
}

#[cfg(target_os = "macos")]
pub fn read(path: &Path) -> Vec<Tag> {
    attribute(path).map(|data| parse(&data)).unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
pub fn read(path: &Path) -> Vec<Tag> {
    names(path).into_iter().map(|name| Tag { colour: colour_of(&name), name }).collect()
}

/// The labels' colours, for the list.
pub fn colours(path: &Path) -> Vec<u8> {
    // Windows: a stream read a file is slow; only in folders tags were given in.
    #[cfg(windows)]
    if !path.parent().is_some_and(tagged_here) {
        return Vec::new();
    }
    read(path).into_iter().map(|tag| tag.colour).filter(|&colour| colour != 0).collect()
}

/// The tags' names, as kept; Dolphin's list is comma-separated.
#[cfg(not(target_os = "macos"))]
fn names(path: &Path) -> Vec<String> {
    let text = stored(path).unwrap_or_default();
    text.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// Sets the files' tags: `add`ed and `remove`d; the rest kept. Not on macOS, where Finder's API writes them.
#[cfg(not(target_os = "macos"))]
pub fn change(paths: &[PathBuf], add: &[String], remove: &[String]) -> io::Result<()> {
    if add.iter().any(|name| name.contains(',') || name.trim().is_empty()) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t!("tags.bad_name")));
    }
    for path in paths {
        let mut names = names(path);
        names.retain(|name| !remove.contains(name));
        for name in add {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        store(path, &names.join(","))?;
        #[cfg(windows)]
        if !names.is_empty() {
            mark_tagged(path.parent().unwrap_or(path));
        }
    }
    Ok(())
}

/// A copy keeps the tags: the system's copy does not take the attribute along.
pub fn copy(from: &Path, to: &Path) {
    #[cfg(not(target_os = "macos"))]
    if let Some(text) = stored(from) {
        let stored = store(to, &text);
        #[cfg(windows)]
        if stored.is_ok() {
            mark_tagged(to.parent().unwrap_or(to));
        }
        let _ = stored;
    }
    #[cfg(target_os = "macos")]
    let _ = (from, to);
}

#[cfg(target_os = "linux")]
const ATTRIBUTE: &str = "user.xdg.tags";

#[cfg(target_os = "linux")]
fn stored(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = std::ffi::CString::new(ATTRIBUTE).ok()?;
    let mut data = vec![0u8; 256];
    loop {
        // SAFETY: both strings end in NUL; the buffer has its length.
        let read = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), data.as_mut_ptr().cast(), data.len()) };
        if read >= 0 {
            data.truncate(read as usize);
            return String::from_utf8(data).ok();
        }
        // Longer than the buffer: asked again in its size.
        if io::Error::last_os_error().raw_os_error() != Some(libc::ERANGE) || data.len() > 1 << 16 {
            return None;
        }
        data.resize(data.len() * 4, 0);
    }
}

#[cfg(target_os = "linux")]
fn store(path: &Path, text: &str) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let name = std::ffi::CString::new(ATTRIBUTE)?;
    // SAFETY: both strings end in NUL; the value has its length.
    let done = match text.is_empty() {
        true => match unsafe { libc::removexattr(path.as_ptr(), name.as_ptr()) } {
            0 => 0,
            _ if io::Error::last_os_error().raw_os_error() == Some(libc::ENODATA) => 0,
            failed => failed,
        },
        false => unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), text.as_ptr().cast(), text.len(), 0) },
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Other systems (BSDs): no tags.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn stored(_: &Path) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn store(_: &Path, _: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(windows)]
fn stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":sparkcommander.tags");
    PathBuf::from(name)
}

#[cfg(windows)]
fn stored(path: &Path) -> Option<String> {
    std::fs::read_to_string(stream(path)).ok()
}

#[cfg(windows)]
fn store(path: &Path, text: &str) -> io::Result<()> {
    match text.is_empty() {
        true => match std::fs::remove_file(stream(path)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        },
        // The file's modified time stays: writing a stream changes it.
        false => {
            let modified = std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
            std::fs::write(stream(path), text)?;
            if let Some(modified) = modified {
                let _ = std::fs::File::options().write(true).open(path).and_then(|file| file.set_modified(modified));
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
/// Windows: the folders tags were given in, kept beside the settings, lower case.
static TAGGED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn tagged_file() -> Option<PathBuf> {
    Some(crate::settings::config_dir()?.join("tagged-folders.txt"))
}

#[cfg(windows)]
fn with_tagged<T>(run: impl FnOnce(&mut std::collections::HashSet<String>) -> T) -> T {
    let mut tagged = TAGGED.lock().unwrap_or_else(|err| err.into_inner());
    let set = tagged.get_or_insert_with(|| {
        let text = tagged_file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    });
    run(set)
}

#[cfg(windows)]
fn tagged_here(folder: &Path) -> bool {
    let key = folder.to_string_lossy().to_lowercase();
    with_tagged(|set| set.contains(&key))
}

#[cfg(windows)]
fn mark_tagged(folder: &Path) {
    let key = folder.to_string_lossy().to_lowercase();
    with_tagged(|set| {
        if set.insert(key) {
            let mut lines: Vec<&str> = set.iter().map(String::as_str).collect();
            lines.sort_unstable();
            if let Some(file) = tagged_file() {
                let _ = std::fs::write(file, lines.join("\n"));
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn attribute(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = c"com.apple.metadata:_kMDItemUserTags";
    let size = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0, 0, 0) };
    if size <= 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let read = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), data.as_mut_ptr().cast(), data.len(), 0, 0) };
    data.truncate(read.max(0) as usize);
    Some(data)
}

/// `Name\nColour` each, in a binary property list's array.
fn parse(data: &[u8]) -> Vec<Tag> {
    let tag = |text: String| match text.rsplit_once('\n') {
        Some((name, colour)) => Tag { name: name.to_owned(), colour: colour.parse().unwrap_or(0) },
        None => Tag { name: text, colour: 0 },
    };
    strings(data).unwrap_or_default().into_iter().map(tag).collect()
}

fn strings(data: &[u8]) -> Option<Vec<String>> {
    if !data.starts_with(b"bplist00") || data.len() < 40 {
        return None;
    }
    let trailer = &data[data.len() - 32..];
    let (offset_size, ref_size) = (trailer[6] as usize, trailer[7] as usize);
    let (count, top, table) = (number(&trailer[8..16])?, number(&trailer[16..24])?, number(&trailer[24..32])?);
    let offset = |object: usize| {
        let at = table.checked_add(object.checked_mul(offset_size)?)?;
        (object < count).then(|| number(data.get(at..at.checked_add(offset_size)?)?)).flatten()
    };
    let (kind, len, items) = object(data, offset(top)?)?;
    if kind != 0xA {
        return None;
    }
    (0..len)
        .map(|ix| {
            let at = items.checked_add(ix.checked_mul(ref_size)?)?;
            let reference = number(data.get(at..at.checked_add(ref_size)?)?)?;
            let (kind, len, at) = object(data, offset(reference)?)?;
            match kind {
                0x5 => Some(String::from_utf8_lossy(data.get(at..at.checked_add(len)?)?).into_owned()),
                0x6 => {
                    let units: Vec<u16> =
                        data.get(at..at.checked_add(len.checked_mul(2)?)?)?.chunks(2).map(|unit| u16::from_be_bytes([unit[0], unit[1]])).collect();
                    Some(String::from_utf16_lossy(&units))
                }
                _ => None,
            }
        })
        .collect()
}

/// An object's kind, length and where what it holds starts.
fn object(data: &[u8], at: usize) -> Option<(u8, usize, usize)> {
    let marker = *data.get(at)?;
    let (kind, len) = (marker >> 4, (marker & 0xF) as usize);
    if len != 0xF {
        return Some((kind, len, at + 1));
    }
    let int = *data.get(at + 1)?;
    let size = 1 << (int & 0xF);
    (int >> 4 == 1).then(|| Some((kind, number(data.get(at + 2..at + 2 + size)?)?, at + 2 + size))).flatten()
}

fn number(bytes: &[u8]) -> Option<usize> {
    (bytes.len() <= 8).then(|| bytes.iter().fold(0, |n, &byte| n << 8 | byte as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn keeps_tags_with_the_file_and_its_copy() {
        let dir = std::env::temp_dir().join(format!("sc-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, copied) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&file, "x").unwrap();
        std::fs::write(&copied, "x").unwrap();
        let tags = |path: &Path| read(path).into_iter().map(|tag| (tag.name, tag.colour)).collect::<Vec<_>>();
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        // tmpfs (/tmp) may refuse user attributes: then nothing to check here.
        if change(std::slice::from_ref(&file), &names(&["Red", "work"]), &[]).is_err() {
            return;
        }
        assert_eq!(tags(&file), [("Red".to_owned(), 6), ("work".to_owned(), 0)]);
        change(std::slice::from_ref(&file), &names(&["blue"]), &names(&["work"])).unwrap();
        assert_eq!(tags(&file), [("Red".to_owned(), 6), ("blue".to_owned(), 4)]);
        assert!(change(std::slice::from_ref(&file), &names(&["a,b"]), &[]).is_err());
        copy(&file, &copied);
        assert_eq!(tags(&copied), tags(&file));
        change(std::slice::from_ref(&file), &[], &names(&["Red", "blue"])).unwrap();
        assert!(tags(&file).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_finders_list() {
        // plutil's binary1 of ["Red\n6", "Work", "Zöld\n2"].
        let data = [
            0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0xa3, 0x01, 0x02, 0x03, 0x55, 0x52, 0x65, 0x64, 0x0a, 0x36,
            0x54, 0x57, 0x6f, 0x72, 0x6b, 0x66, 0x00, 0x5a, 0x00, 0xf6, 0x00, 0x6c, 0x00, 0x64, 0x00, 0x0a, 0x00, 0x32,
            0x08, 0x0c, 0x12, 0x17, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x24,
        ];
        let tag = |name: &str, colour| Tag { name: name.into(), colour };
        assert_eq!(parse(&data), [tag("Red", 6), tag("Work", 0), tag("Zöld", 2)]);
        assert_eq!(parse(b"not a plist"), []);
        assert_eq!(parse(&data[..50]), []);
    }
}
