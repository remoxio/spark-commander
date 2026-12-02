//! Saved passwords in the profile's secrets.toml, sealed under a random data key: this computer's keyring keeps the
//! key, and a master password, when one is set, wraps it in the file so another computer opens them once it is typed.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use keyring::{Entry, Error};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const SERVICE: &str = "Spark Commander";
const APP: &str = "sparkcommander";
const FILE: &str = "secrets.toml";
const FORMAT: u32 = 1;
/// Argon2id: 64 MiB, 3 passes, one lane, about half a second.
const MEMORY_KIB: u32 = 65536;
const ITERATIONS: u32 = 3;
const PARALLELISM: u32 = 1;
/// A master password's least length.
pub const MIN_MASTER: usize = 8;
/// The keyring entry of an earlier version's key, of passwords.json.
const OLD_KEY: &str = "passwords-key";

type Key = Zeroizing<[u8; 32]>;

/// This computer's keyring, or the tests' own.
pub trait KeyStore: Send + Sync {
    /// None: no such entry, or no keyring at all; an error: one that did not answer.
    fn get(&self, user: &str) -> Result<Option<String>, String>;
    fn set(&self, user: &str, value: &str) -> Result<(), String>;
    fn delete(&self, user: &str);
}

struct SystemKeys;

impl KeyStore for SystemKeys {
    fn get(&self, user: &str) -> Result<Option<String>, String> {
        match Entry::new(SERVICE, user).and_then(|entry| entry.get_password()) {
            Ok(text) => Ok(Some(text)),
            Err(Error::NoEntry | Error::NoDefaultStore) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn set(&self, user: &str, value: &str) -> Result<(), String> {
        Entry::new(SERVICE, user).and_then(|entry| entry.set_password(value)).map_err(|err| err.to_string())
    }

    fn delete(&self, user: &str) {
        if let Ok(entry) = Entry::new(SERVICE, user) {
            let _ = entry.delete_credential();
        }
    }
}

/// How the saved passwords were found at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Open,
    /// They wait for the master password.
    Locked,
    /// Nothing here opened them and no master password could: they are gone, typed again.
    Reset,
}

#[derive(Serialize, Deserialize)]
struct File {
    format: u32,
    /// Sealed under the data key: tells the keyring's key this file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    master: Option<Master>,
    /// Each password sealed, by what it is for (`sftp://user@host:22`).
    #[serde(default)]
    secrets: BTreeMap<String, String>,
}

impl File {
    fn empty() -> Self {
        Self { format: FORMAT, check: None, master: None, secrets: BTreeMap::new() }
    }
}

/// The data key wrapped by the master password, with how it was derived.
#[derive(Serialize, Deserialize)]
struct Master {
    salt: String,
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    key: String,
}

pub struct Vault {
    path: PathBuf,
    /// The keyring entry of the data key.
    entry: String,
    keys: Box<dyn KeyStore>,
    /// This run's data key, once read from the keyring or unwrapped.
    key: Mutex<Option<Key>>,
}

impl Vault {
    fn new(path: PathBuf, profile_id: &str, keys: Box<dyn KeyStore>) -> Self {
        Self { path, entry: format!("profile-key:{profile_id}"), keys, key: Mutex::new(None) }
    }

    fn held(&self) -> MutexGuard<'_, Option<Key>> {
        self.key.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Read each time: the window and scmd change it both.
    fn load(&self) -> io::Result<File> {
        match fs::read_to_string(&self.path) {
            Ok(text) => toml::from_str(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(File::empty()),
            Err(err) => Err(err),
        }
    }

    fn save(&self, file: &File) -> io::Result<()> {
        crate::settings::write_file(&self.path, toml::to_string(file).map_err(io::Error::other)?.as_bytes())
    }

    /// Held from reading the file to saving it, so another app's save drops nothing of ours.
    fn changing(&self) -> io::Result<(MutexGuard<'static, ()>, fs::File)> {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = self.path.parent().ok_or_else(|| io::Error::other(crate::t!("settings.error.no_folder")))?;
        fs::create_dir_all(dir)?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("secrets.lock"))?;
        lock.lock()?;
        Ok((one, lock))
    }

