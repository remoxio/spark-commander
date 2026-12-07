//! Find Files (Alt+F7): searched in the background, Esc stops; found files fill the panel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sc_core::search::{self, Age, Attribute, Duplicates, Event, Found, Query, SizeOp, Text, Unit};
use sc_core::{TabMark, t};

use crate::dialog::Form;
use crate::tools::Asked;
use crate::{App, Purpose};

/// How often what was found meanwhile joins the panel's list.
const EVERY: Duration = Duration::from_millis(250);

/// A search under way.
pub struct Searching {
    stop: Arc<AtomicBool>,
    /// The folder it is in now.
    folder: Arc<Mutex<String>>,
    /// The side it lists on, from the folder searched; the tab, once it lists.
    side: usize,
    root: PathBuf,
    tab: Option<TabMark>,
}

impl App {
    pub(crate) fn ask_find(&mut self) {
        let panel = self.panel();
        let here = match panel.remote().is_none() && !panel.in_archive() && !panel.is_found() {
            true => panel.folder().display().to_string(),
            false => std::env::home_dir().unwrap_or_default().display().to_string(),
        };
        let depths = vec![t!("search.depth.all"), t!("search.depth.current")];
        let form = Form::new(t!("search.title"))
            .text(&t!("search.names.label"), "*", Vec::new())
            .text(&t!("search.places.label"), &here, Vec::new())
            .text(&t!("search.text.label"), "", Vec::new())
            .check(&t!("search.text.case_sensitive"), false)
            .check(&t!("search.text.whole_words"), false)
            .check(&t!("search.regex"), false)
            .check(&t!("search.archives"), false)
            .choice(&t!("search.depth.label"), depths, 0)
            .check(&t!("search.page.advanced"), false);
        self.form = Some((form, Purpose::Tool(Asked::FindFiles)));
    }

    pub(crate) fn find_files(&mut self, form: &Form) {
        let text = form.value(2).to_owned();
        let query = Query {
            names: form.value(0).trim().to_owned(),
            regex: form.checked(5),
            places: form.value(1).trim().to_owned(),
            depth: (form.chosen(7) == 1).then_some(0),
            archives: form.checked(6),
            text: (!text.is_empty()).then(|| Text { text, case_sensitive: form.checked(3), whole_words: form.checked(4), ..Text::default() }),
            ..Query::default()
        };
        if !form.checked(8) {
            return self.search(query);
        }
        // The Advanced page's, as the window's; empty or Either, not asked.
        let ages: Vec<String> = Age::ALL.iter().map(|age| age.name()).collect();
        let days = Age::ALL.iter().position(|&age| age == Age::Days).unwrap_or(0);
        let wanted = vec![t!("search.attribute.either"), t!("search.attribute.must"), t!("search.attribute.must_not")];
        let mut form = Form::new(format!("{}: {}", t!("search.title"), t!("search.page.advanced")))
            .text(&format!("{} ({})", t!("search.between.label"), search::today()), "", Vec::new())
            .text(&t!("search.between.and"), "", Vec::new())
            .text(&t!("search.newer.label"), "", Vec::new())
            .choice("", ages.clone(), days)
            .text(&t!("search.older.label"), "", Vec::new())
            .choice("", ages, days)
            .text(&format!("{} (> 10 MB, < 1 KB)", t!("search.size.label")), "", Vec::new())
            .note(&t!("search.attributes.label"));
        for attribute in Attribute::ALL {
            form = form.choice(&format!("  {}", attribute.name()), wanted.clone(), 0);
        }
        let form = form
            .check(&t!("search.duplicates.label"), false)
            .check(&t!("search.duplicates.name"), true)
            .check(&t!("search.duplicates.size"), true)
            .check(&t!("search.duplicates.content"), false);
        self.form = Some((form, Purpose::Tool(Asked::FindFilesAdvanced(Box::new(query)))));
    }

