//! Disk Usage: what takes the space under a folder, biggest first, and the treemap that shows it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

/// A folder's files kept by name, the biggest; the rest are counted together.
const KEPT_FILES: usize = 100;

/// What the scan has met so far, for its progress.
#[derive(Debug, Default)]
pub struct Counted {
    pub files: AtomicU64,
    pub folders: AtomicU64,
    pub bytes: AtomicU64,
}

#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub name: OsString,
    pub parent: Option<usize>,
    /// All under it.
    pub bytes: u64,
    pub files: u64,
    /// Its folders, biggest first.
    pub folders: Vec<usize>,
    /// Its biggest files, biggest first; the others' count and bytes.
    pub top: Vec<(OsString, u64)>,
    pub others: (u64, u64),
    /// It could not be listed.
    pub unreadable: bool,
}

/// What is in a folder, as the list and the map show it.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Folder(usize),
    File(OsString),
    /// The files not kept by name: how many.
    Others(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub item: Item,
    pub bytes: u64,
    pub files: u64,
}

pub struct Usage {
    pub root: PathBuf,
    /// The root first; a folder before those in it.
    pub folders: Vec<Folder>,
}

impl Usage {
    /// The folder's folders and files, biggest first.
    pub fn rows(&self, folder: usize) -> Vec<Row> {
        let at = &self.folders[folder];
        let folders = at.folders.iter().map(|&id| Row { item: Item::Folder(id), bytes: self.folders[id].bytes, files: self.folders[id].files });
        let files = at.top.iter().map(|(name, bytes)| Row { item: Item::File(name.clone()), bytes: *bytes, files: 1 });
        let others = (at.others.0 > 0).then_some(Row { item: Item::Others(at.others.0), bytes: at.others.1, files: at.others.0 });
        let mut rows: Vec<Row> = folders.chain(files).chain(others).collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.bytes));
        rows
    }

    pub fn path(&self, folder: usize) -> PathBuf {
        let mut names = Vec::new();
        let mut at = folder;
        while let Some(parent) = self.folders[at].parent {
            names.push(&self.folders[at].name);
            at = parent;
        }
        names.iter().rev().fold(self.root.clone(), |path, name| path.join(name))
    }

    /// The folder at `path`, if it is under the root and was listed.
    pub fn find(&self, path: &Path) -> Option<usize> {
        let rest = path.strip_prefix(&self.root).ok()?;
        rest.components().try_fold(0, |at, part| self.folders[at].folders.iter().copied().find(|&id| self.folders[id].name == part.as_os_str()))
    }
}

/// Every folder under `root` on its disk, read on every core; links are not followed. `stop` gives up.
pub fn scan(root: &Path, stop: &AtomicBool, counted: &Counted) -> io::Result<Usage> {
    let meta = std::fs::metadata(root)?;
    if !meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t!("usage.error.not_a_folder")));
    }
    #[cfg(unix)]
    let disk = std::os::unix::fs::MetadataExt::dev(&meta);
    #[cfg(not(unix))]
    let disk = 0;
    let name = root.file_name().unwrap_or(root.as_os_str()).to_owned();
    let folders = Mutex::new(vec![Folder { name, ..Folder::default() }]);
    // Folders to list, and how many are being listed.
    let queue = Mutex::new((vec![(0, root.to_owned())], 0usize));
    let ready = Condvar::new();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let (id, path) = {
                        let mut queue = queue.lock().unwrap();
                        loop {
                            if stop.load(Ordering::Relaxed) {
                                ready.notify_all();
                                return;
                            }
                            if let Some(next) = queue.0.pop() {
                                queue.1 += 1;
                                break next;
                            }
                            if queue.1 == 0 {
                                ready.notify_all();
                                return;
                            }
                            queue = ready.wait(queue).unwrap();
                        }
                    };
                    let (listed, inside) = list(&path, disk);
                    counted.folders.fetch_add(1, Ordering::Relaxed);
                    counted.files.fetch_add(listed.files, Ordering::Relaxed);
                    counted.bytes.fetch_add(listed.bytes, Ordering::Relaxed);
                    let ids = {
                        let mut folders = folders.lock().unwrap();
                        let first = folders.len();
                        folders.extend(inside.iter().map(|name| Folder { name: name.clone(), parent: Some(id), ..Folder::default() }));
                        let ids: Vec<usize> = (first..folders.len()).collect();
                        let folder = &mut folders[id];
                        (folder.bytes, folder.files, folder.top, folder.others, folder.unreadable) = (listed.bytes, listed.files, listed.top, listed.others, listed.unreadable);
                        folder.folders = ids.clone();
                        ids
                    };
                    let mut queue = queue.lock().unwrap();
                    queue.0.extend(ids.into_iter().zip(inside).map(|(id, name)| (id, path.join(name))));
                    queue.1 -= 1;
                    ready.notify_all();
                }
            });
        }
    });
    if stop.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
    }
    let mut folders = folders.into_inner().unwrap();
    // Those in a folder come after it: added up from the last.
    for id in (1..folders.len()).rev() {
        let (bytes, files, parent) = (folders[id].bytes, folders[id].files, folders[id].parent.unwrap_or(0));
        folders[parent].bytes += bytes;
        folders[parent].files += files;
    }
    for id in 0..folders.len() {
        let mut inside = std::mem::take(&mut folders[id].folders);
        inside.sort_by(|a, b| folders[*b].bytes.cmp(&folders[*a].bytes));
        folders[id].folders = inside;
    }
    Ok(Usage { root: root.to_owned(), folders })
}

