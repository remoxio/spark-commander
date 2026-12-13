//! Which other programs have files open in what is being deleted, and ending them.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub pid: u32,
    /// Its program's file name.
    pub name: String,
    /// The first of what it holds, and how many in all.
    pub path: PathBuf,
    pub count: usize,
}

/// Whether other programs may be why a delete failed: Windows refuses what is open; elsewhere only busy mounts and folders refilled.
pub fn may_be_held(kind: io::ErrorKind) -> bool {
    match cfg!(windows) {
        true => !matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::Interrupted),
        false => matches!(kind, io::ErrorKind::ResourceBusy | io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::ExecutableFileBusy),
    }
}

/// Programs other than this one with `paths` or anything in them open, as their folder, or running from there.
pub fn find(paths: &[PathBuf]) -> Vec<Holder> {
    // Linux and macOS name what is open by its real path; Windows as it is written.
    let real = |path: &PathBuf| if cfg!(windows) { path.clone() } else { path.canonicalize().unwrap_or_else(|_| path.clone()) };
    let roots: Vec<PathBuf> = paths.iter().map(real).collect();
    let held: BTreeSet<(u32, PathBuf)> = platform::held(&roots).into_iter().filter(|(pid, _)| *pid != std::process::id()).collect();
    let mut holders: Vec<Holder> = Vec::new();
    for (pid, path) in held {
        match holders.last_mut() {
            Some(last) if last.pid == pid => last.count += 1,
            _ => holders.push(Holder { pid, name: platform::name(pid).unwrap_or_default(), path, count: 1 }),
        }
    }
    holders
}

