//! Find Files, as Total Commander's: name, text, date, size, attributes, archives; and duplicates.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, mpsc};
use std::time::SystemTime;

use chrono::{Local, NaiveDate, TimeZone};
use md5::Digest;
use regex::Regex;
use regex::bytes::Regex as BytesRegex;
use serde::{Deserialize, Serialize};

use crate::{archive, viewer::codepage, settings};

mod rank;
mod typed;

pub use rank::{Fit, Rank, rank};

/// What to look for; Load/Save keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    /// `*.txt | backup* old/`: plain words match within names; after `|` excluded, folders end in `/`.
    pub names: String,
    /// `names` is a regular expression.
    pub regex: bool,
    /// Folders to search, or files to check, `;` between them.
    pub places: String,
    /// Levels of folders below them: None all, 0 none.
    pub depth: Option<u32>,
    pub archives: bool,
    /// Names from the locate index instead of the disk.
    pub locate: bool,
    pub text: Option<Text>,
    /// Modified on these days or between them, `2026-11-12`.
    pub between: Option<(String, String)>,
    pub newer: Option<(u32, Age)>,
    pub older: Option<(u32, Age)>,
    pub size: Option<(SizeOp, u64, Unit)>,
    /// Those it must have (true) or must not.
    pub attributes: Vec<(Attribute, bool)>,
    pub duplicates: Option<Duplicates>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub text: String,
    pub whole_words: bool,
    pub case_sensitive: bool,
    pub regex: bool,
    /// `text` is bytes: `48 65 6c 6c 6f`.
    pub hex: bool,
    /// Files without it.
    pub not_containing: bool,
    pub utf8: bool,
    pub utf16: bool,
    /// The system's legacy code page, as Windows' ANSI one.
    pub ansi: bool,
    /// docx, xlsx, pptx, odt, ods, odp: their text, not their zip.
    pub office: bool,
}