    /// This run's or the keyring's key, if it opens `file`; an error: the keyring did not answer.
    fn key_for(&self, file: &File) -> Result<Option<Key>, String> {
        let Some(check) = &file.check else { return Ok(None) };
        let fits = |key: &Key| unseal(key, &label("check"), check).is_some();
        let mut held = self.held();
        if let Some(key) = held.as_ref().filter(|key| fits(key)) {
            return Ok(Some(key.clone()));
        }
        let kept = self.keys.get(&self.entry)?.and_then(|text| STANDARD.decode(text).ok()).and_then(|bytes| to_key(&bytes)).filter(fits);
        held.clone_from(&kept);
        Ok(kept)
    }

    /// The key to seal with, made with the first password.
    fn ready(&self, file: &mut File) -> io::Result<Key> {
        if file.check.is_some() {
            match self.key_for(file) {
                Ok(Some(key)) => return Ok(key),
                Ok(None) if file.master.is_some() => return Err(locked_error()),
                // Nothing anywhere opens them: they are gone.
                Ok(None) => *file = File::empty(),
                Err(err) => return Err(io::Error::other(err)),
            }
        }
        let key = Zeroizing::new(random::<32>()?);
        self.keep(&key);
        file.check = Some(seal(&key, &label("check"), format!("{APP} vault").as_bytes())?);
        Ok(key)
    }

    /// In the keyring for the next start, and this run's.
    fn keep(&self, key: &Key) {
        if let Err(err) = self.keys.set(&self.entry, &STANDARD.encode(**key)) {
            // This run's only: next time they wait for the master password, or are gone.
            eprintln!("the profile key could not be saved in the system password store: {err}");
        }
        *self.held() = Some(key.clone());
    }

    /// At start: open, waiting for the master password, or gone as nothing opens them.
    pub fn open(&self) -> Opened {
        if !self.path.exists() {
            self.move_old();
        }
        let file = match self.load() {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::InvalidData => {
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                let _ = fs::rename(&self.path, self.path.with_extension(format!("toml.damaged-{stamp}")));
                let _ = self.forget_all();
                return Opened::Reset;
            }
            Err(_) => return Opened::Open,
        };
        if file.check.is_none() {
            return Opened::Open;
        }
        match (self.key_for(&file), file.master.is_some()) {
            (Ok(Some(_)), _) => Opened::Open,
            (_, true) => Opened::Locked,
            // A keyring that did not answer is not taken for an empty one: tried again next time.
            (Err(_), false) => Opened::Open,
            (Ok(None), false) => {
                let _ = self.forget_all();
                Opened::Reset
            }
        }
    }

    pub fn password(&self, what: &str) -> Option<String> {
        let file = self.load().ok()?;
        if let Some(sealed) = file.secrets.get(what) {
            let key = self.key_for(&file).ok()??;
            return unseal(&key, &label(&format!("secret/{what}")), sealed).and_then(|plain| String::from_utf8(plain.to_vec()).ok());
        }
        // An earlier version kept it in the keyring: it moves in.
        let old = self.keys.get(what).ok()??;
        if self.remember(what, &old).is_ok() {
            self.keys.delete(what);
        }
        Some(old)
    }

    pub fn remember(&self, what: &str, password: &str) -> io::Result<()> {
        let _one = self.changing()?;
        let mut file = self.load()?;
        let key = self.ready(&mut file)?;
        file.secrets.insert(what.to_owned(), seal(&key, &label(&format!("secret/{what}")), password.as_bytes())?);
        self.save(&file)
    }

    pub fn forget(&self, what: &str) -> io::Result<()> {
        {
            let _one = self.changing()?;
            let mut file = self.load()?;
            if file.secrets.remove(what).is_some() {
                self.save(&file)?;
            }
        }
        self.keys.delete(what);
        Ok(())
    }

    /// Opens them here with the master password; the keyring keeps the key from then on.
    pub fn unlock(&self, master: &str) -> io::Result<()> {
        let file = self.load()?;
        let wrapped = file.master.as_ref().ok_or_else(|| io::Error::other(crate::t!("passwords.error.no_master")))?;
        self.keep(&unwrap_key(master, wrapped).ok_or_else(wrong_error)?);
        Ok(())
    }

