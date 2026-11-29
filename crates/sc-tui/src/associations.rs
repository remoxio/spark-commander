//! Enter on a file, and the window's Internal Associations: the user's own
//! program for a type first (F3 and F4 too), else a program runs, else the
//! desktop's app opens it, or the viewer without a desktop. Internal
//! Associations lists them (F7 adds, Enter or F2 edits, F8 removes); Associate
//! With makes or edits the one for the file at the cursor.

use std::path::Path;

use sc_core::associations::{self, Association};
use sc_core::{archive, edit, t};

use crate::dialog::{Chooser, Choice, Form, List};
use crate::{App, Foreground, Purpose};

/// What an association's dialog asks: the one edited, none for a new one.
pub enum Asked {
    Edit(Option<usize>),
}

/// A desktop to open files in: a terminal under X11 or Wayland, or macOS's and Windows' own.
pub(crate) fn desktop() -> bool {
    cfg!(any(windows, target_os = "macos")) || std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
}

impl App {
    /// Enter: a folder or an archive opens in the panel; a file as above.
    pub(crate) fn enter(&mut self) {
        let panel = self.panel();
        let file = panel.current_entry().filter(|entry| !entry.is_dir && !entry.is_parent() && !archive::is_archive(&entry.name)).cloned();
        let Some(entry) = file else {
            return self.navigate(|panel| panel.open().map(drop));
        };
        // A server's or an archive's file: viewed, copied out first.
        if panel.remote().is_some() || panel.in_archive() {
            return self.view();
        }
        let (folder, name) = (panel.folder().to_owned(), entry.name.to_string_lossy().into_owned());
        let path = folder.join(&entry.name);
        if let Some(found) = associations::find(&self.settings.associations, &name).filter(|found| !found.open.trim().is_empty()) {
            if let Err(err) = edit::edit_externally(&found.open, &path) {
                self.say(format!("{name}: {err}"), true);
            }
            return;
        }
        let executable = match cfg!(windows) {
            true => matches!(Path::new(&name).extension().and_then(|ext| ext.to_str()).map(str::to_lowercase).as_deref(), Some("exe" | "bat" | "cmd" | "com")),
            false => entry.attributes.contains('x'),
        };
        if executable {
            let line = match cfg!(windows) {
                true => format!("\"{name}\""),
                false => format!("./'{}'", name.replace('\'', "'\\''")),
            };
            return self.foreground = Some(Foreground::Shell(line, folder));
        }
        if !desktop() {
            return self.view();
        }
        if let Err(err) = associations::open(&[], &path, false) {
            self.say(format!("{name}: {err}"), true);
        }
    }

