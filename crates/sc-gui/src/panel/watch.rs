//! The panels' folders on this computer, watched: what another program or the
//! terminal changes there shows at once, the window in front or not.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::*;
use notify::Watcher as _;

use crate::{Commander, Side};

/// How long a change's fellows (a copy's every write) gather before the folder is read again.
const SETTLE: Duration = Duration::from_millis(400);

enum Note {
    Shown([Option<PathBuf>; 2]),
    Changed(Vec<PathBuf>),
}

pub(crate) struct FolderWatch {
    /// Each side's tab and its folder on this computer.
    shown: [Option<(usize, PathBuf)>; 2],
    notes: mpsc::Sender<Note>,
}

impl FolderWatch {
    pub(crate) fn start(cx: &mut Context<Commander>) -> Self {
        let (notes, inbox) = mpsc::channel();
        let (changed, mut changes) = futures::channel::mpsc::unbounded::<PathBuf>();
        let events = notes.clone();
        // A thread of its own: a mount that hangs keeps only it waiting.
        std::thread::spawn(move || {
            let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // Reads, ours too, change nothing.
                if let Ok(event) = event
                    && !event.kind.is_access()
                {
                    let _ = events.send(Note::Changed(event.paths));
                }
            });
            let Ok(mut watcher) = watcher else { return };
            // Each folder as shown and as the system names it in its changes (macOS: /tmp is /private/tmp).
            let mut watched: Vec<(PathBuf, PathBuf)> = Vec::new();
            for note in inbox {
                match note {
                    Note::Shown(shown) => {
                        watched.retain(|(folder, real)| {
                            let kept = shown.contains(&Some(folder.clone()));
                            if !kept {
                                let _ = watcher.unwatch(real);
                            }
                            kept
                        });
                        for folder in shown.into_iter().flatten() {
                            if watched.iter().all(|(was, _)| *was != folder) && sc_core::system::devices::watchable(&folder) {
                                let real = std::fs::canonicalize(&folder).unwrap_or_else(|_| folder.clone());
                                if watcher.watch(&real, notify::RecursiveMode::NonRecursive).is_ok() {
                                    watched.push((folder, real));
                                }
                            }
                        }
                    }
                    Note::Changed(paths) => {
                        for (folder, real) in &watched {
                            if paths.iter().any(|path| path == real || path.parent() == Some(real)) {
                                let _ = changed.unbounded_send(folder.clone());
                            }
                        }
                    }
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(first) = changes.next().await {
                cx.background_executor().timer(SETTLE).await;
                let mut folders = vec![first];
                while let Ok(folder) = changes.try_recv() {
                    folders.push(folder);
                }
                let read = this.update(cx, |this, cx| {
                    for ix in 0..2 {
                        if this.folders.shown[ix].as_ref().is_some_and(|(_, shown)| folders.contains(shown)) {
                            this.reread(ix, cx);
                        }
                    }
                });
                if read.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { shown: [None, None], notes }
    }

    /// Watches the panels' folders on this computer now; the sides that came to another tab,
    /// which may have changed unwatched, to read again.
    pub(crate) fn follow(&mut self, panels: &[Side; 2]) -> [bool; 2] {
        let shown = panels.each_ref().map(|side| {
            let panel = side.tabs.current();
            let local = panel.remote().is_none() && !panel.in_archive() && !panel.is_found();
            local.then(|| (side.tabs.active(), panel.path()))
        });
        if shown == self.shown {
            return [false; 2];
        }
        let stale = [0, 1].map(|ix| matches!((&self.shown[ix], &shown[ix]), (Some((was, _)), Some((tab, _))) if was != tab));
        let _ = self.notes.send(Note::Shown(shown.clone().map(|shown| shown.map(|(_, folder)| folder))));
        self.shown = shown;
        stale
    }
}
