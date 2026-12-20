//! scmd, scview and scedit in any terminal: whether they run there, and putting them there
//! (links in ~/.local/bin on Linux, in /usr/local/bin on macOS; the app's folder on the user's PATH on Windows).

use std::io;
use std::path::{Path, PathBuf};

pub const COMMANDS: [&str; 3] = ["scmd", "scview", "scedit"];

/// The app's scmd, beside it; none in a build without one.
pub fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Unix: the app's own, not a link's (/usr/bin/sparkcommander); Windows would add \\?\.
    #[cfg(unix)]
    let exe = exe.canonicalize().ok()?;
    Some(exe.with_file_name(format!("scmd{}", std::env::consts::EXE_SUFFIX))).filter(|scmd| scmd.is_file())
}

/// A terminal's `scmd` is the app's own.
pub fn ready(scmd: &Path) -> bool {
    // The Store package's aliases put the commands on the PATH.
    if super::packaged() {
        return true;
    }
    #[cfg(windows)]
    if scmd.parent().is_some_and(|dir| with_dir(&read().unwrap_or_default(), &dir.to_string_lossy(), true).is_none()) {
        return true;
    }
    let found = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|dir| dir.join(scmd.file_name().unwrap_or_default())).find(|path| path.is_file())
    });
    found.and_then(|path| path.canonicalize().ok()).is_some_and(|found| found == scmd)
}

/// Puts the commands on the PATH; macOS asks the password (declined: `Interrupted`).
pub fn add(scmd: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return set(scmd.parent().unwrap_or(scmd), true).map_err(io::Error::other);
    #[cfg(target_os = "macos")]
    {
        // Links into the disk image or a translocated copy would break once it is gone.
        let text = scmd.to_string_lossy();
        if text.starts_with("/Volumes/") || text.contains("/AppTranslocation/") {
            return Err(io::Error::other(crate::t!("terminal.move_first")));
        }
        let links = COMMANDS.iter().map(|name| (scmd.to_path_buf(), Path::new("/usr/local/bin").join(name))).collect();
        return super::elevate::run(&super::elevate::Action::Commands(links));
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let bin = dirs::home_dir().ok_or_else(|| io::Error::other("no home folder"))?.join(".local/bin");
        std::fs::create_dir_all(&bin)?;
        for name in COMMANDS {
            let link = bin.join(name);
            if link.is_symlink() {
                std::fs::remove_file(&link)?;
            }
            std::os::unix::fs::symlink(scmd, link)?;
        }
        Ok(())
    }
}

/// `path` (`;`-separated) with `dir` on it or off it; `None` when it already is so.
#[cfg(any(windows, test))]
pub fn with_dir(path: &str, dir: &str, on: bool) -> Option<String> {
    let same = |entry: &str| entry.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\'));
    if path.split(';').any(same) == on {
        return None;
    }
    let mut entries: Vec<&str> = path.split(';').filter(|entry| !entry.is_empty() && !same(entry)).collect();
    if on {
        entries.push(dir);
    }
    Some(entries.join(";"))
}

/// The user's own PATH, as stored; none set: empty.
#[cfg(windows)]
fn read() -> windows::core::Result<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size = 0u32;
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), flags, None, None, Some(&raw mut size)) }.is_err() {
        return Ok(String::new());
    }
    let mut wide = vec![0u16; size as usize / 2];
    unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), flags, None, Some(wide.as_mut_ptr().cast()), Some(&raw mut size)) }.ok()?;
    Ok(String::from_utf16_lossy(&wide[..size as usize / 2]).trim_end_matches('\0').to_owned())
}

/// Puts `dir` on the user's PATH or takes it off, telling running programs (Explorer) so.
#[cfg(windows)]
pub fn set(dir: &Path, on: bool) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_EXPAND_SZ, RegSetKeyValueW};
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
    use windows::core::w;
    let Some(path) = with_dir(&read()?, &dir.to_string_lossy(), on) else { return Ok(()) };
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), REG_EXPAND_SZ.0, Some(wide.as_ptr().cast()), (wide.len() * 2) as u32) }.ok()?;
    let environment = w!("Environment");
    unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(environment.as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, None) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::with_dir;

    #[test]
    fn puts_the_folder_on_and_off_once() {
        let dir = r"C:\Users\a\AppData\Local\Remoxio.SparkCommander\current";
        assert_eq!(with_dir("", dir, true).as_deref(), Some(dir));
        assert_eq!(with_dir(r"C:\bin;", dir, true), Some(format!(r"C:\bin;{dir}")));
        assert_eq!(with_dir(&format!(r"C:\bin;{}\", dir.to_uppercase()), dir, true), None);
        assert_eq!(with_dir(&format!(r"C:\bin;{dir};D:\x"), dir, false).as_deref(), Some(r"C:\bin;D:\x"));
        assert_eq!(with_dir(r"C:\bin", dir, false), None);
    }
}