/// One folder's own files.
#[derive(Default)]
struct Listed {
    bytes: u64,
    files: u64,
    top: Vec<(OsString, u64)>,
    others: (u64, u64),
    unreadable: bool,
}

/// The folder's files added up, and the folders in it on the same disk.
fn list(path: &Path, disk: u64) -> (Listed, Vec<OsString>) {
    let mut listed = Listed::default();
    let mut inside = Vec::new();
    let Ok(entries) = std::fs::read_dir(path) else {
        listed.unreadable = true;
        return (listed, inside);
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        // Not followed: a link counts as itself.
        if kind.is_dir() {
            #[cfg(unix)]
            if entry.metadata().is_ok_and(|meta| std::os::unix::fs::MetadataExt::dev(&meta) != disk) {
                continue;
            }
            let _ = disk;
            inside.push(entry.file_name());
            continue;
        }
        let bytes = entry.metadata().map_or(0, |meta| meta.len());
        listed.bytes += bytes;
        listed.files += 1;
        files.push((entry.file_name(), bytes));
    }
    if files.len() > KEPT_FILES {
        files.select_nth_unstable_by(KEPT_FILES, |a, b| b.1.cmp(&a.1));
        let rest = files.split_off(KEPT_FILES);
        listed.others = (rest.len() as u64, rest.iter().map(|(_, bytes)| bytes).sum());
    }
    files.sort_by_key(|file| std::cmp::Reverse(file.1));
    listed.top = files;
    (listed, inside)
}

