//! Full view's Git column: what `git status` says of a folder's files, asked once a listing.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Stdio};

/// A file's state in its repository; a folder's is the strongest of what is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    Ignored,
    New,
    Added,
    Modified,
    Conflict,
}

impl Mark {
    pub fn text(self) -> String {
        match self {
            Mark::Ignored => crate::t!("panel.git.ignored"),
            Mark::New => crate::t!("panel.git.new"),
            Mark::Added => crate::t!("panel.git.added"),
            Mark::Modified => crate::t!("panel.git.modified"),
            Mark::Conflict => crate::t!("panel.git.conflict"),
        }
    }
}

/// A folder's entries' marks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    each: HashMap<OsString, Mark>,
    /// The folder is new or ignored as a whole: all in it is.
    all: Option<Mark>,
}

impl Marks {
    pub fn get(&self, name: &OsStr) -> Option<Mark> {
        self.each.get(name).copied().or(self.all)
    }
}

/// The changed, new or ignored entries of `folder`; none outside a work tree, or without `git`.
pub fn status(folder: &Path) -> Option<Marks> {
    let prefix = git(folder, &["rev-parse", "--show-prefix"])?;
    let prefix = String::from_utf8(prefix).ok()?;
    let out = git(folder, &["status", "--porcelain=v1", "-z", "--no-renames", "--ignored=matching", "--untracked-files=normal", "--", "."])?;
    Some(parse(&out, prefix.trim_end_matches(['\r', '\n'])))
}

/// Its output, if it ran well.
fn git(folder: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new("git");
    // Only read: no lock on the index the user's own git may want.
    command.arg("-C").arg(folder).args(args).env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let out = command.output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// `git status --porcelain -z`'s records, by the name under `prefix` (the folder from the top, `a/b/`) they fall in.
fn parse(out: &[u8], prefix: &str) -> Marks {
    let mut marks = Marks::default();
    let mut records = out.split(|&byte| byte == 0);
    while let Some(record) = records.next() {
        let [x, y, b' ', path @ ..] = record else { continue };
        // A rename's or a copy's old path follows.
        if matches!(x, b'R' | b'C') {
            records.next();
        }
        let mark = match (x, y) {
            (b'?', b'?') => Mark::New,
            (b'!', b'!') => Mark::Ignored,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Mark::Conflict,
            (b'A', _) => Mark::Added,
            _ => Mark::Modified,
        };
        // The folder itself, new or ignored.
        if path == prefix.as_bytes() {
            marks.all = Some(mark);
            continue;
        }
        let Some(rest) = path.strip_prefix(prefix.as_bytes()) else { continue };
        // A new or ignored folder as a whole ends in a slash.
        let rest = rest.strip_suffix(b"/").unwrap_or(rest);
        let mut parts = rest.splitn(2, |&byte| byte == b'/');
        let Some(name) = parts.next().filter(|name| !name.is_empty()) else { continue };
        // What is ignored in a folder leaves the folder as it is.
        if parts.next().is_some() && mark == Mark::Ignored {
            continue;
        }
        let slot = marks.each.entry(os_string(name)).or_insert(mark);
        *slot = (*slot).max(mark);
    }
    marks
}

fn os_string(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(bytes.to_vec());
    // Git writes UTF-8 there.
    #[cfg(not(unix))]
    return String::from_utf8_lossy(bytes).into_owned().into();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_files_and_the_folders_they_are_in() {
        let out = b"?? src/new.rs\0 M src/lib.rs\0A  src/sub/added.rs\0!! src/target/\0!! src/sub/x.log\0UU src/both.rs\0?? other/top.rs\0 M src/sub/deep/m.rs\0";
        let marks = parse(out, "src/");
        let mark = |name: &str| marks.get(OsStr::new(name));
        assert_eq!(mark("new.rs"), Some(Mark::New));
        assert_eq!(mark("lib.rs"), Some(Mark::Modified));
        assert_eq!(mark("target"), Some(Mark::Ignored));
        assert_eq!(mark("both.rs"), Some(Mark::Conflict));
        // Added and modified inside, an ignored file left out.
        assert_eq!(mark("sub"), Some(Mark::Modified));
        assert_eq!(mark("top.rs"), None);
        assert_eq!(marks.each.len(), 5);
        // At the top, "src" stands for all in it.
        assert_eq!(parse(out, "").get(OsStr::new("src")), Some(Mark::Conflict));
        // In an ignored folder, all is.
        assert_eq!(parse(out, "src/target/").get(OsStr::new("anything")), Some(Mark::Ignored));
    }

    #[test]
    fn reads_a_real_repository() {
        if git(Path::new("."), &["--version"]).is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sc-git-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        assert_eq!(status(&dir), None, "not a repository");
        git(&dir, &["init", "-q"]).unwrap();
        std::fs::write(dir.join("sub").join("a.txt"), "a").unwrap();
        std::fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(dir.join("x.log"), "").unwrap();
        let marks = status(&dir).unwrap();
        assert_eq!(marks.get(OsStr::new("sub")), Some(Mark::New));
        assert_eq!(marks.get(OsStr::new("x.log")), Some(Mark::Ignored));
        assert_eq!(marks.get(OsStr::new(".gitignore")), Some(Mark::New));
        assert_eq!(status(&dir.join("sub")).unwrap().get(OsStr::new("a.txt")), Some(Mark::New));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