impl Default for Text {
    fn default() -> Self {
        Text {
            text: String::new(),
            whole_words: false,
            case_sensitive: false,
            regex: false,
            hex: false,
            not_containing: false,
            utf8: true,
            utf16: false,
            ansi: false,
            office: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Age {
    Minutes,
    Hours,
    #[default]
    Days,
    Weeks,
    Months,
    Years,
}

impl Age {
    pub const ALL: [Age; 6] = [Age::Minutes, Age::Hours, Age::Days, Age::Weeks, Age::Months, Age::Years];

    pub fn name(self) -> String {
        match self {
            Age::Minutes => crate::t!("search.age.minutes"),
            Age::Hours => crate::t!("search.age.hours"),
            Age::Days => crate::t!("search.age.days"),
            Age::Weeks => crate::t!("search.age.weeks"),
            Age::Months => crate::t!("search.age.months"),
            Age::Years => crate::t!("search.age.years"),
        }
    }

    /// `n` of these before `now`; further back than 1970 is 1970, older than any file.
    fn before(self, n: u32, now: chrono::DateTime<Local>) -> SystemTime {
        let minutes = |m: i64| chrono::Duration::try_minutes(m).and_then(|ago| now.checked_sub_signed(ago));
        let months = |m: u32| now.checked_sub_months(chrono::Months::new(m));
        let time = match self {
            Age::Minutes => minutes(n as i64),
            Age::Hours => minutes(n as i64 * 60),
            Age::Days => minutes(n as i64 * 60 * 24),
            Age::Weeks => minutes(n as i64 * 60 * 24 * 7),
            Age::Months => months(n),
            Age::Years => months(n.saturating_mul(12)),
        };
        time.filter(|time| time.timestamp() >= 0).map_or(SystemTime::UNIX_EPOCH, SystemTime::from)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SizeOp {
    #[default]
    Equal,
    Less,
    More,
}

impl SizeOp {
    pub const ALL: [SizeOp; 3] = [SizeOp::Equal, SizeOp::Less, SizeOp::More];

    pub fn name(self) -> &'static str {
        match self {
            SizeOp::Equal => "=",
            SizeOp::Less => "<",
            SizeOp::More => ">",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Bytes,
    #[default]
    Kilo,
    Mega,
    Giga,
}

impl Unit {
    pub const ALL: [Unit; 4] = [Unit::Bytes, Unit::Kilo, Unit::Mega, Unit::Giga];

    pub fn name(self) -> String {
        match self {
            Unit::Bytes => crate::t!("search.unit.bytes"),
            Unit::Kilo => "KB".into(),
            Unit::Mega => "MB".into(),
            Unit::Giga => "GB".into(),
        }
    }

    fn bytes(self) -> u64 {
        match self {
            Unit::Bytes => 1,
            Unit::Kilo => 1 << 10,
            Unit::Mega => 1 << 20,
            Unit::Giga => 1 << 30,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Attribute {
    Directory,
    /// A dot file.
    Hidden,
    /// Its owner may not write it.
    ReadOnly,
    Executable,
    Link,
}

impl Attribute {
    pub const ALL: [Attribute; 5] =
        [Attribute::Directory, Attribute::Hidden, Attribute::ReadOnly, Attribute::Executable, Attribute::Link];

    pub fn name(self) -> String {
        match self {
            Attribute::Directory => crate::t!("search.attribute.directory"),
            Attribute::Hidden => crate::t!("search.attribute.hidden"),
            Attribute::ReadOnly => crate::t!("search.attribute.read_only"),
            Attribute::Executable => crate::t!("search.attribute.executable"),
            Attribute::Link => crate::t!("search.attribute.link"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Duplicates {
    pub name: bool,
    pub size: bool,
    pub content: bool,
}

/// What a search reports as it goes.
pub enum Event {
    /// Looking in this folder now.
    Folder(PathBuf),
    Found(Found),
}

#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    /// A file inside the archive at `path`.
    pub member: Option<archive::Member>,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Duplicates: the set of alike files it is in.
    pub group: Option<usize>,
    /// Text found: the first line it is on, numbered from 1, cut short around it.
    pub line: Option<(u64, String)>,
}

impl Found {
    /// `/home/me/a.zip/docs/b.txt` for a file in an archive.
    pub fn shown(&self) -> String {
        match &self.member {
            Some(member) => self.path.join(&member.inside).display().to_string(),
            None => self.path.display().to_string(),
        }
    }
}

/// `places` are folders or files from an earlier search; blocks, so run it off the UI thread.
pub fn run(query: &Query, places: &[PathBuf], stop: &AtomicBool, event: &mut dyn FnMut(Event)) -> Result<(), String> {
    let search = Search::new(query, stop)?;
    if places.is_empty() {
        return Err(crate::t!("search.error.no_place"));
    }
    // A place inside another is searched with it, not twice.
    let mut places = places.to_vec();
    places.sort();
    places.dedup_by(|inner, outer| inner.starts_with(outer));
    let places = &places[..];
    // Duplicates are compared once all are found.
    let mut found = Vec::new();
    let mut out = |reported: Event| match (reported, query.duplicates) {
        (Event::Found(hit), Some(_)) => found.push(hit),
        (reported, _) => event(reported),
    };
    match query.locate {
        true => search.check_paths(&search.located(places)?, &mut out),
        false => {
            let mut dirs = Vec::new();
            for place in places {
                match fs::metadata(place) {
                    Ok(meta) if meta.is_dir() => dirs.push(place.clone()),
                    // A file chosen to check.
                    Ok(_) => {
                        if let Some(hit) = search.check_path(place) {
                            out(Event::Found(hit));
                        }
                    }
                    Err(err) => return Err(format!("{}: {err}", place.display())),
                }
            }
            search.walk(&dirs, &mut out);
        }
    }
    if let Some(how) = query.duplicates {
        for hit in duplicates(found, how, stop) {
            event(Event::Found(hit));
        }
    }
    Ok(())
}

/// Whether the locate index can be searched; Windows' drives have their NTFS one.
pub fn has_locate() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    cfg!(windows) || std::env::split_paths(&path).any(|dir| dir.join("locate").is_file())
}

/// Where "Drives" offers to search: the root, home, and mounted disks.
pub fn drives() -> Vec<PathBuf> {
    let mut drives = vec![PathBuf::from("/")];
    drives.extend(std::env::home_dir());
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let mut fields = line.split(' ');
        let (Some(device), Some(point)) = (fields.next(), fields.next()) else {
            continue;
        };
        // `\040` is a space in a mount point.
        let point = PathBuf::from(point.replace("\\040", " "));
        let disk = device.starts_with("/dev/") || line.contains(" fuse.") || line.contains(" nfs");
        let user = ["/media/", "/run/media/", "/mnt/"].iter().any(|dir| point.starts_with(dir))
            || std::env::home_dir().is_some_and(|home| point.starts_with(&home) && point != home);
        if disk && user && !drives.contains(&point) {
            drives.push(point);
        }
    }
    drives
}

/// Today as `day` reads it.
pub fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// A day as saved searches keep it: `2026-11-12`.
pub fn day(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// The folders of "Search in", `~` being home.
pub fn places(text: &str) -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let places = text.split(';').map(str::trim).filter(|place| !place.is_empty());
    places.map(|place| crate::command::resolve(place, &home)).collect()
}

struct Search<'a> {
    stop: &'a AtomicBool,
    /// The names searched for; none: all.
    names: Option<Regex>,
    /// Plain words instead, lower case: found as rank finds them, similar ones too.
    words: Vec<String>,
    /// Typed `ext:` and `type:`: lower case, files only.
    extensions: Vec<String>,
    /// Typed `size:`, in bytes: more than, less than.
    typed_size: (Option<u64>, Option<u64>),
    /// Typed `file:` (true) or `folder:` (false).
    files: Option<bool>,
    /// Files and folders left out, and folders not looked into.
    left_out: Option<Regex>,
    folders_left_out: Option<Regex>,
    depth: Option<u32>,
    archives: bool,
    text: Option<TextSearch>,
    since: Option<SystemTime>,
    until: Option<SystemTime>,
    size: Option<(SizeOp, u64, Unit)>,
    attributes: Vec<(Attribute, bool)>,
    /// What locate is asked: names' globs, or a regular expression.
    #[cfg(not(windows))]
    locate_args: Vec<String>,
}

/// What a file's data is checked for.
struct TextSearch {
    hex: Option<Vec<u8>>,
    bytes: Option<BytesRegex>,
    text: Option<Regex>,
    utf8: bool,
    utf16: bool,
    ansi: Option<u16>,
    office: bool,
    not_containing: bool,
}

/// A file or folder, as the criteria see it.
struct Candidate<'a> {
    name: &'a str,
    is_dir: bool,
    is_link: bool,
    size: u64,
    modified: Option<SystemTime>,
    /// Unix permission bits.
    mode: Option<u32>,
}

const CHUNK: u64 = 1 << 20;
/// Lines kept from a chunk for the next, for a match across lines; a hex string's bytes.
// shortcut: a match across more lines than fit in this is missed; join chunks if one ever is.
const OVERLAP: usize = 64 << 10;
/// A line longer than a chunk is read on to its end, up to this.
// shortcut: longer lines searched in pieces, anchored at their edges; raise it if one matters.
const LONGEST: usize = 16 << 20;

impl<'a> Search<'a> {
    fn new(query: &Query, stop: &'a AtomicBool) -> Result<Self, String> {
        // A regular expression's `|` and `:` are its own.
        let split = query.names.split_once('|').filter(|_| !query.regex);
        let (wanted, left_out) = split.unwrap_or((&query.names, ""));
        let typed = match query.regex {
            true => typed::Typed { names: wanted.to_owned(), ..Default::default() },
            false => typed::parse(wanted)?,
        };
        let wanted = typed.names.as_str();
        let words = plain_words(wanted, query.regex);
        let (mut files_out, mut folders_out) = (Vec::new(), Vec::new());
        for mask in left_out.split([' ', ';']).filter(|mask| !mask.is_empty()) {
            match mask.strip_suffix(['/', '\\']) {
                Some(folder) => folders_out.push(contains(folder)),
                None => files_out.push(contains(mask)),
            }
        }
        let masks: Vec<String> = wanted.split([' ', ';']).filter(|m| !m.is_empty()).map(contains).collect();
        let names = match query.regex {
            true => Some(Regex::new(&format!("(?i){}", wanted.trim())).map_err(|err| crate::t!("search.error.names_regex", err = err))?),
            false if masks.iter().any(|mask| mask == "*") => None,
            false => masks_regex(&masks),
        };
        // Globs on the name let plocate use its index; a regular expression reads it all.
        #[cfg(not(windows))]
        let locate_args = match query.regex {
            true => vec!["-b".into(), "--regex".into(), wanted.trim().to_owned()],
            false if masks.is_empty() => vec!["-b".into(), "*".into()],
            false => ["-b".to_owned()].into_iter().chain(masks).collect(),
        };
        let day = |text: &str, end: bool| -> Result<SystemTime, String> {
            let date = NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
                .map_err(|_| crate::t!("search.error.date", text = text))?;
            let date = if end { date.succ_opt().unwrap_or(date) } else { date };
            let midnight = date.and_hms_opt(0, 0, 0).expect("midnight");
            let local = Local.from_local_datetime(&midnight).earliest().ok_or_else(|| crate::t!("search.error.local_time", text = text))?;
            Ok(local.into())
        };
        let now = Local::now();
        let mut since = query.newer.map(|(n, age)| age.before(n, now));
        let mut until = query.older.map(|(n, age)| age.before(n, now));
        if let Some((from, to)) = &query.between {
            let (from, to) = (day(from, false)?, day(to, true)?);
            since = Some(since.map_or(from, |since| since.max(from)));
            until = Some(until.map_or(to, |until| until.min(to)));
        }
        let text = query.text.as_ref().map(TextSearch::new).transpose()?;
        if let Some(more) = typed.since {
            since = Some(since.map_or(more, |since| since.max(more)));
        }
        if let Some(less) = typed.until {
            until = Some(until.map_or(less, |until| until.min(less)));
        }
        Ok(Search {
            stop,
            names: if words.is_empty() { names } else { None },
            words,
            extensions: typed.extensions,
            typed_size: typed.size,
            files: typed.files,
            left_out: masks_regex(&files_out),
            folders_left_out: masks_regex(&folders_out),
            depth: query.depth,
            archives: query.archives,
            text,
            since,
            until,
            size: query.size,
            attributes: query.attributes.clone(),
            #[cfg(not(windows))]
            locate_args,
        })
    }

    /// The folders' trees, a thread a core; what fits comes to `out` on this one, as it is found.
    fn walk(&self, dirs: &[PathBuf], out: &mut dyn FnMut(Event)) {
        // Folders still to look in, with their depth, and how many are being looked in.
        let queue = Mutex::new((dirs.iter().map(|dir| (dir.clone(), 0)).collect::<Vec<_>>(), 0));
        let ready = Condvar::new();
        let (sent, heard) = mpsc::channel();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let sent = sent.clone();
                let (queue, ready) = (&queue, &ready);
                scope.spawn(move || loop {
                    let mut state = queue.lock().expect("queue");
                    let (dir, depth) = loop {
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
                    // A panic here would leave the others waiting for this one for ever.
                    let look = || self.look_in(&dir, depth, &mut |event| drop(sent.send(event)));
                    let deeper = std::panic::catch_unwind(std::panic::AssertUnwindSafe(look)).unwrap_or_default();
                    let mut state = queue.lock().expect("queue");
                    let pushed = deeper.len();
                    state.0.extend(deeper.into_iter().map(|dir| (dir, depth + 1)));
                    state.1 -= 1;
                    match state.0.is_empty() && state.1 == 0 {
                        true => ready.notify_all(),
                        false => (0..pushed.min(threads)).for_each(|_| ready.notify_one()),
                    }
                });
            }
            drop(sent);
            for event in heard {
                out(event);
            }
        });
    }

    /// A folder's entries that fit go to `out`; the folders in it to look in come back.
    /// The listing tells a folder from a file; the rest is read only for a name that fits or an archive.
    fn look_in(&self, dir: &Path, depth: u32, out: &mut dyn FnMut(Event)) -> Vec<PathBuf> {
        if self.stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        out(Event::Folder(dir.to_owned()));
        let Ok(listed) = list(dir) else {
            return Vec::new();
        };
        let deeper = self.depth.is_none_or(|max| depth < max);
        let mut dirs = Vec::new();
        for entry in listed {
            let name = entry.path.file_name().unwrap_or_default();
            let text = name.to_string_lossy();
            if entry.is_dir && self.folders_left_out.as_ref().is_some_and(|out| out.is_match(&text)) {
                continue;
            }
            let named = self.named(&text, (!entry.is_link).then_some(entry.is_dir));
            let archived = self.archives && !entry.is_dir && archive::is_archive(name);
            if (named || archived)
                && let Some(stat) = entry.stat.or_else(|| Self::stat_path(&entry.path))
            {
                if named && let Some(found) = self.check(&entry.path, &stat) {
                    out(Event::Found(found));
                }
                if archived && !stat.is_dir && !stat.online {
                    self.in_archive(&entry.path, out);
                }
            }
            if entry.is_dir && deeper {
                dirs.push(entry.path);
            }
        }
        dirs
    }

    fn stat_path(path: &Path) -> Option<Stat> {
        Self::stat_of(path, fs::symlink_metadata(path).ok()?)
    }

    fn stat_of(path: &Path, meta: fs::Metadata) -> Option<Stat> {
        let is_link = meta.file_type().is_symlink();
        let meta = if is_link { fs::metadata(path).unwrap_or(meta) } else { meta };
        #[cfg(unix)]
        let mode = Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()));
        #[cfg(not(unix))]
        let mode = meta.permissions().readonly().then_some(0o444);
        Some(Stat {
            is_dir: meta.is_dir(),
            is_link,
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            mode,
            online: crate::online_only(&meta) || !(meta.is_file() || meta.is_dir()),
        })
    }

    /// The index's paths, a thread a core.
    fn check_paths(&self, paths: &[PathBuf], out: &mut dyn FnMut(Event)) {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let (sent, heard) = mpsc::channel();
        std::thread::scope(|scope| {
            for part in paths.chunks(paths.len().div_ceil(threads).max(1)) {
                let sent = sent.clone();
                scope.spawn(move || {
                    for path in part.iter().take_while(|_| !self.stop.load(Ordering::Relaxed)) {
                        if let Some(hit) = self.check_path(path) {
                            drop(sent.send(Event::Found(hit)));
                        }
                    }
                });
            }
            drop(sent);
            for event in heard {
                out(event);
            }
        });
    }

    /// A path named, not walked to: the locate index's, or one chosen.
    fn check_path(&self, path: &Path) -> Option<Found> {
        let stat = Self::stat_path(path)?;
        self.check(path, &stat)
    }

    fn check(&self, path: &Path, stat: &Stat) -> Option<Found> {
        let name = path.file_name()?.to_string_lossy();
        let candidate = Candidate {
            name: &name,
            is_dir: stat.is_dir,
            is_link: stat.is_link,
            size: stat.size,
            modified: stat.modified,
            mode: stat.mode,
        };
        if !self.fits(&candidate) {
            return None;
        }
        let line = match &self.text {
            Some(_) if stat.online => return None,
            Some(text) => text.in_file(path, self.stop)?,
            None => None,
        };
        Some(Found {
            path: path.to_owned(),
            member: None,
            is_dir: stat.is_dir,
            size: stat.size,
            modified: stat.modified,
            group: None,
            line,
        })
    }

    /// The name is one searched for, not one left out; a link's kind, and so its left-out names, known only once read.
    fn named(&self, name: &str, is_dir: Option<bool>) -> bool {
        let left_out = match is_dir {
            Some(true) => self.folders_left_out.as_ref(),
            Some(false) => self.left_out.as_ref(),
            None => None,
        };
        let wanted = match self.words.is_empty() {
            true => self.names.as_ref().is_none_or(|names| names.is_match(name)),
            false => rank(name, &self.words).is_some(),
        };
        wanted && !left_out.is_some_and(|out| out.is_match(name))
    }

    /// All but the text.
    fn fits(&self, candidate: &Candidate) -> bool {
        if !self.named(candidate.name, Some(candidate.is_dir)) {
            return false;
        }
        // Folders have no text, size or extension to compare.
        let typed_size = self.typed_size != (None, None);
        if candidate.is_dir && (self.text.is_some() || self.size.is_some() || typed_size || !self.extensions.is_empty()) {
            return false;
        }
        if self.files.is_some_and(|files| files == candidate.is_dir) {
            return false;
        }
        if !self.extensions.is_empty() {
            let extension = candidate.name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase());
            if !extension.is_some_and(|extension| self.extensions.contains(&extension)) {
                return false;
            }
        }
        let (more, less) = self.typed_size;
        if more.is_some_and(|more| candidate.size <= more) || less.is_some_and(|less| candidate.size >= less) {
            return false;
        }
        let modified = candidate.modified;
        if self.since.is_some_and(|since| modified.is_none_or(|time| time < since))
            || self.until.is_some_and(|until| modified.is_none_or(|time| time >= until))
        {
            return false;
        }
        if let Some((op, n, unit)) = self.size {
            let size = candidate.size;
            let fits = match op {
                SizeOp::Equal => size / unit.bytes() == n,
                SizeOp::Less => size < n * unit.bytes(),
                SizeOp::More => size > n * unit.bytes(),
            };
            if !fits {
                return false;
            }
        }
        self.attributes.iter().all(|&(attribute, wanted)| {
            let mode = candidate.mode.unwrap_or(0o644);
            let has = match attribute {
                Attribute::Directory => candidate.is_dir,
                Attribute::Hidden => candidate.name.starts_with('.'),
                Attribute::ReadOnly => mode & 0o200 == 0,
                Attribute::Executable => !candidate.is_dir && mode & 0o111 != 0,
                Attribute::Link => candidate.is_link,
            };
            has == wanted
        })
    }

    /// The archive's files that fit; their text from a copy taken out.
    fn in_archive(&self, path: &Path, out: &mut dyn FnMut(Event)) {
        let Ok(items) = archive::list(path) else {
            return;
        };
        let fits = items.into_iter().filter(|item| {
            let name = item.path.file_name().unwrap_or_default().to_string_lossy();
            let attrs = &item.entry.attributes;
            let candidate = Candidate {
                name: &name,
                is_dir: item.entry.is_dir,
                is_link: attrs.starts_with('l'),
                size: item.entry.size,
                modified: item.entry.modified,
                mode: unix_mode(attrs),
            };
            self.fits(&candidate)
        });
        let fits: Vec<archive::Item> = fits.collect();
        let hit = |item: &archive::Item, line| Found {
            path: path.to_owned(),
            member: Some(archive::Member {
                archive: path.to_owned(),
                listed: item.listed.clone(),
                name: item.path.file_name().unwrap_or_default().to_owned(),
                inside: item.path.clone(),
            }),
            is_dir: item.entry.is_dir,
            size: item.entry.size,
            modified: item.entry.modified,
            group: None,
            line,
        };
        let Some(text) = &self.text else {
            return fits.iter().for_each(|item| out(Event::Found(hit(item, None))));
        };
        if fits.is_empty() {
            return;
        }
        let Ok(dir) = archive::fresh_scratch() else {
            return;
        };
        let listed: Vec<&str> = fits.iter().map(|item| item.listed.as_str()).collect();
        if archive::extract(path, &listed, &dir, true).is_ok() {
            for item in &fits {
                if let Some(line) = text.in_file(&dir.join(&item.path), self.stop) {
                    out(Event::Found(hit(item, line)));
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The index's paths in `places`, as deep as asked: locate's, or on Windows the drives' NTFS index.
    fn located(&self, places: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        #[cfg(windows)]
        let paths = self.ntfs_names(places)?;
        #[cfg(not(windows))]
        let paths = self.locate()?;
        // Windows' names are case aside, `\\?\C:\` is C:\.
        let key = |path: &Path| match cfg!(windows) {
            true => PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()),
            false => path.to_owned(),
        };
        let places: Vec<PathBuf> = places.iter().map(|place| key(place)).collect();
        let within = |path: &PathBuf| {
            let path = key(path);
            places.iter().any(|place| {
                let Ok(below) = path.strip_prefix(place) else {
                    return false;
                };
                let levels = below.components().count() as u32;
                levels > 0 && self.depth.is_none_or(|depth| levels <= depth + 1)
            })
        };
        Ok(paths.into_iter().filter(within).collect())
    }

    #[cfg(not(windows))]
    fn locate(&self) -> Result<Vec<PathBuf>, String> {
        let output = std::process::Command::new("locate")
            .args(["-0", "-e", "-i"])
            .args(&self.locate_args)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| format!("locate: {err}"))?;
        // 1: nothing found.
        if !output.status.success() && output.status.code() != Some(1) {
            return Err(format!("locate: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        let paths = output.stdout.split(|&byte| byte == 0).filter(|path| !path.is_empty());
        Ok(paths.map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned())).collect())
    }

    /// The names that fit on the places' drives, from each one's master file table as Everything reads it; as administrator only.
    // shortcut: a file with hard links is found by one of its names (System32's are WinSxS's); read the table's own records for all.
    #[cfg(windows)]
    fn ntfs_names(&self, places: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use std::path::{Component, Prefix};
        use windows::Win32::Foundation::{ERROR_HANDLE_EOF, HANDLE};
        const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00b3;
        const DIRECTORY: u32 = 0x10;
        const REPARSE_POINT: u32 = 0x400;
        // A record's number; the top 16 bits are its reuse count.
        const NUMBER: u64 = 0xffff_ffff_ffff;
        const ROOT: u64 = 5;
        let mut drives: Vec<u8> = places
            .iter()
            .filter_map(|place| match place.components().next() {
                Some(Component::Prefix(prefix)) => match prefix.kind() {
                    Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter.to_ascii_uppercase()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        drives.sort_unstable();
        drives.dedup();
        let mut paths = Vec::new();
        for letter in drives {
            let drive = format!("{}:", letter as char);
            // Not running as administrator: opened by an elevated helper, after the system's prompt.
            let volume = match File::open(format!(r"\\.\{drive}")) {
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => crate::system::elevate::open_volume(&drive),
                opened => opened,
            }
            .map_err(|err| format!("{drive} {err}"))?;
            // Folders by number, to make paths of once all are read; the names that fit, by their folder's number.
            let mut folders: HashMap<u64, (u64, OsString)> = HashMap::new();
            let mut fit: Vec<(u64, OsString)> = Vec::new();
            let mut buf = vec![0u8; 1 << 20];
            // MFT_ENUM_DATA_V0: from this record on, all changes.
            let mut from = [0, 0, i64::MAX as u64];
            loop {
                if self.stop.load(Ordering::Relaxed) {
                    return Ok(Vec::new());
                }
                let mut got = 0u32;
                // SAFETY: the volume is open; both buffers live through the call, with their sizes.
                let read = unsafe {
                    windows::Win32::System::IO::DeviceIoControl(
                        HANDLE(volume.as_raw_handle()),
                        FSCTL_ENUM_USN_DATA,
                        Some(from.as_ptr().cast()),
                        size_of_val(&from) as u32,
                        Some(buf.as_mut_ptr().cast()),
                        buf.len() as u32,
                        Some(&mut got),
                        None,
                    )
                };
                match read {
                    Err(err) if err.code() == ERROR_HANDLE_EOF.to_hresult() => break,
                    Err(err) => return Err(format!("{drive} {}", err.message())),
                    Ok(()) => {}
                }
                let got = &buf[..(got as usize).min(buf.len())];
                let Some(next) = got.get(..8) else { break };
                from[0] = u64::from_ne_bytes(next.try_into().expect("8"));
                // USN_RECORD_V2s: length, numbers at 8 and 16, attributes at 52, the name's length and place at 56 and 58.
                let mut rest = &got[8..];
                while rest.len() >= 60 {
                    let n = |at: usize, len: usize| rest[at..at + len].iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b));
                    let length = n(0, 4) as usize;
                    if length < 60 || length > rest.len() {
                        break;
                    }
                    let (number, parent, attributes) = (n(8, 8) & NUMBER, n(16, 8) & NUMBER, n(52, 4) as u32);
                    let (name_len, name_at) = (n(56, 2) as usize, n(58, 2) as usize);
                    let wide: Vec<u16> = rest.get(name_at..name_at + name_len).unwrap_or_default().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                    let name = OsString::from_wide(&wide);
                    let is_dir = attributes & DIRECTORY != 0;
                    if number != ROOT && self.named(&name.to_string_lossy(), (attributes & REPARSE_POINT == 0).then_some(is_dir)) {
                        fit.push((parent, name.clone()));
                    }
                    if is_dir {
                        folders.insert(number, (parent, name));
                    }
                    rest = &rest[length..];
                }
            }
            let mut made = HashMap::from([(ROOT, Some(PathBuf::from(format!("{drive}\\"))))]);
            paths.extend(fit.into_iter().filter_map(|(parent, name)| Some(folder_path(parent, &folders, &mut made, 0)?.join(name))));
        }
        Ok(paths)
    }
}

/// A folder's path by its folders up to the root, each made once; None for one not on the way to the root.
#[cfg(windows)]
fn folder_path(
    number: u64,
    folders: &HashMap<u64, (u64, std::ffi::OsString)>,
    made: &mut HashMap<u64, Option<PathBuf>>,
    depth: usize,
) -> Option<PathBuf> {
    if let Some(path) = made.get(&number) {
        return path.clone();
    }
    let (parent, name) = folders.get(&number)?;
    // A loop of folders, in a damaged table.
    let path = (depth < 1024).then(|| folder_path(*parent, folders, made, depth + 1)).flatten().map(|dir| dir.join(name));
    made.insert(number, path.clone());
    path
}

struct Stat {
    is_dir: bool,
    is_link: bool,
    size: u64,
    modified: Option<SystemTime>,
    mode: Option<u32>,
    /// Not read: a cloud file only online, which reading would download, or a pipe or device, which never ends.
    online: bool,
}

/// A folder's entry, and its details when the listing has them (Windows', macOS').
struct Listed {
    path: PathBuf,
    is_dir: bool,
    is_link: bool,
    stat: Option<Stat>,
}

#[cfg(not(target_os = "macos"))]
use list_plain as list;

/// Names and details in bulk by getattrlistbulk, not a stat a file.
#[cfg(target_os = "macos")]
fn list(dir: &Path) -> io::Result<Vec<Listed>> {
    thread_local! {
        static BUF: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; 64 << 10]);
    }
    BUF.with_borrow_mut(|buf| list_bulk(dir, buf))
}

#[cfg(target_os = "macos")]
fn list_bulk(dir: &Path, buf: &mut [u8]) -> io::Result<Vec<Listed>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    // Not in libc: <sys/attr.h> and <sys/vnode.h>.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const SF_DATALESS: u32 = 0x4000_0000;
    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;
    let folder = File::open(dir)?;
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_ACCESSMASK
            | libc::ATTR_CMN_FLAGS,
        volattr: 0,
        dirattr: 0,
        fileattr: libc::ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };
    let mut listed = Vec::new();
    loop {
        let wanted = (&raw mut wanted).cast();
        // SAFETY: the folder is open, the list and buffer live through the call, the size is the buffer's.
        let count = unsafe { libc::getattrlistbulk(folder.as_raw_fd(), wanted, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if count < 0 {
            // A file system without it: as everywhere else.
            return match listed.is_empty() {
                true => list_plain(dir),
                false => Err(io::Error::last_os_error()),
            };
        }
        if count == 0 {
            return Ok(listed);
        }
        let mut entry = 0;
        for _ in 0..count {
            // Each: its length, which attributes came, then those in their bits' order; unaligned.
            let read = |at: usize, len: usize| buf.get(entry + at..entry + at + len).ok_or(io::ErrorKind::InvalidData);
            let u32_at = |at: usize| read(at, 4).map(|b| u32::from_ne_bytes(b.try_into().expect("4")));
            let u64_at = |at: usize| read(at, 8).map(|b| u64::from_ne_bytes(b.try_into().expect("8")));
            let length = u32_at(0)? as usize;
            let (common, file) = (u32_at(4)?, u32_at(16)?);
            let mut at = 24;
            let mut next = |len: usize| {
                at += len;
                at - len
            };
            let error = match common & ATTR_CMN_ERROR {
                0 => 0,
                _ => u32_at(next(4))?,
            };
            let name = match common & libc::ATTR_CMN_NAME {
                0 => None,
                _ => {
                    let field = next(8);
                    let (offset, len) = (u32_at(field)? as i32 as isize, u32_at(field + 4)? as usize);
                    let start = (field as isize + offset) as usize;
                    // The length counts its closing NUL.
                    Some(std::ffi::OsStr::from_bytes(read(start, len.saturating_sub(1))?).to_owned())
                }
            };
            let kind = if common & libc::ATTR_CMN_OBJTYPE != 0 { u32_at(next(4))? } else { 0 };
            let modified = match common & libc::ATTR_CMN_MODTIME {
                0 => None,
                _ => {
                    let field = next(16);
                    let (seconds, nanos) = (u64_at(field)? as i64, u64_at(field + 8)? as u32);
                    let since = std::time::Duration::new(seconds.unsigned_abs(), nanos);
                    match seconds < 0 {
                        true => SystemTime::UNIX_EPOCH.checked_sub(since),
                        false => SystemTime::UNIX_EPOCH.checked_add(since),
                    }
                }
            };
            let mode = if common & libc::ATTR_CMN_ACCESSMASK != 0 { Some(u32_at(next(4))? & 0o7777) } else { None };
            let flags = if common & libc::ATTR_CMN_FLAGS != 0 { u32_at(next(4))? } else { 0 };
            let size = if file & libc::ATTR_FILE_DATALENGTH != 0 { u64_at(next(8))? } else { 0 };
            entry += length;
            let Some(name) = name.filter(|_| error == 0 && length > 0) else {
                continue;
            };
            let (is_dir, is_link) = (kind == VDIR, kind == VLNK);
            let stat = Stat { is_dir, is_link, size, modified, mode, online: !is_dir && (kind != VREG || flags & SF_DATALESS != 0) };
            // A link's details are its target's, read as elsewhere.
            listed.push(Listed { path: dir.join(name), is_dir, is_link, stat: (!is_link).then_some(stat) });
        }
    }
}

/// As read_dir lists them: Windows' with their details, Linux's read for the names that need them.
fn list_plain(dir: &Path) -> io::Result<Vec<Listed>> {
    let entries = fs::read_dir(dir)?.flatten().filter_map(|entry| {
        let kind = entry.file_type().ok()?;
        let path = entry.path();
        let stat = match cfg!(windows) && !kind.is_symlink() {
            true => entry.metadata().ok().and_then(|meta| Search::stat_of(&path, meta)),
            false => None,
        };
        Some(Listed { path, is_dir: kind.is_dir(), is_link: kind.is_symlink(), stat })
    });
    Ok(entries.collect())
}

/// Masks (`*` any run, `?` one character) as one regular expression, case aside; no masks, none.
fn masks_regex(masks: &[String]) -> Option<Regex> {
    let glob = |mask: &String| -> String {
        mask.chars()
            .map(|c| match c {
                '*' => ".*".to_owned(),
                '?' => ".".to_owned(),
                c => regex::escape(c.encode_utf8(&mut [0; 4])),
            })
            .collect()
    };
    let each: Vec<String> = masks.iter().map(glob).collect();
    (!each.is_empty()).then(|| Regex::new(&format!("(?is)^(?:{})$", each.join("|"))).expect("escaped"))
}

/// The words typed, lower case, when they are plain: no wildcards, no regular expression.
fn plain_words(wanted: &str, regex: bool) -> Vec<String> {
    let words: Vec<String> = wanted.split([' ', ';']).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    match regex || words.iter().any(|word| word.contains(['*', '?'])) {
        true => Vec::new(),
        false => words,
    }
}

/// What a search's results are ranked by: its plain words, typed filters left out; none to rank by.
pub fn ranked_by(query: &Query) -> Vec<String> {
    let wanted = query.names.split_once('|').filter(|_| !query.regex).map_or(query.names.as_str(), |(wanted, _)| wanted);
    match query.regex {
        true => Vec::new(),
        false => typed::parse(wanted).map(|typed| plain_words(&typed.names, false)).unwrap_or_default(),
    }
}

/// A name without wildcards is any name with it in.
fn contains(mask: &str) -> String {
    match mask.contains(['*', '?']) {
        true => mask.to_owned(),
        false => format!("*{mask}*"),
    }
}

/// `-rwxr-xr-x` as 7-Zip lists a Unix file, as permission bits.
fn unix_mode(attributes: &str) -> Option<u32> {
    let bits = attributes.get(attributes.len().checked_sub(9)?..)?;
    let mode = bits.chars().fold(0, |mode, c| mode << 1 | u32::from(c != '-'));
    bits.chars().all(|c| "rwxsStT-".contains(c)).then_some(mode)
}

impl TextSearch {
    fn new(text: &Text) -> Result<Self, String> {
        if text.text.is_empty() {
            return Err(crate::t!("search.error.no_text"));
        }
        if text.hex {
            let digits: String = text.text.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = (0..digits.len())
                .step_by(2)
                .map(|at| digits.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
                .collect::<Option<Vec<u8>>>()
                .filter(|bytes| !bytes.is_empty())
                .ok_or_else(|| crate::t!("search.error.hex", text = text.text))?;
            return Ok(TextSearch {
                hex: Some(bytes),
                bytes: None,
                text: None,
                utf8: false,
                utf16: false,
                ansi: None,
                office: false,
                not_containing: text.not_containing,
            });
        }
        let pattern = match text.regex {
            true => text.text.clone(),
            false => regex::escape(&text.text),
        };
        let pattern = if text.whole_words { format!(r"\b(?:{pattern})\b") } else { pattern };
        // ^ and $ at each line's start and end, as grep has them.
        let pattern = if text.case_sensitive { format!("(?m){pattern}") } else { format!("(?mi){pattern}") };
        let fail = |err: regex::Error| crate::t!("search.error.text_regex", err = err);
        let any = text.utf8 || text.utf16 || text.ansi;
        Ok(TextSearch {
            hex: None,
            bytes: Some(BytesRegex::new(&pattern).map_err(fail)?),
            text: Some(Regex::new(&pattern).map_err(fail)?),
            // None chosen: UTF-8.
            utf8: text.utf8 || !any,
            utf16: text.utf16,
            ansi: text.ansi.then(|| codepage::system().0),
            office: text.office,
            not_containing: text.not_containing,
        })
    }

    /// Where the file has it, if it fits: the line, none for bytes or a file without it; an unreadable one fits neither.
    fn in_file(&self, path: &Path, stop: &AtomicBool) -> Option<Option<(u64, String)>> {
        let found = match self.office.then(|| office_text(path)).flatten() {
            Some(text) => Ok(self.text.as_ref().and_then(|regex| regex.find(&text)).map(|found| Some(line_at(&text, found.start())))),
            None => self.in_data(path, stop),
        };
        match (found.ok()?, self.not_containing) {
            // Tabs and the like as spaces: a list's line.
            (Some(line), false) => Some(line.map(|(number, text)| (number + 1, text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()))),
            (None, true) => Some(None),
            _ => None,
        }
    }

    /// Chunk by chunk, cut at the last line's end so ^, $ and \b see lines, not chunk edges; the line ends passed counted.
    fn in_data(&self, path: &Path, stop: &AtomicBool) -> io::Result<Option<Place>> {
        let mut file = File::open(path)?;
        let mut buffer = Vec::with_capacity(2 * CHUNK as usize + OVERLAP);
        // UTF-16's byte order, as the file's start says.
        let mut big_endian = None;
        // Lines before the buffer: byte ones, and UTF-16 ones.
        let mut passed = (0, 0);
        loop {
            // Not read to the end: neither containing nor not.
            if stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let read = (&mut file).take(CHUNK).read_to_end(&mut buffer)?;
            let big = *big_endian.get_or_insert_with(|| buffer.starts_with(&[0xfe, 0xff]));
            let last = (read as u64) < CHUNK;
            let even = |at: usize| if self.utf16 { (at + 1) & !1 } else { at }.min(buffer.len());
            let lines = self.hex.is_none() && !last;
            let cut = match memchr::memrchr(b'\n', &buffer) {
                Some(at) if lines => even(at + 1),
                None if lines && buffer.len() < LONGEST => continue,
                _ => buffer.len(),
            };
            if let Some(found) = self.in_bytes(&buffer[..cut], big, passed, last) {
                return Ok(Some(found));
            }
            if last {
                return Ok(None);
            }
            let back = cut.saturating_sub(OVERLAP.max(self.hex.as_ref().map_or(0, Vec::len)));
            let keep = match memchr::memchr(b'\n', &buffer[back..cut]) {
                Some(at) if lines => even(back + at + 1),
                _ if cut < buffer.len() => cut,
                _ => back & !1,
            };
            passed.0 += memchr::memchr_iter(b'\n', &buffer[..keep]).count() as u64;
            if self.utf16 {
                let newline = if big { [0, b'\n'] } else { [b'\n', 0] };
                passed.1 += buffer[..keep].as_chunks::<2>().0.iter().filter(|unit| **unit == newline).count() as u64;
            }
            buffer.drain(..keep);
        }
    }

    /// Where in `bytes` it is: the line, numbered on from those `passed`; but for the `last`, a match touching their end waits for the next chunk.
    fn in_bytes(&self, bytes: &[u8], big_endian: bool, passed: (u64, u64), last: bool) -> Option<Place> {
        if let Some(hex) = &self.hex {
            return memchr::memmem::find(bytes, hex).map(|_| None);
        }
        let on = |(number, line): (u64, String), passed: u64| Some(Some((number + passed, line)));
        if self.utf8
            && let Some(found) = self.bytes.as_ref().and_then(|regex| regex.find_iter(bytes).find(|found| last || found.end() < bytes.len()))
        {
            let start = memchr::memrchr(b'\n', &bytes[..found.start()]).map_or(0, |at| at + 1);
            let end = memchr::memchr(b'\n', &bytes[found.start()..]).map_or(bytes.len(), |at| found.start() + at);
            // Some way either side of it, as text: a long line's middle could be cut in a character.
            let shown = &bytes[start.max(found.start().saturating_sub(BEFORE))..end.min(found.start() + AFTER)];
            let number = memchr::memchr_iter(b'\n', &bytes[..start]).count() as u64;
            let line = String::from_utf8_lossy(shown).trim_matches(|c: char| c == char::REPLACEMENT_CHARACTER || c.is_whitespace()).to_owned();
            return on((number, line), passed.0);
        }
        let text = |decoded: &str| self.text.as_ref()?.find_iter(decoded).find(|found| last || found.end() < decoded.len()).map(|found| line_at(decoded, found.start()));
        if self.utf16
            && let Some(line) = text(&utf16(bytes, big_endian))
        {
            return on(line, passed.1);
        }
        let line = text(&codepage::decode(self.ansi?, bytes))?;
        on(line, passed.0)
    }
}

/// Where the text is: the line's number from 0 and the line; none in bytes searched for.
type Place = Option<(u64, String)>;

/// Characters of a line shown before what was found, so a narrow column still shows it, and after.
const BEFORE: usize = 20;
const AFTER: usize = 200;

/// The line `at` is in: its number from 0, and its text around `at`.
fn line_at(text: &str, at: usize) -> (u64, String) {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let from = text.floor_char_boundary(start.max(at.saturating_sub(BEFORE)));
    let to = text.ceil_char_boundary(end.min(at + AFTER));
    (text[..start].matches('\n').count() as u64, text[from..to].trim().to_owned())
}

fn utf16(bytes: &[u8], big_endian: bool) -> String {
    let encoding = match big_endian {
        true => encoding_rs::UTF_16BE,
        false => encoding_rs::UTF_16LE,
    };
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

/// The text of an Office, OpenDocument or PDF file; None for other files.
fn office_text(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if extension == "pdf" {
        return crate::viewer::pdf::available().then(|| crate::viewer::pdf::text(path).ok()).flatten();
    }
    let parts: &[&str] = match extension.as_str() {
        "docx" | "docm" | "dotx" => &["word/document.xml", "word/header*.xml", "word/footer*.xml"],
        "xlsx" | "xlsm" => &["xl/sharedStrings.xml", "xl/worksheets/*.xml"],
        "pptx" | "pptm" => &["ppt/slides/*.xml"],
        "odt" | "ods" | "odp" | "odg" => &["content.xml"],
        _ => return None,
    };
    let output = archive::seven_zip(&["e", "-so"], Some(path)).args(parts).stderr(Stdio::null()).output().ok()?;
    Some(xml_text(&String::from_utf8_lossy(&output.stdout)))
}

/// XML's text: tags out, a paragraph's end a line's, entities decoded.
fn xml_text(xml: &str) -> String {
    let mut text = String::with_capacity(xml.len() / 2);
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        text.push_str(&decode_entities(&rest[..open]));
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let tag = &rest[open + 1..open + close];
        // Paragraphs, cells and breaks keep words apart.
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        if tag.starts_with('/') && matches!(local, "p" | "c" | "si" | "table-cell" | "h") || matches!(local, "br" | "tab" | "s") {
            text.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(&decode_entities(rest));
    text
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let entity = rest[at + 1..].split_once(';').map(|(name, _)| name).filter(|name| name.len() <= 8);
        let decoded = entity.and_then(|name| match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let number = name.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }
        });
        match (decoded, entity) {
            (Some(c), Some(name)) => {
                out.push(c);
                rest = &rest[at + name.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The files alike in what `how` names, a set after another; sets of one go.
fn duplicates(found: Vec<Found>, how: Duplicates, stop: &AtomicBool) -> Vec<Found> {
    // shortcut: files in archives are not compared; take them out first if asked for.
    // A link is not a copy of its target.
    let files = found.into_iter().filter(|hit| !hit.is_dir && hit.member.is_none() && !hit.path.is_symlink());
    let mut sets: HashMap<(Option<std::ffi::OsString>, Option<u64>), Vec<Found>> = HashMap::new();
    for hit in files {
        let name = how.name.then(|| hit.path.file_name().unwrap_or_default().to_owned());
        let size = (how.size || how.content).then_some(hit.size);
        sets.entry((name, size)).or_default().push(hit);
    }
    let mut sets: Vec<Vec<Found>> = sets.into_values().filter(|set| set.len() > 1).collect();
    if how.content {
        // Files of a size mostly differ early: their first 64 KiB first, then the whole of those still alike.
        let (whole, partly) = split_by(sets, stop, |path| md5_of(path, HEAD)).into_iter().partition(|set| set[0].size <= HEAD);
        sets = whole;
        sets.extend(split_by(partly, stop, |path| md5_of(path, u64::MAX)));
    }
    for set in &mut sets {
        set.sort_by(|a, b| a.path.cmp(&b.path));
    }
    sets.sort_by(|a, b| a[0].path.cmp(&b[0].path));
    let numbered = sets.into_iter().enumerate();
    numbered.flat_map(|(group, set)| set.into_iter().map(move |hit| Found { group: Some(group), ..hit })).collect()
}

const HEAD: u64 = 64 << 10;

/// Each set split by its files' digests, a thread a core: those alike stay together, one alone goes.
fn split_by(sets: Vec<Vec<Found>>, stop: &AtomicBool, digest: impl Fn(&Path) -> io::Result<[u8; 16]> + Sync) -> Vec<Vec<Found>> {
    let files: Vec<&Path> = sets.iter().flatten().map(|hit| hit.path.as_path()).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut digests = vec![None; files.len()];
    std::thread::scope(|scope| {
        let (files, digest) = (&files, &digest);
        // Every n-th file a thread: a set's files, one size, go to different ones.
        let parts: Vec<_> = (0..threads)
            .map(|first| {
                scope.spawn(move || {
                    let mine = files.iter().enumerate().skip(first).step_by(threads);
                    mine.map(|(at, path)| (at, (!stop.load(Ordering::Relaxed)).then(|| digest(path).ok()).flatten())).collect::<Vec<_>>()
                })
            })
            .collect();
        for part in parts {
            for (at, found) in part.join().expect("digests") {
                digests[at] = found;
            }
        }
    });
    let mut digests = digests.into_iter();
    let split = sets.into_iter().flat_map(|set| {
        let mut alike: HashMap<[u8; 16], Vec<Found>> = HashMap::new();
        for hit in set {
            if let Some(Some(digest)) = digests.next() {
                alike.entry(digest).or_default().push(hit);
            }
        }
        alike.into_values().filter(|set| set.len() > 1)
    });
    split.collect()
}

/// The MD5 of a file's first `limit` bytes; an online-only file is not downloaded for it.
fn md5_of(path: &Path, limit: u64) -> io::Result<[u8; 16]> {
    if fs::metadata(path).is_ok_and(|meta| crate::online_only(&meta) || !meta.is_file()) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut hasher = md5::Md5::new();
    io::copy(&mut io::BufReader::with_capacity(256 << 10, File::open(path)?.take(limit)), &mut hasher)?;
    Ok(hasher.finalize().into())
}

/// Saved searches, and what was typed before; the viewer's Find keeps its own.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub searches: Vec<(String, Query)>,
    pub names: Vec<String>,
    pub places: Vec<String>,
    pub texts: Vec<String>,
}

impl Saved {
    pub fn load() -> io::Result<Self> {
        settings::read_json("find_files.json")
    }

    pub fn save(&self) -> io::Result<()> {
        settings::write_json("find_files.json", self)
    }

    /// Puts what was typed first in its history.
    pub fn remember(list: &mut Vec<String>, typed: &str) {
        let typed = typed.trim();
        if typed.is_empty() {
            return;
        }
        list.retain(|old| old != typed);
        list.insert(0, typed.to_owned());
        list.truncate(20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("sc-search-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, data) in [
            ("a.txt", "Hello World\n".as_bytes()),
            ("b.md", b"hello again"),
            ("sub/c.txt", b"nothing here"),
            ("sub/deeper/d.txt", b"Hello deep"),
            ("backup/e.txt", b"Hello backup"),
            (".hidden", b"x"),
            ("copy/a.txt", b"Hello World\n"),
            ("other/a.txt", b"Different!!\n"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        let utf16: Vec<u8> = "Grüße aus Ungarn".encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(root.join("wide.txt"), utf16).unwrap();
        root
    }

    fn names(query: &Query) -> Vec<String> {
        let stop = AtomicBool::new(false);
        let mut found = Vec::new();
        run(query, &places(&query.places), &stop, &mut |event| {
            if let Event::Found(hit) = event {
                let root = Path::new(&query.places);
                // The same on Windows.
                let shown = hit.path.strip_prefix(root).unwrap().display().to_string().replace('\\', "/");
                found.push(match hit.group {
                    Some(group) => format!("{group}:{shown}"),
                    None => shown,
                });
            }
        })
        .unwrap();
        if query.duplicates.is_none() {
            found.sort();
        }
        found
    }

    #[test]
    fn finds_by_name() {
        let root = tree();
        let query = |names: &str| Query {
            names: names.into(),
            places: root.display().to_string(),
            ..Query::default()
        };
        let all_txt = ["a.txt", "backup/e.txt", "copy/a.txt", "other/a.txt", "sub/c.txt", "sub/deeper/d.txt", "wide.txt"];
        assert_eq!(names(&query("*.txt")), all_txt);
        // No wildcard: a part of the name; a folder found by name too.
        assert_eq!(names(&query("deep")), ["sub/deeper"]);
        assert_eq!(names(&query("*.txt | backup/ copy/ other/ wide*")), ["a.txt", "sub/c.txt", "sub/deeper/d.txt"]);
        assert_eq!(names(&Query { depth: Some(0), ..query("*.txt") }), ["a.txt", "wide.txt"]);
        assert_eq!(names(&Query { depth: Some(1), ..query("*.txt") }).len(), 6);
        assert_eq!(names(&Query { regex: true, ..query(r"^[ab]\.(txt|md)$") }), ["a.txt", "b.md", "copy/a.txt", "other/a.txt"]);
        let hidden = Query { attributes: vec![(Attribute::Hidden, true)], ..query("") };
        assert_eq!(names(&hidden), [".hidden"]);
        let folders = Query { attributes: vec![(Attribute::Directory, true)], ..query("") };
        assert_eq!(names(&folders), ["backup", "copy", "other", "sub", "sub/deeper"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_similar_names_and_by_typed_filters() {
        let root = tree();
        let query = |names: &str| Query { names: names.into(), places: root.display().to_string(), ..Query::default() };
        // Letters in order: `bkp` is backup.
        assert_eq!(names(&query("bkp")), ["backup"]);
        assert_eq!(names(&query("ext:md")), ["b.md"]);
        assert_eq!(names(&query("ext:txt size:>11")), ["a.txt", "backup/e.txt", "copy/a.txt", "other/a.txt", "sub/c.txt", "wide.txt"]);
        assert_eq!(names(&query("a file:")), ["a.txt", "copy/a.txt", "other/a.txt"]);
        assert_eq!(names(&query("deep folder:")), ["sub/deeper"]);
        assert_eq!(names(&query("ext:txt dm:1d")).len(), 7);
        assert_eq!(names(&query("ext:txt dm:2001")), Vec::<String>::new());
        let stop = AtomicBool::new(false);
        assert!(run(&query("size:huge"), &[root.clone()], &stop, &mut |_| {}).is_err());
        assert_eq!(ranked_by(&query("Report ext:pdf | old")), ["report"]);
        assert!(ranked_by(&query("*.txt")).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_by_text() {
        let root = tree();
        let query = |text: Text| Query {
            names: "*.txt *.md".into(),
            places: root.display().to_string(),
            text: Some(text),
            ..Query::default()
        };
        let text = |text: &str| Text { text: text.into(), ..Text::default() };
        let hello = ["a.txt", "b.md", "backup/e.txt", "copy/a.txt", "sub/deeper/d.txt"];
        assert_eq!(names(&query(text("hello"))), hello);
        assert_eq!(names(&query(Text { case_sensitive: true, ..text("hello") })), ["b.md"]);
        assert_eq!(names(&query(Text { whole_words: true, ..text("hell") })), Vec::<String>::new());
        assert_eq!(names(&query(Text { regex: true, ..text(r"wor\w+") })), ["a.txt", "copy/a.txt"]);
        assert_eq!(names(&query(Text { hex: true, ..text("44 69 66") })), ["other/a.txt"]);
        let not = names(&query(Text { not_containing: true, ..text("hello") }));
        assert_eq!(not, ["other/a.txt", "sub/c.txt", "wide.txt"]);
        assert_eq!(names(&query(text("Grüße"))), Vec::<String>::new());
        assert_eq!(names(&query(Text { utf16: true, utf8: false, ..text("grüße") })), ["wide.txt"]);
        // Lines, not chunks: "end$" across a chunk's edge; and big-endian text past the first chunk.
        let mut long = "x".repeat(CHUNK as usize - 3) + "end and on\n";
        fs::write(root.join("long.txt"), &long).unwrap();
        assert_eq!(names(&query(Text { regex: true, ..text("end$") })), Vec::<String>::new());
        long.push_str("the end\nmore\n");
        fs::write(root.join("long.txt"), &long).unwrap();
        assert_eq!(names(&query(Text { regex: true, ..text("end$") })), ["long.txt"]);
        // The line it is on, numbered from 1, past the first chunk too; in UTF-16 as well.
        let lines = |query: Query| {
            let mut lines = Vec::new();
            run(&query, &places(&query.places), &AtomicBool::new(false), &mut |event| {
                if let Event::Found(hit) = event {
                    lines.push(hit.line);
                }
            })
            .unwrap();
            lines
        };
        let only = |name: &str, text: Text| Query { names: name.into(), ..query(text) };
        assert_eq!(lines(only("long.txt", Text { regex: true, ..text("end$") })), [Some((2, "the end".to_owned()))]);
        assert_eq!(lines(only("wide.txt", Text { utf16: true, utf8: false, ..text("ungarn") })), [Some((1, "Grüße aus Ungarn".to_owned()))]);
        assert_eq!(lines(only("a.txt", Text { hex: true, ..text("44 69 66") })), [None]);
        // The end of input is the file's, not a chunk's.
        fs::write(root.join("long.txt"), "x".repeat(CHUNK as usize - 4) + "end\nmore\n").unwrap();
        assert_eq!(names(&query(Text { regex: true, ..text(r"end\n\z") })), Vec::<String>::new());
        // Stopped, a file not read to its end is not one without the text.
        let stop = AtomicBool::new(true);
        let search = Search::new(&query(Text { not_containing: true, ..text("hello") }), &stop).unwrap();
        assert_eq!(search.text.as_ref().unwrap().in_file(&root.join("a.txt"), &stop), None);
        let wide: Vec<u8> = [0xfe, 0xff].into_iter().chain(("y".repeat(CHUNK as usize) + "far away").encode_utf16().flat_map(u16::to_be_bytes)).collect();
        fs::write(root.join("long.txt"), wide).unwrap();
        assert_eq!(names(&query(Text { utf16: true, utf8: false, ..text("far away") })), ["long.txt"]);
        fs::remove_file(root.join("long.txt")).unwrap();
        let fails = |query: Query| run(&query, &places(&query.places), &AtomicBool::new(false), &mut |_| {}).is_err();
        assert!(fails(query(text(""))));
        assert!(fails(query(Text { hex: true, ..text("4g") })));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_by_size_and_date() {
        let root = tree();
        let query = Query {
            names: "*.txt".into(),
            places: root.display().to_string(),
            ..Query::default()
        };
        let bigger = Query { size: Some((SizeOp::More, 12, Unit::Bytes)), ..query.clone() };
        assert_eq!(names(&bigger), ["wide.txt"]);
        let exact = Query { size: Some((SizeOp::Equal, 12, Unit::Bytes)), ..query.clone() };
        assert_eq!(names(&exact), ["a.txt", "backup/e.txt", "copy/a.txt", "other/a.txt", "sub/c.txt"]);
        let old = SystemTime::now() - std::time::Duration::from_secs(3 * 86400);
        File::options().write(true).open(root.join("a.txt")).unwrap().set_modified(old).unwrap();
        let recent = Query { newer: Some((2, Age::Days)), ..query.clone() };
        assert!(!names(&recent).contains(&"a.txt".to_owned()));
        assert_eq!(names(&Query { older: Some((2, Age::Days)), ..query.clone() }), ["a.txt"]);
        let today = Local::now().format("%Y-%m-%d").to_string();
        let between = Query { between: Some((today.clone(), today)), ..query.clone() };
        assert_eq!(names(&between).len(), 6);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_duplicates() {
        let root = tree();
        let query = |how| Query {
            names: "a.txt".into(),
            places: root.display().to_string(),
            duplicates: Some(how),
            ..Query::default()
        };
        let named = Duplicates { name: true, size: true, content: false };
        assert_eq!(names(&query(named)), ["0:a.txt", "0:copy/a.txt", "0:other/a.txt"]);
        let same = Duplicates { name: true, size: true, content: true };
        assert_eq!(names(&query(same)), ["0:a.txt", "0:copy/a.txt"]);
        // Alike in their first 64 KiB, one differing after them: the whole is compared.
        let big = vec![7; HEAD as usize + 10];
        let mut other = big.clone();
        other[HEAD as usize + 5] = 8;
        for (path, data) in [("big1.bin", &big), ("sub/big2.bin", &big), ("big3.bin", &other)] {
            fs::write(root.join(path), data).unwrap();
        }
        let content = Duplicates { name: false, size: true, content: true };
        assert_eq!(names(&Query { names: "big*".into(), ..query(content) }), ["0:big1.bin", "0:sub/big2.bin"]);
        // A link is not a copy of its target; a place inside another is not searched twice.
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("big1.bin"), root.join("big4.bin")).unwrap();
        assert_eq!(names(&Query { names: "big*".into(), ..query(content) }), ["0:big1.bin", "0:sub/big2.bin"]);
        let mut found = 0;
        let both = [root.join("sub"), root.clone(), root.join("sub")];
        run(&Query { names: "big2.bin".into(), ..Query::default() }, &both, &AtomicBool::new(false), &mut |event| found += matches!(event, Event::Found(_)) as usize).unwrap();
        assert_eq!(found, 1);
        fs::remove_dir_all(root).unwrap();
    }

    /// A pipe or device is never read: it would not end.
    #[cfg(unix)]
    #[test]
    fn leaves_pipes_unread() {
        let root = tree();
        assert!(std::process::Command::new("mkfifo").arg(root.join("pipe")).status().unwrap().success());
        let query = Query { names: "pipe".into(), places: root.display().to_string(), text: Some(Text { text: "x".into(), not_containing: true, ..Text::default() }), ..Query::default() };
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(names(&query)));
        assert_eq!(wait.recv_timeout(std::time::Duration::from_secs(5)).expect("the pipe was opened"), Vec::<String>::new());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_archives_and_office_files() {
        let _alone = crate::archive::tests::shared();
        let root = tree();
        let pack = |kind: &str, archive: &str, what: &str, dir: &Path| {
            let status = archive::seven_zip(&["a", "-bso0", kind], Some(&root.join(archive)))
                .arg(what)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(status.success());
        };
        pack("-tzip", "pack.zip", "sub", &root);
        // A document's text is in its XML, deflated in a zip.
        let doc = root.join("doc");
        fs::create_dir_all(doc.join("word")).unwrap();
        let xml = "<w:document><w:p><w:r><w:t>Quarterly </w:t></w:r><w:r><w:t>report</w:t></w:r></w:p></w:document>";
        fs::write(doc.join("word/document.xml"), xml).unwrap();
        pack("-tzip", "report.docx", "word", &doc);
        fs::remove_dir_all(&doc).unwrap();
        let query = |names: &str, text: Option<Text>| Query {
            names: names.into(),
            places: root.display().to_string(),
            depth: Some(0),
            archives: true,
            text,
            ..Query::default()
        };
        let stop = AtomicBool::new(false);
        let mut found = Vec::new();
        let hello = Text { text: "hello".into(), ..Text::default() };
        let places = [root.clone()];
        run(&query("*.txt", Some(hello)), &places, &stop, &mut |event| {
            if let Event::Found(hit) = event {
                found.push(hit.shown().strip_prefix(&format!("{}/", root.display())).unwrap().to_owned());
            }
        })
        .unwrap();
        found.sort();
        assert_eq!(found, ["a.txt", "pack.zip/sub/deeper/d.txt"]);
        let office = Text { text: "quarterly report".into(), office: true, ..Text::default() };
        assert_eq!(names(&query("*.docx", Some(office.clone()))), ["report.docx"]);
        assert!(names(&query("*.docx", Some(Text { office: false, ..office.clone() }))).is_empty());
        fs::write(root.join("report.pdf"), crate::viewer::pdf::tests::pdf("Quarterly report 2026")).unwrap();
        assert_eq!(names(&query("*.pdf", Some(office))), ["report.pdf"]);
        fs::remove_dir_all(root).unwrap();
    }

    /// Reads the system's locate database: `cargo test -p sc-core locates -- --ignored`.
    #[test]
    #[ignore]
    fn locates_names() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let query = Query {
            names: "Cargo.toml".into(),
            locate: true,
            depth: Some(1),
            ..Query::default()
        };
        let mut found = Vec::new();
        run(&query, std::slice::from_ref(&repo), &AtomicBool::new(false), &mut |event| {
            if let Event::Found(hit) = event {
                found.push(hit.path.strip_prefix(&repo).unwrap().display().to_string());
            }
        })
        .unwrap();
        found.sort();
        // One level down: crates/sc-core/Cargo.toml is two.
        assert_eq!(found, ["Cargo.toml"]);
    }

    /// Reads C:'s NTFS index, as administrator: `cargo test -p sc-core ntfs -- --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn reads_the_ntfs_index() {
        let root = PathBuf::from(format!(r"C:\sc-ntfs-{}", std::process::id()));
        for path in ["a.txt", "Sub/b.TXT", "Sub/Deeper/c.txt", "Sub/d.md"] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), "x").unwrap();
        }
        let query = |names: &str, depth, locate| Query { names: names.into(), places: root.display().to_string(), depth, locate, ..Query::default() };
        for (names_, depth) in [("*.txt", None), ("*.txt", Some(0)), ("*", None), ("deep", Some(1))] {
            let (indexed, walked) = (names(&query(names_, depth, true)), names(&query(names_, depth, false)));
            assert_eq!(indexed, walked, "{names_} {depth:?}");
            assert!(!walked.is_empty());
        }
        fs::remove_dir_all(&root).unwrap();
        // The whole drive, for the time it takes.
        for (names, locate) in [("no-such-name-at-all", true), ("*.dll", true), ("*.dll", false)] {
            let (start, mut count) = (std::time::Instant::now(), 0);
            let all = Query { names: names.into(), locate, ..Query::default() };
            run(&all, &[PathBuf::from(r"C:\")], &AtomicBool::new(false), &mut |event| count += matches!(event, Event::Found(_)) as usize).unwrap();
            println!("C: {names}, index {locate}: {count} in {:?}", start.elapsed());
        }
    }

    #[test]
    fn masks_are_globs_case_aside() {
        let masks = |list: &[&str]| masks_regex(&list.iter().map(|mask| mask.to_string()).collect::<Vec<_>>()).unwrap();
        let (globs, literal) = (masks(&["*.TXT", "a?c"]), masks(&["file[1].(x)+"]));
        assert!(globs.is_match("Notes.txt") && globs.is_match("abc") && !globs.is_match("abbc") && !globs.is_match("a.txt.bak"));
        assert!(literal.is_match("FILE[1].(x)+") && !literal.is_match("file1.x"), "brackets and dots as typed");
        assert!(masks(&["*"]).is_match("line\nbreak") && masks_regex(&[]).is_none());
    }

    #[test]
    fn reads_office_xml() {
        let xml = "<w:p><w:r><w:t>Hel</w:t></w:r><w:r><w:t>lo &amp; bye</w:t></w:r></w:p><w:p><w:t>Next&#x21;</w:t></w:p>";
        assert_eq!(xml_text(xml), "Hello & bye\nNext!\n");
        assert_eq!(decode_entities("a &unknown; b & c"), "a &unknown; b & c");
        assert_eq!(unix_mode("-rwxr-x---"), Some(0o750));
        assert_eq!(unix_mode("D"), None);
        let mut history = vec!["a".to_owned(), "b".to_owned()];
        Saved::remember(&mut history, " b ");
        assert_eq!(history, ["b", "a"]);
    }
}