    /// Sets, changes (`current` and `new`) or removes (`current`, no `new`) the master password.
    pub fn set_master(&self, current: Option<&str>, new: Option<&str>) -> io::Result<()> {
        if new.is_some_and(|new| new.chars().count() < MIN_MASTER) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t!("passwords.problem.short")));
        }
        let _one = self.changing()?;
        let mut file = self.load()?;
        let key = match &file.master {
            Some(master) => unwrap_key(current.unwrap_or_default(), master).ok_or_else(wrong_error)?,
            None => self.ready(&mut file)?,
        };
        file.master = new.map(|new| wrap(new, &key)).transpose()?;
        // Without one, the keyring alone opens them from now on.
        if file.master.is_none() {
            self.keep(&key);
        }
        self.save(&file)
    }

    /// "I forgot it": the passwords go, settings and connections stay.
    pub fn forget_all(&self) -> io::Result<()> {
        let _one = self.changing()?;
        self.keys.delete(&self.entry);
        *self.held() = None;
        self.save(&File::empty())
    }

    /// The keyring forgets the key: the next start asks the master password. Only while one is set.
    pub fn forget_here(&self) {
        if self.load().is_ok_and(|file| file.master.is_some()) {
            self.keys.delete(&self.entry);
        }
    }

    /// An earlier version's passwords.json, opened by the key it left in the keyring, moves in.
    // shortcut: one the keyring cannot open stays as it is; only builds before any release made one.
    fn move_old(&self) {
        let Some(dir) = self.path.parent() else { return };
        let old_path = dir.join("passwords.json");
        let Some(old) = fs::read_to_string(&old_path).ok().and_then(|text| serde_json::from_str::<OldVault>(&text).ok()) else { return };
        let key = self.keys.get(OLD_KEY).ok().flatten().and_then(|text| unhex(&text)).and_then(|bytes| <[u8; 32]>::try_from(bytes).ok());
        let moved: Option<Vec<(&String, String)>> = match key {
            _ if old.passwords.is_empty() => Some(Vec::new()),
            Some(key) => old.passwords.iter().map(|(what, sealed)| Some((what, String::from_utf8(old_open(&key, what, sealed)?).ok()?))).collect(),
            None => None,
        };
        if let Some(moved) = moved
            && moved.iter().all(|(what, password)| self.remember(what, password).is_ok())
        {
            let _ = fs::remove_file(&old_path);
            let _ = fs::remove_file(dir.join("passwords.lock"));
            self.keys.delete(OLD_KEY);
        }
    }
}

/// An earlier version's file: AES-256-GCM, hex.
#[derive(Deserialize)]
struct OldVault {
    #[serde(default)]
    passwords: BTreeMap<String, String>,
}

fn old_open(key: &[u8; 32], what: &str, sealed: &str) -> Option<Vec<u8>> {
    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
    let bytes = unhex(sealed)?;
    let (nonce, sealed) = bytes.split_at_checked(NONCE_LEN)?;
    let opener = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let mut sealed = sealed.to_vec();
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    opener.open_in_place(nonce, Aad::from(what.as_bytes()), &mut sealed).ok().map(|plain| plain.to_vec())
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect()
}

fn locked_error() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, crate::t!("passwords.error.locked"))
}

fn wrong_error() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, crate::t!("passwords.error.wrong"))
}

fn label(what: &str) -> String {
    format!("{APP}/{what}")
}

pub(crate) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other(crate::t!("passwords.error.no_random")))?;
    Ok(bytes)
}

/// The nonce, the sealed bytes and their tag, bound to `aad` so it opens nowhere else.
fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> io::Result<String> {
    let nonce = random::<24>()?;
    let sealed = XChaCha20Poly1305::new(&chacha20poly1305::Key::from(*key))
        .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: aad.as_bytes() })
        .map_err(|_| io::Error::other(crate::t!("passwords.error.not_sealed")))?;
    Ok(format!("v1:{}", STANDARD.encode([&nonce[..], &sealed].concat())))
}