    pub(crate) fn find_files_advanced(&mut self, mut query: Query, form: &Form) {
        // Fields: 0 and 1 the days, 2 to 5 the ages, 6 the size, 7 a note, 8 to 12 the attributes, 13 to 16 duplicates.
        let between = || match (form.value(0).trim(), form.value(1).trim()) {
            ("", "") => Ok(None),
            ("", _) | (_, "") => Err(t!("search.error.between_days")),
            (from, to) => Ok(Some((from.to_owned(), to.to_owned()))),
        };
        let age = |at: usize, error: fn(&str) -> String| -> Result<Option<(u32, Age)>, String> {
            let text = form.value(at).trim();
            let unit = Age::ALL[form.chosen(at + 1).min(Age::ALL.len() - 1)];
            match text.is_empty() {
                true => Ok(None),
                false => text.parse().map(|n| Some((n, unit))).map_err(|_| error(text)),
            }
        };
        let size = || -> Result<Option<(SizeOp, u64, Unit)>, String> {
            let text = form.value(6).trim();
            if text.is_empty() {
                return Ok(None);
            }
            let (op, rest) = match text.chars().next() {
                Some('<') => (SizeOp::Less, &text[1..]),
                Some('=') => (SizeOp::Equal, &text[1..]),
                Some('>') => (SizeOp::More, &text[1..]),
                _ => (SizeOp::More, text),
            };
            let bytes = sc_core::ops::split::parse_size(rest).or_else(|| (rest.trim() == "0").then_some(0));
            bytes.map(|bytes| Some((op, bytes, Unit::Bytes))).ok_or_else(|| t!("search.error.size_number", text = text))
        };
        let read = (|| {
            query.between = between()?;
            query.newer = age(2, |text| t!("search.error.newer_number", text = text))?;
            query.older = age(4, |text| t!("search.error.older_number", text = text))?;
            query.size = size()?;
            Ok::<_, String>(())
        })();
        if let Err(err) = read {
            return self.say(err, true);
        }
        let attributes = Attribute::ALL.into_iter().enumerate().filter_map(|(at, attribute)| match form.chosen(8 + at) {
            1 => Some((attribute, true)),
            2 => Some((attribute, false)),
            _ => None,
        });
        query.attributes = attributes.collect();
        query.duplicates = form.checked(13).then(|| Duplicates { name: form.checked(14), size: form.checked(15), content: form.checked(16) });
        self.search(query);
    }

