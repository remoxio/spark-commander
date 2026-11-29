//! One app per user: a second start hands what it was asked to show to the
//! first, whose window shows it, and ends. Another build (another executable)
//! runs beside it, so a build being tried does not go to the installed one.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What another program asks the app to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    /// A folder, opened.
    Folder(PathBuf),
    /// A file or folder, the cursor on it in its folder.
    Item(PathBuf),
    /// A file or folder's properties.
    Properties(PathBuf),
}

impl Show {
    /// A command line's path or file:// URI: a folder opens, a file shows in its folder.
    pub fn from_argument(arg: &OsStr) -> Option<Show> {
        let path = match arg.to_str().filter(|text| text.starts_with("file://")) {
            Some(uri) => from_uri(uri)?,
            None => std::path::absolute(arg).ok()?,
        };
        match path.is_dir() {
            true => Some(Show::Folder(path)),
            false => path.exists().then_some(Show::Item(path)),
        }
    }

    fn parts(&self) -> (u8, &Path) {
        match self {
            Show::Folder(path) => (b'F', path),
            Show::Item(path) => (b'I', path),
            Show::Properties(path) => (b'P', path),
        }
    }
}

/// A file:// URI's path.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    url::Url::parse(uri).ok()?.to_file_path().ok()
}

/// `shown` handed to this user's app if one runs (false: this one ends); else
/// what later starts hand over goes to `take`, called on a thread of its own.
pub fn single(shown: &[Show], take: impl Fn(Vec<Show>) + Send + 'static) -> bool {
    let exe = std::env::current_exe().map(|exe| to_bytes(&exe)).unwrap_or_default();
    match hand_over(&message(&exe, shown)) {
        Some(taken) => !taken,
        None => {
            listen(exe, Box::new(take));
            true
        }
    }
}

/// The executable, then each item, its kind's letter before its path; NULs between, two at the end.
fn message(exe: &[u8], shown: &[Show]) -> Vec<u8> {
    let mut out = exe.to_vec();
    out.push(0);
    for show in shown {
        let (kind, path) = show.parts();
        out.push(kind);
        out.extend(to_bytes(path));
        out.push(0);
    }
    out.push(0);
    out
}

/// What a message hands over, if it comes from this executable.
fn read_message(message: &[u8], exe: &[u8]) -> Option<Vec<Show>> {
    let mut fields = message.split(|&byte| byte == 0);
    if fields.next()? != exe {
        return None;
    }
    let shown = fields.take_while(|field| !field.is_empty()).filter_map(|field| {
        let path = from_bytes(&field[1..]);
        Some(match field[0] {
            b'F' => Show::Folder(path),
            b'I' => Show::Item(path),
            b'P' => Show::Properties(path),
            _ => return None,
        })
    });
    Some(shown.collect())
}

/// One start's message read and answered: 1 taken, 0 another build's.
fn serve(mut stream: impl Read + Write, exe: &[u8], take: &dyn Fn(Vec<Show>)) {
    let (mut message, mut chunk) = (Vec::new(), [0u8; 4096]);
    while !message.ends_with(&[0, 0]) && message.len() < 1 << 20 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => message.extend_from_slice(&chunk[..read]),
        }
    }
    let shown = read_message(&message, exe);
    let _ = stream.write_all(if shown.is_some() { b"1" } else { b"0" });
    let _ = stream.flush();
    if let Some(shown) = shown {
        take(shown);
    }
}

/// The running app's answer: taken or not; none when no app runs.
fn answer(mut stream: impl Read + Write, message: &[u8]) -> Option<bool> {
    if stream.write_all(message).is_err() {
        return Some(false);
    }
    let mut reply = [0u8];
    Some(stream.read_exact(&mut reply).is_ok() && reply[0] == b'1')
}

#[cfg(unix)]
fn to_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    OsStr::from_bytes(bytes).into()
}