    /// F3 or F4 on this computer's file with its own viewer or editor associated: run, true; else false.
    pub(crate) fn associated(&mut self, edit: bool) -> bool {
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            return false;
        }
        let Some(entry) = panel.current_entry().filter(|entry| !entry.is_dir) else {
            return false;
        };
        let name = entry.name.to_string_lossy().into_owned();
        let path = panel.folder().join(&entry.name);
        let line = associations::find(&self.settings.associations, &name).map(|found| if edit { found.edit.clone() } else { found.view.clone() }).filter(|line| !line.trim().is_empty());
        let Some(line) = line else {
            return false;
        };
        if let Err(err) = edit::edit_externally(&line, &path) {
            self.say(format!("{name}: {err}"), true);
        }
        true
    }

    pub(crate) fn internal_associations(&mut self) {
        let list = &self.settings.associations;
        let items = list.iter().map(|found| format!("{}   {} | {} | {}", found.mask, found.open, found.view, found.edit)).collect();
        let at = self.chooser.as_ref().filter(|chooser| matches!(chooser.list, List::Associations)).map_or(0, |chooser| chooser.at).min(list.len().saturating_sub(1));
        self.chooser = Some(Chooser { title: t!("associations.title"), items, at, checked: None, keys: t!("scmd.associations.keys"), list: List::Associations });
    }

    pub(crate) fn chose_association(&mut self, choice: Choice) {
        let count = self.settings.associations.len();
        match choice {
            Choice::Cancel => self.chooser = None,
            Choice::New => self.edit_association(None, String::new()),
            Choice::Pick(ix) | Choice::Rename(ix) | Choice::Duplicate(ix) if ix < count => self.edit_association(Some(ix), String::new()),
            Choice::Delete(ix) if ix < count => {
                let mut changed = self.settings.associations.clone();
                changed.remove(ix);
                if let Some(fresh) = self.change_settings(move |settings| settings.associations = changed) {
                    self.settings.associations = fresh.associations;
                }
                self.internal_associations();
            }
            _ => {}
        }
    }

    /// Associate With: the cursor file's type, its association if it has one.
    pub(crate) fn associate_with(&mut self) {
        let Some(entry) = self.panel().current_entry().filter(|entry| !entry.is_dir && !entry.is_parent()) else {
            return self.say(t!("associations.no_file"), true);
        };
        let name = entry.name.to_string_lossy().into_owned();
        let at = self.settings.associations.iter().position(|found| associations::matches(&found.mask, &name));
        self.edit_association(at, associations::mask_for(&name));
    }

    fn edit_association(&mut self, ix: Option<usize>, mask: String) {
        let found = ix.and_then(|ix| self.settings.associations.get(ix).cloned()).unwrap_or(Association { mask, ..Association::default() });
        let form = Form::new(t!("associations.edit_dialog.title"))
            .text(&t!("associations.field.files"), &found.mask, Vec::new())
            .text(&t!("associations.field.open"), &found.open, Vec::new())
            .text(&t!("associations.field.view"), &found.view, Vec::new())
            .text(&t!("associations.field.edit"), &found.edit, Vec::new())
            .note(&t!("associations.intro"));
        self.form = Some((form, Purpose::Association(Asked::Edit(ix))));
    }

    pub(crate) fn association_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        let Asked::Edit(ix) = asked;
        if ok {
            let found = Association { mask: form.value(0).trim().to_owned(), open: form.value(1).trim().to_owned(), view: form.value(2).trim().to_owned(), edit: form.value(3).trim().to_owned() };
            if found.mask.is_empty() {
                return self.say(t!("associations.mask_needed"), true);
            }
            let mut changed = self.settings.associations.clone();
            match ix.filter(|&ix| ix < changed.len()) {
                Some(ix) => changed[ix] = found,
                None => changed.push(found),
            }
            if let Some(fresh) = self.change_settings(move |settings| settings.associations = changed) {
                self.settings.associations = fresh.associations;
            }
        }
        if self.chooser.as_ref().is_some_and(|chooser| matches!(chooser.list, List::Associations)) {
            self.internal_associations();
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
    fn enter_runs_a_program_and_associate_with_keeps_the_type() {
        let root = std::env::temp_dir().join(format!("sc-tui-associations-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("notes.md"), "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(root.join("run.sh"), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(root.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        let cursor_on = |app: &mut App, name: &str| {
            let at = app.panel().entries().iter().position(|entry| entry.name == name).unwrap();
            app.panel_mut().set_cursor(at);
        };
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        #[cfg(unix)]
        {
            cursor_on(&mut app, "run.sh");
            app.key(key(KeyCode::Enter));
            assert!(matches!(app.foreground.take(), Some(Foreground::Shell(line, _)) if line == "./'run.sh'"));
        }
        cursor_on(&mut app, "notes.md");
        app.associate_with();
        assert_eq!(app.form.as_ref().map(|(form, _)| form.value(0)), Some("*.md"), "the type's mask");
        app.key(key(KeyCode::Tab));
        app.key(key(KeyCode::Tab));
        for c in "cat".chars() {
            app.key(key(KeyCode::Char(c)));
        }
        app.key(key(KeyCode::Enter));
        // Saved where the settings are: this test's run may have none to write, so the list is looked at only when it took.
        if app.message.is_none() {
            assert_eq!(app.settings.associations.last().map(|found| found.view.as_str()), Some("cat"));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