    /// In the background; what it finds fills the panel as it comes.
    fn search(&mut self, query: Query) {
        let places = search::places(&query.places);
        // The folder all are in: the list's, its files by their path from it.
        let mut root = places.first().cloned().unwrap_or_default();
        for place in &places {
            while !place.starts_with(&root) && root.pop() {}
        }
        if root.is_file() {
            root.pop();
        }
        let (stop, folder) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(String::new())));
        self.searching = Some(Searching { stop: stop.clone(), folder: folder.clone(), side: self.active, root, tab: None });
        let sender = self.done.0.clone();
        self.background(move || {
            let (mut batch, mut sent, mut found, mut dirs) = (Vec::<Found>::new(), Instant::now(), 0usize, 0usize);
            let ran = search::run(&query, &places, &stop, &mut |event| {
                match event {
                    Event::Folder(at) => *folder.lock().unwrap_or_else(|err| err.into_inner()) = at.display().to_string(),
                    // A file inside an archive is shown by its archive in the window's list; here the panel lists files.
                    Event::Found(hit) if hit.member.is_none() => {
                        (found, dirs) = (found + 1, dirs + usize::from(hit.is_dir));
                        batch.push(hit);
                    }
                    Event::Found(_) => {}
                }
                // Each batch sorts the whole list again: rarer as it grows.
                if !batch.is_empty() && sent.elapsed() >= EVERY * (1 + found as u32 / 100_000) {
                    let found = std::mem::take(&mut batch);
                    let _ = sender.send(Box::new(move |app: &mut App| app.found_more(found)));
                    sent = Instant::now();
                }
            });
            let stopped = stop.load(Ordering::Relaxed);
            Box::new(move |app: &mut App| {
                app.found_more(batch);
                app.searching = None;
                let counts = t!("search.status.found", files = found - dirs, dirs = dirs);
                match ran {
                    Err(err) => app.say(err, true),
                    Ok(()) if stopped => app.say(t!("search.status.stopped", counts = counts), false),
                    Ok(()) if found == 0 => app.say(counts, false),
                    Ok(()) => {}
                }
            })
        });
    }

    /// Found meanwhile: the first files show the search's list in the panel, the others join it there.
    fn found_more(&mut self, found: Vec<Found>) {
        let Some(side) = self.searching.as_ref().map(|searching| searching.side).filter(|_| !found.is_empty()) else {
            return;
        };
        let Some(searching) = &mut self.searching else { return };
        if let Some(mark) = searching.tab {
            // Unless the tab went elsewhere since.
            if let Some(panel) = self.sides[side].tabs.marked_mut(mark) {
                panel.add_found(found);
            }
            return;
        }
        let root = searching.root.clone();
        self.drop_move(side);
        let tabs = &mut self.sides[side].tabs;
        let mut moved = tabs.start_move();
        moved.show_found_in(root, found);
        match tabs.current().is_locked() {
            // A locked tab keeps its folder: the list in a tab beside it.
            true => tabs.add(moved.copy_elsewhere()),
            false => tabs.navigated(tabs.active(), moved),
        }
        let mark = tabs.current().mark();
        if let Some(searching) = &mut self.searching {
            searching.tab = Some(mark);
        }
    }

    /// What the search is doing, for the command line's row.
    pub(crate) fn search_status(&self) -> Option<String> {
        let searching = self.searching.as_ref()?;
        let folder = searching.folder.lock().unwrap_or_else(|err| err.into_inner()).clone();
        Some(match folder.is_empty() {
            true => t!("search.status.searching"),
            false => t!("search.status.searching_in", folder = crate::ui::tilde(&folder)),
        })
    }

    /// Esc while it runs: it stops, what it found so far listed.
    pub(crate) fn stop_search(&mut self) -> bool {
        match &self.searching {
            Some(searching) => {
                searching.stop.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn typed(app: &mut App, text: &str) {
        text.chars().for_each(|c| key(app, KeyCode::Char(c)));
    }

    /// Till the search is over, its files listed on the way.
    fn searched(app: &mut App) {
        for _ in 0..500 {
            if app.searching.is_none() {
                return;
            }
            if let Ok(done) = app.done.1.recv_timeout(std::time::Duration::from_millis(20)) {
                done(app);
            }
        }
        panic!("the search did not end");
    }

    fn listed(app: &App) -> Vec<String> {
        let mut names: Vec<String> = app.panel().entries().iter().filter(|entry| !entry.is_parent()).map(|entry| entry.name.to_string_lossy().replace('\\', "/")).collect();
        names.sort();
        names
    }

    #[test]
    fn finds_by_name_and_text_and_lists_them_in_the_panel() {
        let root = std::env::temp_dir().join(format!("sc-tui-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("deep/er")).unwrap();
        std::fs::write(root.join("deep/er/notes.txt"), "the needle is here").unwrap();
        std::fs::write(root.join("deep/other.txt"), "nothing").unwrap();
        std::fs::write(root.join("readme.md"), "needle").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        app.command(sc_core::menu::Command::Search);
        key(&mut app, KeyCode::Backspace);
        typed(&mut app, "*.txt");
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Tab);
        typed(&mut app, "needle");
        key(&mut app, KeyCode::Enter);
        searched(&mut app);
        assert!(app.panel().is_found(), "the panel lists what it found");
        assert_eq!(listed(&app), ["deep/er/notes.txt"], "the .txt with the text; not other.txt, nor readme.md");
        let found = &app.panel().entries()[1];
        assert_eq!(app.panel().found_line(found), Some(&(1, "the needle is here".to_owned())), "the line, for the status line");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_by_the_advanced_page_and_keeps_duplicates_together() {
        let root = std::env::temp_dir().join(format!("sc-tui-search-more-{}", std::process::id()));
        std::fs::create_dir_all(root.join("copy")).unwrap();
        for (path, data) in [("a.bin", "0123456789"), ("copy/a.bin", "0123456789"), ("b.bin", "01"), ("copy/b.bin", "ab"), (".hidden", "x"), ("old.txt", "old")] {
            std::fs::write(root.join(path), data).unwrap();
        }
        let january = std::time::UNIX_EPOCH + Duration::from_secs(1_579_089_600);
        std::fs::File::options().write(true).open(root.join("old.txt")).unwrap().set_modified(january).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        let tabs = |app: &mut App, n: usize| (0..n).for_each(|_| key(app, KeyCode::Tab));
        let search = |app: &mut App, page: &dyn Fn(&mut App)| {
            app.command(sc_core::menu::Command::Search);
            tabs(app, 8);
            key(app, KeyCode::Char(' '));
            key(app, KeyCode::Enter);
            page(app);
            key(app, KeyCode::Enter);
            searched(app);
        };
        search(&mut app, &|app| {
            tabs(app, 6);
            typed(app, "> 5");
        });
        assert_eq!(listed(&app), ["a.bin", "copy/a.bin"]);
        key(&mut app, KeyCode::Backspace);
        search(&mut app, &|app| {
            typed(app, "2020-01-01");
            tabs(app, 1);
            typed(app, "2020-01-31");
        });
        assert_eq!(listed(&app), ["old.txt"]);
        key(&mut app, KeyCode::Backspace);
        // Not a folder, and hidden; the note before the attributes is passed over.
        search(&mut app, &|app| {
            tabs(app, 7);
            (0..2).for_each(|_| key(app, KeyCode::Right));
            tabs(app, 1);
            key(app, KeyCode::Right);
        });
        assert_eq!(listed(&app), [".hidden"]);
        key(&mut app, KeyCode::Backspace);
        // Same name and size: both pairs, each set together though by name they are not.
        search(&mut app, &|app| {
            tabs(app, 12);
            key(app, KeyCode::Char(' '));
        });
        let panel = app.panel();
        let names: Vec<String> = panel.entries().iter().skip(1).map(|entry| entry.name.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(names, ["a.bin", "copy/a.bin", "b.bin", "copy/b.bin"]);
        assert_eq!((1..=4).map(|at| panel.ends_set(at)).collect::<Vec<_>>(), [false, true, false, true]);
        key(&mut app, KeyCode::Backspace);
        // One day of two: said, not searched.
        search(&mut app, &|app| typed(app, "2020-01-01"));
        assert!(app.message.as_ref().is_some_and(|message| message.error), "Date between needs both days");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