/// Asks each to close, or ends it at once when `forced` (as it ignored that before); then waits a while for them to go.
pub fn end(holders: &[Holder], forced: &[u32]) -> Vec<(Holder, io::Error)> {
    let running = |holder: &Holder| platform::name(holder.pid).as_deref() == Some(holder.name.as_str());
    let (mut asked, mut failed) = (Vec::new(), Vec::new());
    // Its number may be another program's by now.
    for holder in holders.iter().filter(|holder| running(holder)) {
        match platform::end(holder.pid, forced.contains(&holder.pid)) {
            Ok(()) => asked.push(holder),
            Err(err) => failed.push((holder.clone(), err)),
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while asked.iter().any(|holder| running(holder)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    failed
}

/// `path` is `root` or inside it; Windows' names in any case.
fn within(path: &Path, root: &Path) -> bool {
    if cfg!(windows) {
        let (path, root) = (path.to_string_lossy().to_lowercase(), root.to_string_lossy().to_lowercase());
        let root = root.trim_end_matches('\\');
        return path == root || path.strip_prefix(root).is_some_and(|rest| rest.starts_with('\\'));
    }
    path.starts_with(root)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::within;
    use std::fs;
    use std::io;
    use std::path::PathBuf;

    /// Every process's folder, program, open files and mapped libraries, as far as /proc shows them (only one's own user's).
    pub fn held(roots: &[PathBuf]) -> Vec<(u32, PathBuf)> {
        let mut held = Vec::new();
        let Ok(processes) = fs::read_dir("/proc") else {
            return held;
        };
        for process in processes.flatten() {
            let Some(pid) = process.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            let dir = process.path();
            let mut seen = |path: PathBuf| {
                if roots.iter().any(|root| within(&path, root)) {
                    held.push((pid, path));
                }
            };
            ["cwd", "exe"].iter().filter_map(|link| fs::read_link(dir.join(link)).ok()).for_each(&mut seen);
            if let Ok(fds) = fs::read_dir(dir.join("fd")) {
                fds.flatten().filter_map(|fd| fs::read_link(fd.path()).ok()).for_each(&mut seen);
            }
            if let Ok(maps) = fs::read_to_string(dir.join("maps")) {
                maps.lines().filter_map(|line| line.find('/').map(|at| PathBuf::from(&line[at..]))).for_each(&mut seen);
            }
        }
        held
    }

    /// Its program's file name; none once it is gone (a zombie is).
    pub fn name(pid: u32) -> Option<String> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        if stat.rsplit_once(')').is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')) {
            return None;
        }
        let exe = fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|exe| exe.file_name().map(|name| name.to_string_lossy().into_owned()));
        exe.or_else(|| Some(fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim().to_owned()))
    }

    pub fn end(pid: u32, forced: bool) -> io::Result<()> {
        super::signal(pid, forced)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::within;
    use std::ffi::OsStr;
    use std::io;
    use std::mem::size_of;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    // sys/proc_info.h, which libc leaves out.
    const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;

    #[repr(C)]
    struct FileInfo {
        open_flags: u32,
        status: u32,
        offset: i64,
        kind: i32,
        guard_flags: u32,
    }

    #[repr(C)]
    struct FdPath {
        info: FileInfo,
        path: libc::vnode_info_path,
    }

    fn text(path: &[[libc::c_char; 32]; 32]) -> PathBuf {
        // SAFETY: 1,024 plain bytes.
        let bytes = unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), 32 * 32) };
        let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
        PathBuf::from(OsStr::from_bytes(&bytes[..end]))
    }

    /// Every process's folder, program and open files, as far as the system lets one see them (only one's own user's).
    pub fn held(roots: &[PathBuf]) -> Vec<(u32, PathBuf)> {
        let mut held = Vec::new();
        // SAFETY: a count asked, then that many (and room to spare) filled.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize;
        let mut pids = vec![0 as libc::pid_t; count + 64];
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<libc::pid_t>()) as libc::c_int) };
        pids.truncate(filled.max(0) as usize);
        for pid in pids.into_iter().filter(|&pid| pid > 0) {
            let mut seen = |path: PathBuf| {
                if roots.iter().any(|root| within(&path, root)) {
                    held.push((pid as u32, path));
                }
            };
            // SAFETY: each call fills the struct whose size it is given, returning the bytes written.
            let mut folders: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
            let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
            if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut folders).cast(), size) } == size {
                seen(text(&folders.pvi_cdir.vip_path));
            }
            if let Some(program) = program(pid) {
                seen(program);
            }
            let bytes = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
            if bytes <= 0 {
                continue;
            }
            let mut fds: Vec<libc::proc_fdinfo> = (0..bytes as usize / size_of::<libc::proc_fdinfo>() + 16).map(|_| unsafe { std::mem::zeroed() }).collect();
            let bytes = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), (fds.len() * size_of::<libc::proc_fdinfo>()) as libc::c_int) };
            fds.truncate(bytes.max(0) as usize / size_of::<libc::proc_fdinfo>());
            for fd in fds.iter().filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32) {
                let mut open: FdPath = unsafe { std::mem::zeroed() };
                let size = size_of::<FdPath>() as libc::c_int;
                if unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, (&raw mut open).cast(), size) } == size {
                    seen(text(&open.path.vip_path));
                }
            }
        }
        held
    }

    fn program(pid: libc::pid_t) -> Option<PathBuf> {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is the size given.
        let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        (length > 0).then(|| PathBuf::from(OsStr::from_bytes(&path[..length as usize])))
    }

    pub fn name(pid: u32) -> Option<String> {
        Some(program(pid as libc::pid_t)?.file_name()?.to_string_lossy().into_owned())
    }

    pub fn end(pid: u32, forced: bool) -> io::Result<()> {
        super::signal(pid, forced)
    }
}

