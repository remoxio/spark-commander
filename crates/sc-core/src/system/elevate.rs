//! What the user may not do, done as administrator behind one password prompt for the lot.

use std::io;
use std::path::PathBuf;

pub enum Action {
    /// Each `(source, target)` whole, replacing what is there; `remove` makes it a move.
    Copy { items: Vec<(PathBuf, PathBuf)>, remove: bool },
    /// For good: the administrator has no trash of the user's.
    Delete(Vec<PathBuf>),
    MakeFolder(PathBuf),
    Rename(PathBuf, PathBuf),
    /// Each `(target, link)`.
    Link { kind: crate::ops::links::Kind, items: Vec<(PathBuf, PathBuf)> },
    /// `from`'s bytes into `to`, keeping its owner, permissions and ACL (the editor saving hosts).
    Write { from: PathBuf, to: PathBuf },
    /// Each `(program, link)`, in a folder made when missing, replacing links there: the Terminal's commands.
    #[cfg(unix)]
    Commands(Vec<(PathBuf, PathBuf)>),
}

/// Blocks while the system asks the password; declined, it fails as `Interrupted`.
pub fn run(action: &Action) -> io::Result<()> {
    platform::run(action)
}

#[cfg(windows)]
pub use platform::{hand_volume, open_volume};

#[cfg(unix)]
fn quote(path: &std::path::Path) -> String {
    super::shells::quote(&path.to_string_lossy())
}

