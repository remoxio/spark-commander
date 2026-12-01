//! Full view's extra columns, read on their own thread so a hung mount stalls only them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::SystemTime;

use futures::StreamExt as _;
use gpui_kit::*;
use sc_core::details::Details;

use crate::Commander;

type Key = (PathBuf, Option<SystemTime>, u64);

/// Past this many, those kept are forgotten.
const KEPT: usize = 20_000;

pub(crate) struct DetailsCache {
    /// None while being read.
    known: HashMap<Key, Option<Details>>,
    asks: mpsc::Sender<(Key, bool)>,
}

impl DetailsCache {
    pub(crate) fn start(cx: &mut Context<Commander>) -> Self {
        let (asks, asked) = mpsc::channel::<(Key, bool)>();
        let (read, mut reads) = futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            for (key, is_dir) in asked {
                // A file that panics its reader shows no details; the files after it still do.
                let details = std::panic::catch_unwind(|| sc_core::details::read(&key.0, is_dir)).unwrap_or_default();
                if read.unbounded_send((key, details)).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(first) = reads.next().await {
                let mut all = vec![first];
                while let Ok(more) = reads.try_recv() {
                    all.push(more);
                }
                let kept = this.update(cx, |this, cx| {
                    this.details.known.extend(all.into_iter().map(|(key, details)| (key, Some(details))));
                    cx.notify();
                });
                if kept.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { known: HashMap::new(), asks }
    }

    /// The file's, once read; the first ask has it read.
    pub(crate) fn get(&mut self, path: PathBuf, modified: Option<SystemTime>, size: u64, is_dir: bool) -> Option<Details> {
        let key = (path, modified, size);
        if let Some(known) = self.known.get(&key) {
            return known.clone();
        }
        if self.known.len() > KEPT {
            self.known.clear();
        }
        self.known.insert(key.clone(), None);
        let _ = self.asks.send((key, is_dir));
        None
    }
}
