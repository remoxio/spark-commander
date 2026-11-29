//! The Tools menu's own command lines, with Total Commander's placeholders,
//! as the window's: run from the menu or by their key; one set to run in the
//! terminal gets scmd's screen until it ends, another starts on its own.
//! Manage Tools lists them: Enter runs, F7 adds, F2 edits, F8 deletes.

use sc_core::command::{self, Outcome};
use sc_core::tools::{self, Places, Tool};
use sc_core::{PARENT, t};

use crate::dialog::{Chooser, Choice, Form, List};
use crate::{App, Foreground, Purpose};

/// What a tool's dialog asks: the one edited, none for a new one.
pub enum Asked {
    Edit(Option<usize>),
    Delete(usize),
}

impl App {
    pub(crate) fn run_tool(&mut self, ix: usize) {
        let Some(tool) = self.settings.tools.get(ix).cloned() else { return };
        if tool.command.trim().is_empty() {
            return self.say(t!("tools.no_command", tool = tool.name), true);
        }
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            return self.say(t!("tools.not_local"), true);
        }
        let other = self.sides[1 - self.active].tabs.current();
        let other = (other.remote().is_none() && !other.in_archive()).then(|| other.folder().to_owned());
        let folder = panel.folder().to_owned();
        let name = panel.current_entry().filter(|entry| entry.name != PARENT).map(|entry| entry.name.clone());
        let places = Places { folder: &folder, other: other.as_deref(), name, selected: panel.marked_names() };
        if let Some(why) = tools::missing(&tool.command, &places) {
            return self.say(format!("{}: {why}", tool.name), true);
        }
        let line = tools::expand(&tool.command, &places);
        if tool.terminal {
            return self.foreground = Some(Foreground::Shell(line, folder));
        }
        let sender = self.done.0.clone();
        match command::run(&line, &folder, move |why| drop(sender.send(Box::new(move |app: &mut App| app.say(why, true))))) {
            Ok(Outcome::ChangeDir(path)) => self.navigate(move |panel| panel.go_to_folder(path)),
            Ok(Outcome::Started) => {}
            Err(err) => self.say(format!("{line}: {err}"), true),
        }
    }

    /// The tool whose key this is.
    pub(crate) fn tool_of_key(&self, key: &str) -> Option<usize> {
        // The lower one in the list takes a key two have, as the window's.
        self.settings.tools.iter().rposition(|tool| !tool.key.is_empty() && sc_core::keymap::normalize(&tool.key, false) == key)
    }

    pub(crate) fn manage_tools(&mut self) {
        let items = self.settings.tools.iter().map(|tool| format!("{}   {}", tool.name, tool.command)).collect();
        let at = self.chooser.as_ref().filter(|chooser| matches!(chooser.list, List::Tools)).map_or(0, |chooser| chooser.at);
        let at = at.min(self.settings.tools.len().saturating_sub(1));
        self.chooser = Some(Chooser { title: t!("tools.title"), items, at, checked: None, keys: t!("scmd.tools.keys"), list: List::Tools });
    }

    pub(crate) fn chose_tool(&mut self, choice: Choice) {
        match choice {
            Choice::Cancel => self.chooser = None,
            Choice::Pick(ix) if ix < self.settings.tools.len() => {
                self.chooser = None;
                self.run_tool(ix);
            }
            Choice::New => self.edit_tool(None),
            Choice::Rename(ix) | Choice::Duplicate(ix) if ix < self.settings.tools.len() => self.edit_tool(Some(ix)),
            Choice::Delete(ix) if ix < self.settings.tools.len() => {
                let form = Form::new(t!("tools.delete")).note(&self.settings.tools[ix].name).buttons(vec![t!("tools.delete"), t!("alert.cancel")]);
                self.form = Some((form, Purpose::UserTool(Asked::Delete(ix))));
            }
            _ => {}
        }
    }

    fn edit_tool(&mut self, ix: Option<usize>) {
        let tool = ix.and_then(|ix| self.settings.tools.get(ix).cloned()).unwrap_or_else(|| Tool {
            name: t!("tools.new_name", number = self.settings.tools.len() + 1),
            ..Tool::default()
        });
        let form = Form::new(t!("tools.title"))
            .text(&t!("tools.field.name"), &tool.name, Vec::new())
            .text(&t!("tools.field.command"), &tool.command, Vec::new())
            .text(&t!("scmd.tools.key"), &tool.key, Vec::new())
            .check(&t!("tools.run_in_terminal"), tool.terminal)
            .note(&t!("tools.placeholders"));
        self.form = Some((form, Purpose::UserTool(Asked::Edit(ix))));
    }

    pub(crate) fn user_tool_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        if ok {
            let tools = &self.settings.tools;
            let mut changed = tools.clone();
            match asked {
                Asked::Edit(ix) => {
                    let tool = Tool { name: form.value(0).trim().to_owned(), command: form.value(1).trim().to_owned(), key: form.value(2).trim().to_lowercase(), terminal: form.checked(3) };
                    match ix.filter(|&ix| ix < changed.len()) {
                        Some(ix) => changed[ix] = tool,
                        None => changed.push(tool),
                    }
                }
                Asked::Delete(ix) if ix < changed.len() => drop(changed.remove(ix)),
                Asked::Delete(_) => {}
            }
            if let Some(fresh) = self.change_settings(move |settings| settings.tools = changed) {
                self.settings.tools = fresh.tools;
            }
        }
        if self.chooser.is_some() {
            self.manage_tools();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn runs_a_tool_with_its_placeholders_and_by_its_key() {
        let root = std::env::temp_dir().join(format!("sc-tui-usertools-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "").unwrap();
        let mut settings = Settings::default();
        settings.tools = vec![Tool { name: "Mark".into(), command: "touch %P%O.done".into(), key: "ctrl-alt-t".into(), terminal: false }];
        let mut app = App::new(settings, &Session::default(), [root.clone()].into_iter());
        let at = app.panel().entries().iter().position(|entry| entry.name == "a.txt").unwrap();
        app.panel_mut().set_cursor(at);
        assert_eq!(app.tool_of_key("ctrl-alt-t"), Some(0));
        app.run_tool(0);
        let made = root.join("a.done");
        for _ in 0..100 {
            if made.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(made.exists(), "%P%O.done");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