fn unseal(key: &[u8; 32], aad: &str, value: &str) -> Option<Zeroizing<Vec<u8>>> {
    let bytes = STANDARD.decode(value.strip_prefix("v1:")?).ok()?;
    let (nonce, sealed) = bytes.split_at_checked(24)?;
    let nonce: [u8; 24] = nonce.try_into().ok()?;
    XChaCha20Poly1305::new(&chacha20poly1305::Key::from(*key)).decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad: aad.as_bytes() }).ok().map(Zeroizing::new)
}

fn to_key(bytes: &[u8]) -> Option<Key> {
    Some(Zeroizing::new(bytes.try_into().ok()?))
}

fn derive(password: &str, master: &Master) -> Option<Key> {
    let salt = STANDARD.decode(&master.salt).ok()?;
    let params = argon2::Params::new(master.memory_kib, master.iterations, master.parallelism, Some(32)).ok()?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = Zeroizing::new([0; 32]);
    argon.hash_password_into(password.as_bytes(), &salt, &mut key[..]).ok()?;
    Some(key)
}

fn unwrap_key(password: &str, master: &Master) -> Option<Key> {
    let master_key = derive(password, master)?;
    to_key(&unseal(&master_key, &label("data-key"), &master.key)?)
}

fn wrap(password: &str, key: &Key) -> io::Result<Master> {
    let mut master = Master { salt: STANDARD.encode(random::<16>()?), memory_kib: MEMORY_KIB, iterations: ITERATIONS, parallelism: PARALLELISM, key: String::new() };
    let master_key = derive(password, &master).ok_or_else(|| io::Error::other(crate::t!("passwords.error.not_sealed")))?;
    master.key = seal(&master_key, &label("data-key"), &key[..])?;
    Ok(master)
}

/// This profile's, the system keyring's.
fn vault() -> io::Result<&'static Vault> {
    static VAULT: OnceLock<Vault> = OnceLock::new();
    if let Some(vault) = VAULT.get() {
        return Ok(vault);
    }
    let dir = crate::settings::config_dir().ok_or_else(|| io::Error::other(crate::t!("settings.error.no_folder")))?;
    let id = crate::profile::id()?;
    Ok(VAULT.get_or_init(|| Vault::new(dir.join(FILE), &id, Box::new(SystemKeys))))
}

/// At start, once: may ask the keyring, so off the UI thread.
pub fn open() -> Opened {
    vault().map_or(Opened::Open, Vault::open)
}

/// The password for `what` (`sftp://user@host:22`).
pub fn password(what: &str) -> Option<String> {
    vault().ok()?.password(what)
}

pub fn remember(what: &str, password: &str) -> io::Result<()> {
    vault()?.remember(what, password)
}

pub fn forget(what: &str) -> io::Result<()> {
    vault()?.forget(what)
}

/// How many passwords are saved.
pub fn saved() -> usize {
    vault().and_then(Vault::load).map_or(0, |file| file.secrets.len())
}

/// Whether a password is saved for `what`, without opening any.
pub fn is_saved(what: &str) -> bool {
    vault().and_then(Vault::load).is_ok_and(|file| file.secrets.contains_key(what))
}

pub fn has_master() -> bool {
    vault().and_then(Vault::load).is_ok_and(|file| file.master.is_some())
}

/// They wait for the master password: a restored profile, or no keyring here. May ask the keyring.
pub fn locked() -> bool {
    vault().is_ok_and(|vault| vault.load().is_ok_and(|file| file.master.is_some() && !matches!(vault.key_for(&file), Ok(Some(_)))))
}

pub fn unlock(master: &str) -> io::Result<()> {
    vault()?.unlock(master)
}

pub fn set_master(current: Option<&str>, new: Option<&str>) -> io::Result<()> {
    vault()?.set_master(current, new)
}

pub fn forget_all() -> io::Result<()> {
    vault()?.forget_all()
}

pub fn forget_here() {
    if let Ok(vault) = vault() {
        vault.forget_here();
    }
}

