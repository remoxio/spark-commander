//! Multi-Rename Tool (Ctrl+M): the window's rules in a dialog, then the new
//! names beside the old with their problems; Enter renames them all (by way
//! of temporary names when one takes another's), F2 goes back to the rules.

use std::collections::HashSet;
use std::path::PathBuf;

use sc_core::ops::rename::{self, Case, Rules, Source};
use sc_core::{Panel, t};

use crate::dialog::{Chooser, Choice, Form, List};
use crate::{App, Purpose};

/// The names worked out, waiting for Enter.
pub struct Renames {
    side: usize,
    folder: PathBuf,
    pairs: Vec<(String, String)>,
    problems: Vec<Option<String>>,
}

impl App {
    pub(crate) fn multi_rename(&mut self) {
        let panel = self.panel();
        if panel.in_archive() {
            return self.say(t!("rename.in_archive"), true);
        }
        if panel.chosen().is_empty() {
            return;
        }
        let rules = self.rename_rules.clone().unwrap_or_default();
        let note = [t!("rename.field.name"), t!("rename.field.extension"), t!("rename.field.counter"), t!("rename.field.date"), t!("rename.field.time"), t!("rename.field.folder"), t!("rename.field.range")].join("  ");
        let digits = |n: i64| n.to_string();
        let form = Form::new(t!("rename.dialog_title"))
            .text(&t!("rename.mask"), &rules.name_mask, Vec::new())
            .text(&t!("rename.extension"), &rules.ext_mask, Vec::new())
            .note(&note)
            .text(&t!("rename.search"), &rules.search, Vec::new())
            .text(&t!("rename.replace"), &rules.replace, Vec::new())
            .check(&t!("rename.match_case"), rules.case_sensitive)
            .check(&t!("rename.regex"), rules.regex)
            .check(&t!("rename.first_only"), rules.first_only)
            .check(&t!("rename.with_extension"), rules.with_extension)
            .choice(&t!("rename.case"), Case::ALL.iter().map(|case| case.label()).collect(), Case::ALL.iter().position(|case| *case == rules.case).unwrap_or(0))
            .text(&t!("rename.counter_start"), &digits(rules.counter_start), Vec::new())
            .text(&t!("rename.step"), &digits(rules.counter_step), Vec::new())
            .text(&t!("rename.digits"), &rules.counter_digits.to_string(), Vec::new());
        self.form = Some((form, Purpose::Tool(crate::tools::Asked::RenameRules)));
    }

    /// The rules given: the new names worked out and listed.
    pub(crate) fn rename_rules_given(&mut self, form: &Form) {
        let number = |ix: usize, default: i64| form.value(ix).trim().parse::<i64>().unwrap_or(default);
        let rules = Rules {
            name_mask: form.value(0).to_owned(),
            ext_mask: form.value(1).to_owned(),
            search: form.value(3).to_owned(),
            replace: form.value(4).to_owned(),
            case_sensitive: form.checked(5),
            regex: form.checked(6),
            first_only: form.checked(7),
            with_extension: form.checked(8),
            case: Case::ALL[form.chosen(9).min(Case::ALL.len() - 1)],
            counter_start: number(10, 1),
            counter_step: number(11, 1),
            counter_digits: number(12, 1).clamp(1, 12) as usize,
        };
        self.rename_rules = Some(rules.clone());
        let side = self.active;
        let panel = self.panel();
        let folder = panel.folder().to_owned();
        let chosen = panel.chosen();
        let utf8 = chosen.iter().all(|entry| entry.name.to_str().is_some());
        let sources: Vec<Source> = chosen.iter().filter_map(|entry| Some(Source { name: entry.name.to_str()?.to_owned(), is_dir: entry.is_dir, modified: entry.modified })).collect();
        let taken: HashSet<String> = panel.entries().iter().filter_map(|entry| entry.name.to_str().map(str::to_owned)).collect();
        if !utf8 {
            self.say(t!("rename.not_utf8"), false);
        }
        let new = match rename::preview(&rules, &sources, &folder) {
            Ok(new) => new,
            Err(err) => return self.say(t!("rename.regex_error", err = err), true),
        };
        let old: Vec<String> = sources.into_iter().map(|source| source.name).collect();
        let problems = rename::problems(&old, &new, &taken);
        let items = old
            .iter()
            .zip(&new)
            .zip(&problems)
            .map(|((old, new), problem)| match problem {
                Some(problem) => format!("{old} → {new}   ({problem})"),
                None => format!("{old} → {new}"),
            })
            .collect();
        self.renames = Some(Renames { side, folder, pairs: old.into_iter().zip(new).collect(), problems });
        self.chooser = Some(Chooser { title: t!("rename.dialog_title"), items, at: 0, checked: None, keys: t!("scmd.rename.keys"), list: List::Renames });
    }

    pub(crate) fn chose_renames(&mut self, choice: Choice) {
        match choice {
            Choice::Cancel => {
                self.chooser = None;
                self.renames = None;
            }
            Choice::Rename(_) => {
                self.chooser = None;
                self.multi_rename();
            }
            // Enter, not a row's digit.
            Choice::Pick(ix) if self.chooser.as_ref().is_some_and(|chooser| chooser.at == ix) => {
                let Some(renames) = self.renames.take() else { return };
                if let Some(problem) = renames.problems.iter().flatten().next() {
                    self.say(problem.clone(), true);
                    self.renames = Some(renames);
                    return;
                }
                self.chooser = None;
                let fs = self.sides[renames.side].tabs.current().fs();
                let (side, folder, pairs) = (renames.side, renames.folder, renames.pairs);
                self.background(move || {
                    let done = rename::rename_all(&*fs, &folder, &pairs);
                    Box::new(move |app: &mut App| {
                        match done {
                            Ok(done) => app.say(t!("rename.status.renamed", count = done.len()), false),
                            Err(err) => app.say(t!("rename.status.failed", err = err), true),
                        }
                        app.sides[side].tabs.current_mut().mark_all(false);
                        app.navigate_on(side, Panel::reload);
                    })
                });
            }
            _ => {}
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
    fn renames_by_a_mask_with_a_counter() {
        let root = std::env::temp_dir().join(format!("sc-tui-rename-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for name in ["b.jpg", "a.jpg"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        app.panel_mut().mark_all(true);
        app.command(sc_core::menu::Command::MultiRenameTool);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        for _ in 0.."[N]".len() {
            app.key(key(KeyCode::Backspace));
        }
        for c in "photo_[C]".chars() {
            app.key(key(KeyCode::Char(c)));
        }
        app.key(key(KeyCode::Enter));
        assert!(app.chooser.as_ref().is_some_and(|chooser| chooser.items == ["a.jpg → photo_1.jpg", "b.jpg → photo_2.jpg"]));
        app.key(key(KeyCode::Enter));
        for _ in 0..100 {
            if let Ok(done) = app.done.1.recv_timeout(std::time::Duration::from_millis(20)) {
                done(&mut app);
                break;
            }
        }
        assert!(root.join("photo_1.jpg").exists() && root.join("photo_2.jpg").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