/// TERM asks; KILL ends it.
#[cfg(unix)]
fn signal(pid: u32, forced: bool) -> io::Result<()> {
    let signal = if forced { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: a signal to a process number.
    match unsafe { libc::kill(pid as libc::pid_t, signal) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(windows)]
mod platform {
    use super::within;
    use std::ffi::OsString;
    use std::fs::{self, OpenOptions};
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use windows::Wdk::Storage::FileSystem::{FileProcessIdsUsingFileInformation, NtQueryInformationFile};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GW_OWNER, GetClassNameW, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
    use windows::core::BOOL;

    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const SHARE_ALL: u32 = 0x7;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// Enough to ask about, for a folder of many.
    const MOST: usize = 50_000;

    /// Each file and folder asked which processes have it open (the system answers for all, administrators' too); then programs run from there.
    pub fn held(roots: &[PathBuf]) -> Vec<(u32, PathBuf)> {
        let mut held = Vec::new();
        let mut left = MOST;
        for root in roots {
            walk(root, &mut held, &mut left);
        }
        for pid in processes() {
            if let Some(program) = program(pid).filter(|program| roots.iter().any(|root| within(program, root))) {
                held.push((pid, program));
            }
        }
        held
    }

    fn walk(path: &Path, held: &mut Vec<(u32, PathBuf)>, left: &mut usize) {
        if *left == 0 {
            return;
        }
        *left -= 1;
        held.extend(users(path).into_iter().map(|pid| (pid, path.to_owned())));
        let Ok(meta) = fs::symlink_metadata(path) else {
            return;
        };
        if meta.is_dir() && !meta.is_symlink() {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                walk(&entry.path(), held, left);
            }
        }
    }

    /// The processes with `path` open: asking needs no more than its attributes, whatever they shared.
    fn users(path: &Path) -> Vec<u32> {
        let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
        let Ok(file) = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).custom_flags(flags).open(path) else {
            return Vec::new();
        };
        // FILE_PROCESS_IDS_USING_FILE_INFORMATION: a count, then process numbers.
        let mut list = vec![0usize; 1024];
        let mut status = IO_STATUS_BLOCK::default();
        let size = (list.len() * size_of::<usize>()) as u32;
        // SAFETY: the buffer is the size given, aligned for the list.
        let asked = unsafe { NtQueryInformationFile(HANDLE(file.as_raw_handle()), &mut status, list.as_mut_ptr().cast(), size, FileProcessIdsUsingFileInformation) };
        if asked.is_err() {
            return Vec::new();
        }
        let count = (list[0] as u32 as usize).min(list.len() - 1);
        list[1..=count].iter().map(|&pid| pid as u32).collect()
    }

    fn processes() -> Vec<u32> {
        use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
        let mut pids = Vec::new();
        // SAFETY: a snapshot walked with an entry of the size it says, then closed.
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return pids;
            };
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                pids.push(entry.th32ProcessID);
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        pids
    }

    fn program(pid: u32) -> Option<PathBuf> {
        // SAFETY: the handle is closed; the buffer is the size given.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut path = [0u16; 32_768];
            let mut length = path.len() as u32;
            let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut length);
            let _ = CloseHandle(process);
            named.ok()?;
            Some(PathBuf::from(OsString::from_wide(&path[..length as usize])))
        }
    }

    pub fn name(pid: u32) -> Option<String> {
        // SAFETY: the handle is closed.
        let running = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut code = 0u32;
            let asked = GetExitCodeProcess(process, &mut code);
            let _ = CloseHandle(process);
            asked.is_ok() && code == 259 // STILL_ACTIVE
        };
        running.then(|| Some(program(pid)?.file_name()?.to_string_lossy().into_owned())).flatten()
    }

    /// Its windows asked to close, as their close button does (not the taskbar's or the desktop's: those would offer to shut down); none, ended.
    pub fn end(pid: u32, forced: bool) -> io::Result<()> {
        if !forced && close_windows(pid) > 0 {
            return Ok(());
        }
        // SAFETY: the handle is closed.
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(io::Error::from)?;
            let ended = TerminateProcess(process, 1);
            let _ = CloseHandle(process);
            ended.map_err(io::Error::from)
        }
    }

    fn close_windows(pid: u32) -> usize {
        struct Closing {
            pid: u32,
            closed: usize,
        }
        unsafe extern "system" fn each(window: HWND, closing: LPARAM) -> BOOL {
            // SAFETY: the pointer is the Closing below, alive while EnumWindows runs.
            let closing = unsafe { &mut *(closing.0 as *mut Closing) };
            let mut owner = 0u32;
            unsafe { GetWindowThreadProcessId(window, Some(&raw mut owner)) };
            let mut class = [0u16; 64];
            let length = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
            let class = String::from_utf16_lossy(&class[..length]);
            let shell = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Progman", "WorkerW"].contains(&class.as_str());
            let own = unsafe { GetWindow(window, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid());
            if owner == closing.pid && !shell && !own && unsafe { IsWindowVisible(window) }.as_bool() && unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok() {
                closing.closed += 1;
            }
            true.into()
        }
        let mut closing = Closing { pid, closed: 0 };
        // SAFETY: `each` gets the pointer back, while `closing` lives.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut closing as isize)) };
        closing.closed
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use std::io;
    use std::path::PathBuf;

    pub fn held(_: &[PathBuf]) -> Vec<(u32, PathBuf)> {
        Vec::new()
    }

    pub fn name(_: u32) -> Option<String> {
        None
    }

    pub fn end(pid: u32, forced: bool) -> io::Result<()> {
        super::signal(pid, forced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_inside_from_beside() {
        let root = if cfg!(windows) { Path::new(r"C:\Data\Old") } else { Path::new("/data/old") };
        let (inside, beside) = if cfg!(windows) { (r"c:\data\OLD\a.txt", r"C:\Data\Older\a.txt") } else { ("/data/old/a.txt", "/data/older/a.txt") };
        assert!(within(root, root));
        assert!(within(Path::new(inside), root));
        assert!(!within(Path::new(beside), root));
    }

    #[cfg(windows)]
    #[test]
    fn finds_and_ends_what_keeps_a_folder() {
        let root = std::env::temp_dir().join(format!("sc-in-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // One program run from there, one with a file open there and its folder there, one with only its folder there.
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::copy(r"C:\Windows\System32\PING.EXE", root.join("waits.exe")).unwrap();
        let mut run = std::process::Command::new(root.join("waits.exe")).args(["-n", "60", "127.0.0.1"]).current_dir(std::env::temp_dir()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut open = std::process::Command::new("cmd").args(["/c", "ping -n 60 127.0.0.1 > held.txt"]).current_dir(&root).spawn().unwrap();
        let mut inside = std::process::Command::new("cmd").args(["/c", "ping -n 60 127.0.0.1 > nul"]).current_dir(root.join("sub")).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        let refused = std::fs::remove_dir_all(&root).unwrap_err();
        assert!(may_be_held(refused.kind()), "{refused}");
        let found = find(std::slice::from_ref(&root));
        let names: Vec<&str> = found.iter().map(|holder| holder.name.as_str()).collect();
        assert!(found.iter().any(|holder| holder.pid == run.id() && holder.name == "waits.exe"), "{found:?}");
        assert!(found.iter().any(|holder| holder.pid == open.id()), "{found:?}");
        assert!(found.iter().any(|holder| holder.pid == inside.id() && holder.path == root.join("sub")), "{found:?}");
        assert!(names.iter().any(|name| name.eq_ignore_ascii_case("ping.exe")), "{found:?}");
        // Only its own: a virus scanner may be looking too.
        let own: Vec<Holder> = found.into_iter().filter(|holder| ["waits.exe", "ping.exe", "cmd.exe"].contains(&holder.name.to_lowercase().as_str())).collect();
        assert!(end(&own, &[]).is_empty());
        let _ = (run.wait(), open.wait(), inside.wait());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn finds_and_ends_a_program_in_a_folder() {
        let root = std::env::temp_dir().join(format!("sc-in-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // A program whose folder it is, with a file open there.
        let mut child = std::process::Command::new("sh").arg("-c").arg("exec 3>held.txt; exec sleep 30").current_dir(&root).spawn().unwrap();
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut found = find(std::slice::from_ref(&root));
        while !found.iter().any(|holder| holder.pid == pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            found = find(std::slice::from_ref(&root));
        }
        let holder = found.into_iter().find(|holder| holder.pid == pid).expect("the shell holds the folder");
        assert_eq!(holder.name, "sleep");
        assert!(holder.count >= 2, "its folder and its file: {holder:?}");
        assert!(find(&[root.join("elsewhere")]).iter().all(|holder| holder.pid != pid));
        assert!(end(std::slice::from_ref(&holder), &[]).is_empty());
        let _ = child.wait();
        assert!(platform::name(pid).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
