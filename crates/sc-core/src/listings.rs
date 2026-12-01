//! Server folders' listings kept for the session, as Total Commander's FTP keeps them: shown again at once.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::SystemTime;

use crate::Entry;
use crate::vfs::Remote;

/// Folders kept, the least recently listed going first.
const MOST: usize = 100;

/// A server's address and a folder there.
type Key = (String, PathBuf);

#[derive(Default)]
struct Kept {
    listings: HashMap<Key, (Vec<Entry>, SystemTime)>,
    order: VecDeque<Key>,
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

/// Held by a test of kept listings, so other tests' jobs do not drop them all meanwhile.
#[cfg(test)]
pub(crate) static HELD: Mutex<()> = Mutex::new(());

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|err| err.into_inner())
}

/// `dir` on `remote`'s server as kept, else listed and kept (`fresh`: listed); when it was listed, if kept.
pub fn entries(remote: &Arc<dyn Remote>, dir: &Path, fresh: bool) -> io::Result<(Vec<Entry>, Option<SystemTime>)> {
    let key = (remote.url(), dir.to_owned());
    if !fresh && let Some((entries, at)) = kept().listings.get(&key) {
        return Ok((entries.clone(), Some(*at)));
    }
    let entries = remote.entries(dir)?;
    let mut kept = kept();
    kept.order.retain(|old| *old != key);
    kept.order.push_back(key.clone());
    kept.listings.insert(key, (entries.clone(), SystemTime::now()));
    while kept.order.len() > MOST {
        if let Some(old) = kept.order.pop_front() {
            kept.listings.remove(&old);
        }
    }
    Ok((entries, None))
}

/// After a change made on the server at `url`, or its leaving; none: every server's.
pub fn forget(url: Option<&str>) {
    #[cfg(test)]
    let _held = url.is_none().then(|| HELD.lock().unwrap_or_else(|err| err.into_inner()));
    let gone = |of: &str| url.is_none_or(|url| url == of);
    let mut kept = kept();
    kept.order.retain(|(of, _)| !gone(of));
    kept.listings.retain(|(of, _), _| !gone(of));
}
