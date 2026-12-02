//! The profile: the one folder of settings, connections and saved passwords; --profile, SPARKCOMMANDER_PROFILE or the system's.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const FORMAT: u32 = 1;
const FILE: &str = "profile.toml";

#[derive(Serialize, Deserialize)]
struct ProfileFile {
    format: u32,
    id: String,
}

static CHOSEN: OnceLock<Option<PathBuf>> = OnceLock::new();

/// `--profile <folder>` or `--profile=<folder>` taken out of `args` and chosen, else the variable's; the rest back.
pub fn take_flag(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let (flag, rest) = split_flag(args);
    let _ = CHOSEN.set(flag.map(PathBuf::from).or_else(from_variable).and_then(|dir| std::path::absolute(dir).ok()));
    rest
}

fn split_flag(args: impl IntoIterator<Item = OsString>) -> (Option<OsString>, Vec<OsString>) {
    let (mut flag, mut rest) = (None, Vec::new());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--profile") => flag = args.next(),
            Some(given) if given.starts_with("--profile=") => flag = Some(given["--profile=".len()..].into()),
            _ => rest.push(arg),
        }
    }
    (flag, rest)
}

fn from_variable() -> Option<PathBuf> {
    std::env::var_os("SPARKCOMMANDER_PROFILE").filter(|dir| !dir.is_empty()).map(PathBuf::from)
}

/// The folder given at start; none for the system's.
pub fn chosen() -> Option<&'static Path> {
    CHOSEN.get_or_init(|| from_variable().and_then(|dir| std::path::absolute(dir).ok())).as_deref()
}

/// Its own app instance's name: none for the system's profile.
pub fn instance_suffix() -> String {
    chosen().and_then(|_| id().ok()).map(|id| format!("-{id}")).unwrap_or_default()
}

/// Made only the user's, with its id; refused when a newer version made it.
pub fn open() -> Result<(), String> {
    let Some(dir) = crate::settings::config_dir() else { return Ok(()) };
    let failed = |err: io::Error| format!("{}: {err}", dir.display());
    fs::create_dir_all(&dir).map_err(failed)?;
    #[cfg(unix)]
    fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(failed)?;
    match read_or_make(&dir).map_err(failed)?.format > FORMAT {
        true => Err(crate::t!("profile.error.newer")),
        false => Ok(()),
    }
}

fn read_or_make(dir: &Path) -> io::Result<ProfileFile> {
    let path = dir.join(FILE);
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let bytes: [u8; 16] = crate::remote::secrets::random()?;
            let made = ProfileFile { format: FORMAT, id: bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
            fs::create_dir_all(dir)?;
            crate::settings::write_file(&path, toml::to_string(&made).map_err(io::Error::other)?.as_bytes())?;
            Ok(made)
        }
        Err(err) => Err(err),
    }
}

/// Names this profile's key in the keyring, so two profiles never share one.
pub fn id() -> io::Result<String> {
    static ID: OnceLock<String> = OnceLock::new();
    if let Some(id) = ID.get() {
        return Ok(id.clone());
    }
    let dir = crate::settings::config_dir().ok_or_else(|| io::Error::other(crate::t!("settings.error.no_folder")))?;
    let id = read_or_make(&dir)?.id;
    Ok(ID.get_or_init(|| id).clone())
}

/// A copy in a new folder in `into`, named by the time; none of it left when it fails.
pub fn backup(into: &Path) -> io::Result<PathBuf> {
    let dir = crate::settings::config_dir().ok_or_else(|| io::Error::other(crate::t!("settings.error.no_folder")))?;
    backup_of(&dir, into)
}

fn backup_of(dir: &Path, into: &Path) -> io::Result<PathBuf> {
    let into = std::path::absolute(into)?;
    // It would copy itself.
    if into.starts_with(dir) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t!("profile.error.inside")));
    }
    let name = format!("Spark Commander backup {}", chrono::Local::now().format("%Y-%m-%d %H%M"));
    let target = (1..).map(|count| into.join(if count == 1 { name.clone() } else { format!("{name} {count}") })).find(|target| !target.exists()).expect("a free name");
    fs::create_dir_all(&target)?;
    let copied = copy_tree(dir, &target);
    if copied.is_err() {
        let _ = fs::remove_dir_all(&target);
    }
    copied.map(|()| target)
}

/// All but lock files and saves still being written.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if [".lock", ".part", ".new"].iter().any(|end| text.ends_with(end)) {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&target)?;
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sparkcommander-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn takes_the_flag_out() {
        let split = |args: &[&str]| split_flag(args.iter().map(OsString::from));
        assert_eq!(split(&["/home", "--profile=/tmp/p", "x"]), (Some("/tmp/p".into()), vec!["/home".into(), "x".into()]));
        assert_eq!(split(&["--profile", "p", "-v"]), (Some("p".into()), vec!["-v".into()]));
    }

    #[test]
    fn makes_an_id_once() {
        let dir = scratch("profile-id");
        let made = read_or_make(&dir).unwrap();
        assert_eq!((made.format, made.id.len()), (1, 32));
        assert_eq!(read_or_make(&dir).unwrap().id, made.id);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn backs_up_all_but_runtime_files() {
        let (dir, out) = (scratch("profile-backup"), scratch("profile-backup-out"));
        for name in ["settings.json", "secrets.toml", "secrets.lock", "settings.json.12-0.new"] {
            fs::write(dir.join(name), name).unwrap();
        }
        fs::create_dir(dir.join("skins")).unwrap();
        fs::write(dir.join("skins/dark.ini"), "dark").unwrap();
        assert_eq!(backup_of(&dir, &dir.join("inside")).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let first = backup_of(&dir, &out).unwrap();
        let mut names: Vec<_> = fs::read_dir(&first).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["secrets.toml", "settings.json", "skins"]);
        assert_eq!(fs::read_to_string(first.join("skins/dark.ini")).unwrap(), "dark");
        assert_ne!(backup_of(&dir, &out).unwrap(), first, "a name of its own");
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&out).unwrap();
    }
}