/// The key a server's password is kept under.
pub fn key(scheme: &str, user: &str, host: &str, port: u16) -> String {
    format!("{scheme}://{user}@{host}:{port}")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::*;

    /// A keyring of the tests' own, never the user's; `None` is one that does not answer.
    #[derive(Clone, Default)]
    struct MemoryKeys(Arc<Mutex<Option<HashMap<String, String>>>>);

    impl MemoryKeys {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Some(HashMap::new()))))
        }
    }

    impl KeyStore for MemoryKeys {
        fn get(&self, user: &str) -> Result<Option<String>, String> {
            self.0.lock().unwrap().as_ref().map(|keys| keys.get(user).cloned()).ok_or_else(|| "no answer".into())
        }

        fn set(&self, user: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().as_mut().map(|keys| drop(keys.insert(user.into(), value.into()))).ok_or_else(|| "no answer".into())
        }

        fn delete(&self, user: &str) {
            if let Some(keys) = self.0.lock().unwrap().as_mut() {
                keys.remove(user);
            }
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sparkcommander-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The vault as a start finds it, on a computer with `keys`.
    fn start(dir: &std::path::Path, keys: &MemoryKeys) -> (Vault, Opened) {
        let vault = Vault::new(dir.join(FILE), "test", Box::new(keys.clone()));
        let opened = vault.open();
        (vault, opened)
    }

    #[test]
    fn seals_each_for_its_own_name() {
        let (dir, keys) = (scratch("vault-names"), MemoryKeys::new());
        let (vault, opened) = start(&dir, &keys);
        assert_eq!(opened, Opened::Open);
        vault.remember("sftp://me@host:22", "hunter2-secret").unwrap();
        assert_eq!(vault.password("sftp://me@host:22").as_deref(), Some("hunter2-secret"));
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains("hunter2"));
        fs::write(dir.join(FILE), text.replace("sftp://me@", "sftp://you@")).unwrap();
        let (vault, opened) = start(&dir, &keys);
        assert_eq!((opened, vault.password("sftp://you@host:22")), (Opened::Open, None), "moved to another name");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_master_password_another_computer_starts_over() {
        let dir = scratch("vault-reset");
        start(&dir, &MemoryKeys::new()).0.remember("ftp://a@b:21", "pw").unwrap();
        let fresh = MemoryKeys::new();
        let (vault, opened) = start(&dir, &fresh);
        assert_eq!((opened, vault.password("ftp://a@b:21")), (Opened::Reset, None));
        vault.remember("ftp://a@b:21", "new").unwrap();
        assert_eq!(start(&dir, &fresh).0.password("ftp://a@b:21").as_deref(), Some("new"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_keyring_that_does_not_answer_loses_nothing() {
        let (dir, keys) = (scratch("vault-silent"), MemoryKeys::new());
        start(&dir, &keys).0.remember("ftp://a@b:21", "pw").unwrap();
        let silent = MemoryKeys::default();
        let (vault, opened) = start(&dir, &silent);
        assert_eq!((opened, vault.password("ftp://a@b:21")), (Opened::Open, None));
        assert!(vault.remember("ftp://c@d:21", "x").is_err());
        assert_eq!(start(&dir, &keys).0.password("ftp://a@b:21").as_deref(), Some("pw"), "there once it answers");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_master_password_opens_a_restored_profile_once() {
        let dir = scratch("vault-master");
        let (vault, _) = start(&dir, &MemoryKeys::new());
        vault.remember("ftp://a@b:21", "pw").unwrap();
        assert_eq!(vault.set_master(None, Some("short")).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        vault.set_master(None, Some("correct horse")).unwrap();
        let fresh = MemoryKeys::new();
        let (vault, opened) = start(&dir, &fresh);
        assert_eq!(opened, Opened::Locked);
        assert_eq!(vault.password("ftp://a@b:21"), None);
        assert!(vault.remember("ftp://a@b:21", "clobbered").is_err());
        assert_eq!(vault.unlock("wrong horse").unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        vault.unlock("correct horse").unwrap();
        assert_eq!(vault.password("ftp://a@b:21").as_deref(), Some("pw"));
        let (again, opened) = start(&dir, &fresh);
        assert_eq!((opened, again.password("ftp://a@b:21").as_deref()), (Opened::Open, Some("pw")), "the keyring keeps it");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changes_forgets_here_and_removes_the_master_password() {
        let (dir, keys) = (scratch("vault-change"), MemoryKeys::new());
        let (vault, _) = start(&dir, &keys);
        vault.remember("ftp://a@b:21", "pw").unwrap();
        vault.set_master(None, Some("first password")).unwrap();
        assert!(vault.set_master(Some("nope"), Some("second password")).is_err());
        vault.set_master(Some("first password"), Some("second password")).unwrap();
        let (moved, _) = start(&dir, &MemoryKeys::new());
        assert!(moved.unlock("first password").is_err());
        moved.unlock("second password").unwrap();
        assert_eq!(moved.password("ftp://a@b:21").as_deref(), Some("pw"));
        vault.forget_here();
        assert_eq!(start(&dir, &keys).1, Opened::Locked);
        let (vault, _) = start(&dir, &keys);
        vault.unlock("second password").unwrap();
        vault.set_master(Some("second password"), None).unwrap();
        assert_eq!(start(&dir, &keys).0.password("ftp://a@b:21").as_deref(), Some("pw"));
        assert_eq!(start(&dir, &MemoryKeys::new()).1, Opened::Reset);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgotten_master_password_forgets_the_passwords_only() {
        let dir = scratch("vault-forgot");
        let (vault, _) = start(&dir, &MemoryKeys::new());
        vault.remember("ftp://a@b:21", "pw").unwrap();
        vault.set_master(None, Some("correct horse")).unwrap();
        let (vault, opened) = start(&dir, &MemoryKeys::new());
        assert_eq!(opened, Opened::Locked);
        vault.forget_all().unwrap();
        assert_eq!(vault.load().unwrap().secrets.len(), 0);
        vault.remember("ftp://a@b:21", "new").unwrap();
        assert_eq!(vault.password("ftp://a@b:21").as_deref(), Some("new"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn earlier_versions_passwords_move_in() {
        let (dir, keys) = (scratch("vault-old"), MemoryKeys::new());
        keys.set("sftp://me@host:22", "from the keyring").unwrap();
        let old_key = [7u8; 32];
        let sealer = ring::aead::LessSafeKey::new(ring::aead::UnboundKey::new(&ring::aead::AES_256_GCM, &old_key).unwrap());
        let mut sealed = b"from passwords.json".to_vec();
        let nonce = [1u8; 12];
        sealer.seal_in_place_append_tag(ring::aead::Nonce::assume_unique_for_key(nonce), ring::aead::Aad::from(b"ftp://a@b:21"), &mut sealed).unwrap();
        let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        fs::write(dir.join("passwords.json"), format!(r#"{{"passwords": {{"ftp://a@b:21": "{}"}}}}"#, hex(&[&nonce[..], &sealed].concat()))).unwrap();
        keys.set(OLD_KEY, &hex(&old_key)).unwrap();
        let (vault, opened) = start(&dir, &keys);
        assert_eq!(opened, Opened::Open);
        assert_eq!(vault.password("ftp://a@b:21").as_deref(), Some("from passwords.json"));
        assert!(!dir.join("passwords.json").exists() && keys.get(OLD_KEY).unwrap().is_none());
        assert_eq!(vault.password("sftp://me@host:22").as_deref(), Some("from the keyring"));
        assert_eq!(keys.get("sftp://me@host:22").unwrap(), None);
        assert_eq!(start(&dir, &keys).0.password("sftp://me@host:22").as_deref(), Some("from the keyring"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_put_aside() {
        let dir = scratch("vault-damaged");
        fs::write(dir.join(FILE), "not = [toml").unwrap();
        let (vault, opened) = start(&dir, &MemoryKeys::new());
        assert_eq!(opened, Opened::Reset);
        assert!(fs::read_dir(&dir).unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with("secrets.toml.damaged-")));
        vault.remember("ftp://a@b:21", "pw").unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