/// The shell's lines for `action`, stopping at the first that fails.
#[cfg(unix)]
pub(crate) fn script(action: &Action) -> String {
    let lines: Vec<String> = match action {
        Action::Copy { items, remove } => items
            .iter()
            .map(|(source, target)| {
                let (s, t) = (quote(source), quote(target));
                // A folder's content into the target, which may be there in part.
                let copy = match source.is_dir() {
                    true => format!("mkdir -p {t} && cp -a {s}/. {t}/"),
                    false => format!("cp -a {s} {t}"),
                };
                match remove {
                    true => format!("{copy} && rm -rf {s}"),
                    false => copy,
                }
            })
            .collect(),
        Action::Delete(paths) => vec![format!("rm -rf -- {}", paths.iter().map(|p| quote(p)).collect::<Vec<_>>().join(" "))],
        Action::MakeFolder(path) => vec![format!("mkdir -p -- {}", quote(path))],
        Action::Rename(from, to) => vec![format!("mv -- {} {}", quote(from), quote(to))],
        Action::Link { kind, items } => items
            .iter()
            .map(|(target, link)| match kind {
                crate::ops::links::Kind::Hard => format!("ln -- {} {}", quote(target), quote(link)),
                _ => format!("ln -s -- {} {}", quote(target), quote(link)),
            })
            .collect(),
        Action::Write { from, to } => vec![format!("cat -- {} > {}", quote(from), quote(to))],
        Action::Commands(items) => items
            .iter()
            .flat_map(|(program, link)| {
                let folder = link.parent().unwrap_or(std::path::Path::new("/"));
                [format!("mkdir -p -- {}", quote(folder)), format!("ln -sf -- {} {}", quote(program), quote(link))]
            })
            .collect(),
    };
    format!("set -e\n{}\n", lines.join("\n"))
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::*;
    use std::process::Command;

    pub fn run(action: &Action) -> io::Result<()> {
        let done = Command::new("pkexec").args(["/bin/sh", "-c", &script(action)]).output();
        let done = done.map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => io::Error::new(err.kind(), crate::t!("elevate.pkexec_missing")),
            _ => err,
        })?;
        match done.status.code() {
            Some(0) => Ok(()),
            // pkexec's: the prompt dismissed, or not allowed.
            Some(126) => Err(io::Error::new(io::ErrorKind::Interrupted, crate::t!("elevate.no_password"))),
            Some(127) => Err(io::Error::new(io::ErrorKind::PermissionDenied, crate::t!("elevate.not_authorised"))),
            _ => Err(io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned())),
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::process::Command;

    pub fn run(action: &Action) -> io::Result<()> {
        let shell = script(action).replace('\\', r"\\").replace('"', "\\\"");
        let apple = format!("do shell script \"{shell}\" with administrator privileges");
        let done = Command::new("osascript").args(["-e", &apple]).output()?;
        let why = String::from_utf8_lossy(&done.stderr).trim().to_owned();
        match done.status.success() {
            true => Ok(()),
            // AppleScript's -128: the prompt cancelled.
            false if why.contains("-128") => Err(io::Error::new(io::ErrorKind::Interrupted, crate::t!("elevate.no_password"))),
            false => Err(io::Error::other(why)),
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{HSTRING, PCWSTR};

    fn quote(path: &std::path::Path) -> String {
        format!("\"{}\"", path.display())
    }

    /// cmd's commands for `action`, stopping at the first that fails.
    pub(crate) fn commands(action: &Action) -> String {
        let remove = |path: &std::path::Path| match path.is_dir() {
            true => format!("rmdir /S /Q {}", quote(path)),
            false => format!("del /F /Q {}", quote(path)),
        };
        let lines: Vec<String> = match action {
            Action::Copy { items, remove: moved } => items
                .iter()
                .map(|(source, target)| {
                    let copy = match source.is_dir() {
                        true => format!("xcopy {} {}\\ /E /I /H /Y /K /Q", quote(source), quote(target)),
                        false => format!("copy /Y {} {}", quote(source), quote(target)),
                    };
                    match moved {
                        true => format!("{copy} && {}", remove(source)),
                        false => copy,
                    }
                })
                .collect(),
            Action::Delete(paths) => paths.iter().map(|path| remove(path)).collect(),
            Action::MakeFolder(path) => vec![format!("mkdir {}", quote(path))],
            Action::Rename(from, to) => vec![format!("move /Y {} {}", quote(from), quote(to))],
            Action::Link { kind, items } => items
                .iter()
                .map(|(target, link)| {
                    use crate::ops::links::Kind;
                    let switch = match kind {
                        Kind::Symbolic if target.is_dir() => "/D ",
                        Kind::Symbolic => "",
                        Kind::Hard => "/H ",
                        Kind::Junction => "/J ",
                        // A shortcut is a file the shell writes: not offered.
                        Kind::Shortcut => return "exit /b 1".to_owned(),
                    };
                    format!("mklink {switch}{} {}", quote(link), quote(target))
                })
                .collect(),
            // Truncated and written, not replaced: the file keeps its ACL.
            Action::Write { from, to } => {
                // PowerShell's quoted text ends at ‘ ’ ‚ ‛ as at ': each doubled.
                let single = |path: &std::path::Path| path.display().to_string().chars().flat_map(|c| std::iter::repeat_n(c, if "'‘’‚‛".contains(c) { 2 } else { 1 })).collect::<String>();
                let bytes = format!("[IO.File]::WriteAllBytes('{}', [IO.File]::ReadAllBytes('{}'))", single(to), single(from));
                vec![format!("powershell -NoProfile -NonInteractive -Command \"{bytes}\"")]
            }
        };
        lines.join(" && ")
    }

    /// Every path `action` names.
    fn paths(action: &Action) -> Vec<&std::path::Path> {
        match action {
            Action::Copy { items, .. } | Action::Link { items, .. } => items.iter().flat_map(|(a, b)| [a.as_path(), b.as_path()]).collect(),
            Action::Delete(paths) => paths.iter().map(|path| path.as_path()).collect(),
            Action::MakeFolder(path) => vec![path],
            Action::Rename(from, to) | Action::Write { from, to } => vec![from, to],
        }
    }

    pub fn run(action: &Action) -> io::Result<()> {
        // shortcut: % in paths refused (cmd expands it even quoted); a helper of ours if they matter.
        if let Some(path) = paths(action).into_iter().find(|path| path.as_os_str().to_string_lossy().contains('%')) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t!("elevate.percent_name", path = path.display())));
        }
        // No AutoRun commands, no !NAME! read.
        match elevated(&HSTRING::from("cmd.exe"), &format!("/D /V:OFF /c {}", commands(action)))? {
            0 => Ok(()),
            code => Err(io::Error::other(crate::t!("elevate.failed", code = code))),
        }
    }

    /// `file` run as administrator, hidden; its exit code.
    fn elevated(file: &HSTRING, parameters: &str) -> io::Result<u32> {
        let (verb, parameters) = (HSTRING::from("runas"), HSTRING::from(parameters));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY: the strings outlive the call; the process handle is closed below.
        unsafe {
            if let Err(err) = ShellExecuteExW(&mut info) {
                return Err(match err.code() == ERROR_CANCELLED.to_hresult() {
                    true => io::Error::new(io::ErrorKind::Interrupted, crate::t!("elevate.no_consent")),
                    false => io::Error::other(err.to_string()),
                });
            }
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1;
            let got = GetExitCodeProcess(info.hProcess, &mut code);
            let _ = CloseHandle(info.hProcess);
            got.map_err(|err| io::Error::other(err.to_string()))?;
            Ok(code)
        }
    }

    const HAND_VOLUME: &str = "--hand-volume";

    /// `drive` (as `C:`) opened for reading as administrator, by this program run so, and handed over: one prompt a drive while it runs.
    pub fn open_volume(drive: &str) -> io::Result<std::fs::File> {
        use std::os::windows::io::FromRawHandle;
        static OPENED: std::sync::Mutex<Vec<(String, std::fs::File)>> = std::sync::Mutex::new(Vec::new());
        let mut opened = OPENED.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((_, volume)) = opened.iter().find(|(name, _)| name == drive) {
            return volume.try_clone();
        }
        let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
        let code = elevated(&exe, &format!("{HAND_VOLUME} {drive} {}", std::process::id()))?;
        // A handle's value: a multiple of 4, never an NTSTATUS's high bit as a crash's.
        if code == 0 || code % 4 != 0 || code >= 0x8000_0000 {
            return Err(io::Error::other(crate::t!("elevate.failed", code = code)));
        }
        // SAFETY: the helper duplicated the handle into this process, ours alone from now.
        let volume = unsafe { std::fs::File::from_raw_handle(code as usize as _) };
        opened.push((drive.to_owned(), volume.try_clone()?));
        Ok(volume)
    }

    /// The helper's side of `open_volume`, when run so: exits with the handle, as the program asking's, or 1.
    pub fn hand_volume() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [flag, drive, pid] = args.as_slice() else { return };
        if flag != HAND_VOLUME {
            return;
        }
        std::process::exit(handed(drive, pid).unwrap_or(1) as i32);
    }

    fn handed(drive: &str, pid: &str) -> Option<u32> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
        use windows::Win32::System::Threading::{
            GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        };
        let [letter, b':'] = drive.as_bytes() else { return None };
        if !letter.is_ascii_alphabetic() {
            return None;
        }
        let volume = std::fs::File::open(format!(r"\\.\{drive}")).ok()?;
        // SAFETY: the handles are checked and closed; the name's buffer has its size.
        unsafe {
            let target = OpenProcess(PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid.parse().ok()?).ok()?;
            // Only to this program: the drive's every byte is in the handle.
            let mut name = [0u16; 32768];
            let mut len = name.len() as u32;
            let same = QueryFullProcessImageNameW(target, PROCESS_NAME_WIN32, windows::core::PWSTR(name.as_mut_ptr()), &mut len).is_ok()
                && std::env::current_exe().ok()? == std::path::PathBuf::from(String::from_utf16_lossy(&name[..len as usize]));
            let mut handed = HANDLE::default();
            let done = same
                && DuplicateHandle(GetCurrentProcess(), HANDLE(volume.as_raw_handle()), target, &mut handed, 0, false, DUPLICATE_SAME_ACCESS).is_ok();
            let _ = CloseHandle(target);
            done.then_some(handed.0 as usize as u32)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    /// The scripts run here unprivileged: what they do, not who may.
    fn run_here(action: &Action) {
        let ran = Command::new("/bin/sh").args(["-c", &script(action)]).status().unwrap();
        assert!(ran.success());
    }

    #[test]
    fn copies_moves_deletes_and_renames() {
        let dir = std::env::temp_dir().join(format!("sc-elevate-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src/sub")).unwrap();
        fs::create_dir_all(dir.join("dst/folder")).unwrap();
        fs::write(dir.join("src/sub/it's.txt"), "q").unwrap();
        fs::write(dir.join("src/one.txt"), "1").unwrap();
        // A folder copied in part already: its content goes into it, not inside.
        fs::write(dir.join("dst/folder/old.txt"), "old").unwrap();
        run_here(&Action::Copy { items: vec![(dir.join("src/sub"), dir.join("dst/folder"))], remove: false });
        assert_eq!(fs::read_to_string(dir.join("dst/folder/it's.txt")).unwrap(), "q");
        assert!(dir.join("dst/folder/old.txt").exists() && !dir.join("dst/folder/sub").exists());
        run_here(&Action::Copy { items: vec![(dir.join("src/one.txt"), dir.join("dst/one.txt"))], remove: true });
        assert!(dir.join("dst/one.txt").exists() && !dir.join("src/one.txt").exists(), "moved");
        run_here(&Action::MakeFolder(dir.join("dst/new folder/deep")));
        run_here(&Action::Rename(dir.join("dst/one.txt"), dir.join("dst/two.txt")));
        assert!(dir.join("dst/new folder/deep").is_dir() && dir.join("dst/two.txt").exists());
        run_here(&Action::Delete(vec![dir.join("dst/new folder"), dir.join("dst/two.txt")]));
        assert!(!dir.join("dst/new folder").exists() && !dir.join("dst/two.txt").exists());
        let kind = crate::ops::links::Kind::Symbolic;
        run_here(&Action::Link { kind, items: vec![(dir.join("dst/folder"), dir.join("it's a link"))] });
        assert!(dir.join("it's a link/it's.txt").exists() && dir.join("it's a link").is_symlink());
        let kind = crate::ops::links::Kind::Hard;
        run_here(&Action::Link { kind, items: vec![(dir.join("dst/folder/old.txt"), dir.join("hard.txt"))] });
        assert_eq!(fs::read_to_string(dir.join("hard.txt")).unwrap(), "old");
        // Written into, keeping its permissions.
        use std::os::unix::fs::PermissionsExt;
        fs::write(dir.join("hosts"), "old hosts").unwrap();
        fs::set_permissions(dir.join("hosts"), fs::Permissions::from_mode(0o640)).unwrap();
        fs::write(dir.join("staged"), "new hosts").unwrap();
        run_here(&Action::Write { from: dir.join("staged"), to: dir.join("hosts") });
        assert_eq!(fs::read_to_string(dir.join("hosts")).unwrap(), "new hosts");
        assert_eq!(fs::metadata(dir.join("hosts")).unwrap().permissions().mode() & 0o777, 0o640);
        // Linked in a folder made for them, again over the links there.
        let commands = Action::Commands(vec![(dir.join("hosts"), dir.join("bin/scmd")), (dir.join("hosts"), dir.join("bin/scview"))]);
        run_here(&commands);
        run_here(&commands);
        assert_eq!(fs::read_to_string(dir.join("bin/scview")).unwrap(), "new hosts");
        fs::remove_dir_all(&dir).unwrap();
    }
}