/// In the user's own runtime folder; none without one (not /tmp, which other users share).
#[cfg(unix)]
fn socket() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = Some(std::env::temp_dir());
    #[cfg(not(target_os = "macos"))]
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    Some(dir?.join("sparkcommander.sock"))
}

#[cfg(unix)]
fn hand_over(message: &[u8]) -> Option<bool> {
    let stream = std::os::unix::net::UnixStream::connect(socket()?).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    answer(stream, message)
}

#[cfg(unix)]
fn listen(exe: Vec<u8>, take: Box<dyn Fn(Vec<Show>) + Send>) {
    let Some(path) = socket() else {
        return;
    };
    // An app that ended left it; a running one answered above.
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
        return;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            serve(stream, &exe, &*take);
        }
    });
}

#[cfg(windows)]
fn to_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

#[cfg(windows)]
fn from_bytes(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// The user's in this Windows session: each signed-in session has its own app.
#[cfg(windows)]
fn pipe() -> String {
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0u32;
    let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!(r"\\.\pipe\sparkcommander-{user}-{session}")
}

#[cfg(windows)]
fn hand_over(message: &[u8]) -> Option<bool> {
    const PIPE_BUSY: i32 = 231;
    for _ in 0..20 {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe()) {
            Ok(stream) => return answer(stream, message),
            // Between two of its pipes: soon there again.
            Err(err) if err.raw_os_error() == Some(PIPE_BUSY) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    None
}

#[cfg(windows)]
fn listen(exe: Vec<u8>, take: Box<dyn Fn(Vec<Show>) + Send>) {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, DisconnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    let name = windows::core::HSTRING::from(pipe());
    std::thread::spawn(move || loop {
        let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let pipe = unsafe { CreateNamedPipeW(&name, PIPE_ACCESS_DUPLEX, mode, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, None) };
        if pipe.is_invalid() {
            return;
        }
        // A start between this pipe's making and the wait is connected already.
        let _ = unsafe { ConnectNamedPipe(pipe, None) };
        // SAFETY: the pipe just made, owned by this file from here on.
        let stream = unsafe { std::fs::File::from_raw_handle(pipe.0) };
        serve(&stream, &exe, &*take);
        // The answer read before the pipe closes.
        let _ = unsafe { FlushFileBuffers(pipe) };
        let _ = unsafe { DisconnectNamedPipe(pipe) };
    });
}

#[cfg(not(any(unix, windows)))]
fn to_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

#[cfg(not(any(unix, windows)))]
fn from_bytes(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

#[cfg(not(any(unix, windows)))]
fn hand_over(_: &[u8]) -> Option<bool> {
    None
}

#[cfg(not(any(unix, windows)))]
fn listen(_: Vec<u8>, _: Box<dyn Fn(Vec<Show>) + Send>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_comes_back_as_sent() {
        let shown = vec![Show::Folder("/a b".into()), Show::Item("/c/d.txt".into()), Show::Properties("/e".into())];
        let sent = message(b"/opt/sc", &shown);
        assert_eq!(read_message(&sent, b"/opt/sc"), Some(shown));
        assert_eq!(read_message(&message(b"/opt/sc", &[]), b"/opt/sc"), Some(Vec::new()));
        // Another build's start runs beside this one.
        assert_eq!(read_message(&sent, b"/home/dev/target/debug/sc"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_second_start_hands_over() {
        use std::sync::{Arc, Mutex};
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let taken = Arc::new(Mutex::new(Vec::new()));
        let keep = taken.clone();
        let server = std::thread::spawn(move || serve(theirs, b"/x", &move |shown| keep.lock().unwrap().extend(shown)));
        assert_eq!(answer(ours, &message(b"/x", &[Show::Folder("/f".into())])), Some(true));
        server.join().unwrap();
        assert_eq!(*taken.lock().unwrap(), vec![Show::Folder("/f".into())]);
    }
}