/// Rectangles `[x, y, width, height]` for `sizes` (biggest first) filling `width` × `height`, each as square as can be.
pub fn treemap(sizes: &[u64], width: f32, height: f32) -> Vec<[f32; 4]> {
    let mut out = vec![[0.; 4]; sizes.len()];
    let total: f64 = sizes.iter().map(|&size| size as f64).sum();
    if total <= 0. || width <= 0. || height <= 0. {
        return out;
    }
    let scale = f64::from(width) * f64::from(height) / total;
    let areas: Vec<f64> = sizes.iter().map(|&size| size as f64 * scale).collect();
    let (mut x, mut y, mut w, mut h) = (0., 0., f64::from(width), f64::from(height));
    let mut start = 0;
    while start < areas.len() {
        // Squarified (Bruls, Huizing, van Wijk): a row along the shorter side grows while its worst ratio gets no worse.
        let side = w.min(h);
        let worst = |row: &[f64]| {
            let sum: f64 = row.iter().sum();
            let (max, min) = row.iter().fold((0f64, f64::MAX), |(max, min), &area| (max.max(area), min.min(area)));
            match sum > 0. && min > 0. {
                true => (side * side * max / (sum * sum)).max(sum * sum / (side * side * min)),
                false => f64::MAX,
            }
        };
        let mut end = start + 1;
        while end < areas.len() && worst(&areas[start..=end]) <= worst(&areas[start..end]) {
            end += 1;
        }
        let sum: f64 = areas[start..end].iter().sum();
        if w >= h {
            let across = if h > 0. { sum / h } else { 0. };
            let mut at = y;
            for (slot, area) in out[start..end].iter_mut().zip(&areas[start..end]) {
                let tall = if across > 0. { area / across } else { 0. };
                *slot = [x as f32, at as f32, across as f32, tall as f32];
                at += tall;
            }
            (x, w) = (x + across, (w - across).max(0.));
        } else {
            let down = if w > 0. { sum / w } else { 0. };
            let mut at = x;
            for (slot, area) in out[start..end].iter_mut().zip(&areas[start..end]) {
                let wide = if down > 0. { area / down } else { 0. };
                *slot = [at as f32, y as f32, wide as f32, down as f32];
                at += wide;
            }
            (y, h) = (y + down, (h - down).max(0.));
        }
        start = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_folders_biggest_first() {
        let root = std::env::temp_dir().join(format!("sc-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("big/deeper")).unwrap();
        std::fs::create_dir_all(root.join("small")).unwrap();
        std::fs::write(root.join("big/deeper/a"), vec![0; 5000]).unwrap();
        std::fs::write(root.join("big/b"), vec![0; 1000]).unwrap();
        std::fs::write(root.join("small/c"), vec![0; 10]).unwrap();
        std::fs::write(root.join("top"), vec![0; 2000]).unwrap();
        for n in 0..KEPT_FILES + 5 {
            std::fs::write(root.join("small").join(format!("f{n}")), vec![0; n]).unwrap();
        }
        let usage = scan(&root, &AtomicBool::new(false), &Counted::default()).unwrap();
        let small_bytes = 10 + (0..KEPT_FILES + 5).sum::<usize>() as u64;
        assert_eq!(usage.folders[0].bytes, 8000 + small_bytes);
        assert_eq!(usage.folders[0].files, 4 + KEPT_FILES as u64 + 5);
        let rows = usage.rows(0);
        let big = usage.find(&root.join("big")).unwrap();
        assert_eq!(rows[0], Row { item: Item::Folder(big), bytes: 6000, files: 2 });
        assert_eq!(rows[1].item, Item::Folder(usage.find(&root.join("small")).unwrap()));
        assert_eq!(rows[2].item, Item::File("top".into()));
        assert_eq!(usage.path(usage.find(&root.join("big/deeper")).unwrap()), root.join("big/deeper"));
        // The smallest files of a full folder are counted together.
        let small = usage.find(&root.join("small")).unwrap();
        let rows = usage.rows(small);
        assert_eq!(rows.len(), KEPT_FILES + 1);
        assert!(rows.iter().any(|row| matches!(row.item, Item::Others(6))));
        assert_eq!(rows.iter().map(|row| row.bytes).sum::<u64>(), small_bytes);
        assert_eq!(usage.find(&root.join("nowhere")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn treemap_fills_its_area_without_overlap() {
        let sizes = [6, 6, 4, 3, 2, 2, 1, 0];
        let rects = treemap(&sizes, 6., 4.);
        let area: f32 = rects.iter().map(|r| r[2] * r[3]).sum();
        assert!((area - 24.).abs() < 0.01);
        for (i, a) in rects.iter().enumerate() {
            assert!((a[2] * a[3] - sizes[i] as f32).abs() < 0.01, "{i}: {a:?}");
            assert!(a[0] >= -0.001 && a[1] >= -0.001 && a[0] + a[2] <= 6.001 && a[1] + a[3] <= 4.001);
            for b in &rects[i + 1..] {
                let apart = a[0] + a[2] <= b[0] + 0.001 || b[0] + b[2] <= a[0] + 0.001 || a[1] + a[3] <= b[1] + 0.001 || b[1] + b[3] <= a[1] + 0.001;
                assert!(apart, "{a:?} {b:?}");
            }
        }
        // The paper's first two: 6 and 6 side by side in a column of width 3.
        assert_eq!(rects[0], [0., 0., 3., 2.]);
        assert!(treemap(&[0, 0], 10., 10.).iter().all(|r| r[2] * r[3] == 0.));
    }
}
