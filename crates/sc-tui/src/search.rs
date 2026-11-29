//! Find Files (Alt+F7), as the window's first page: the names, where, the
//! text inside; searched in the background, the command line's row saying
//! where, Esc stopping it; what it found then listed in the active panel, as
//! the window's Feed to Listbox.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sc_core::search::{self, Event, Query, Text};
use sc_core::t;

use crate::dialog::Form;
use crate::{App, Purpose};

/// A search under way.
pub struct Searching {
    stop: Arc<AtomicBool>,
    /// The folder it is in now.
    folder: Arc<Mutex<String>>,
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
            .choice(&t!("search.depth.label"), depths, 0);
        self.form = Some((form, Purpose::Tool(crate::tools::Asked::FindFiles)));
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
        let places = search::places(&query.places);
        let (stop, folder) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(String::new())));
        self.searching = Some(Searching { stop: stop.clone(), folder: folder.clone() });
        self.background(move || {
            let (mut paths, mut dirs) = (Vec::<PathBuf>::new(), 0usize);
            let ran = search::run(&query, &places, &stop, &mut |event| match event {
                Event::Folder(at) => *folder.lock().unwrap_or_else(|err| err.into_inner()) = at.display().to_string(),
                // A file inside an archive is shown by its archive in the window's list; here the panel lists files.
                Event::Found(found) if found.member.is_none() => {
                    dirs += usize::from(found.is_dir);
                    paths.push(found.path);
                }
                Event::Found(_) => {}
            });
            let stopped = stop.load(Ordering::Relaxed);
            Box::new(move |app: &mut App| {
                app.searching = None;
                let counts = t!("search.status.found", files = paths.len() - dirs, dirs = dirs);
                if let Err(err) = ran {
                    return app.say(err, true);
                }
                if stopped {
                    app.say(t!("search.status.stopped", counts = counts), false);
                }
                if paths.is_empty() {
                    return app.say(counts, false);
                }
                app.navigate(move |panel| {
                    panel.show_found(paths);
                    Ok(())
                });
            })
        });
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

    #[test]
    fn finds_by_name_and_text_and_lists_them_in_the_panel() {
        let root = std::env::temp_dir().join(format!("sc-tui-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("deep/er")).unwrap();
        std::fs::write(root.join("deep/er/notes.txt"), "the needle is here").unwrap();
        std::fs::write(root.join("deep/other.txt"), "nothing").unwrap();
        std::fs::write(root.join("readme.md"), "needle").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        app.command(sc_core::menu::Command::Search);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        app.key(key(KeyCode::Backspace));
        for c in "*.txt".chars() {
            app.key(key(KeyCode::Char(c)));
        }
        app.key(key(KeyCode::Tab));
        app.key(key(KeyCode::Tab));
        for c in "needle".chars() {
            app.key(key(KeyCode::Char(c)));
        }
        app.key(key(KeyCode::Enter));
        for _ in 0..200 {
            if let Ok(done) = app.done.1.recv_timeout(std::time::Duration::from_millis(20)) {
                done(&mut app);
                break;
            }
        }
        assert!(app.panel().is_found(), "the panel lists what it found");
        let names: Vec<String> = app.panel().entries().iter().filter(|entry| !entry.is_parent()).map(|entry| entry.name.to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["notes.txt"], "the .txt with the text; not other.txt, nor readme.md");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
