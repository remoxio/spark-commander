//! Settings › Profile: the profile folder and its backup, the saved passwords' master password; unlocked at start.

use std::path::PathBuf;

use sc_core::remote::secrets::{self, Opened};
use sc_core::t;

use crate::dialog::Form;
use crate::{App, Purpose};

/// The settings pages' place of Profile.
pub(crate) const PAGE: usize = 6;

/// What a profile form is for.
pub enum Asked {
    /// The page, its buttons' actions in order.
    Page(Vec<Action>),
    Master(Action),
    /// Confirmed: the saved passwords go.
    Forget,
    Backup,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Unlock,
    /// "I forgot it".
    Forget,
    Set,
    Change,
    Remove,
    ForgetHere,
    Backup,
    Close,
}

impl App {
    pub(crate) fn profile_page(&mut self) {
        let (saved, master, locked) = (secrets::saved(), secrets::has_master(), secrets::locked());
        let (state, mut actions) = match (master, locked) {
            (_, true) => (t!("settings.passwords.locked"), vec![Action::Unlock, Action::Forget]),
            (true, false) => (t!("settings.profile.master_set"), vec![Action::Change, Action::Remove, Action::ForgetHere]),
            (false, false) => (t!("settings.profile.no_master"), vec![Action::Set]),
        };
        actions.extend([Action::Backup, Action::Close]);
        let labels = actions
            .iter()
            .map(|action| match action {
                Action::Unlock => t!("settings.passwords.unlock"),
                Action::Forget => t!("passwords.forgot.ask"),
                Action::Set => t!("settings.passwords.set_master"),
                Action::Change => t!("settings.passwords.change_master"),
                Action::Remove => t!("settings.profile.remove_master"),
                Action::ForgetHere => t!("settings.profile.forget_here"),
                Action::Backup => t!("settings.profile.backup"),
                Action::Close => t!("alert.cancel"),
            })
            .collect();
        let folder = sc_core::settings::config_dir().map(|dir| dir.display().to_string()).unwrap_or_default();
        let form = Form::new(t!("settings.page.profile"))
            .note(&folder)
            .note(&t!("settings.profile.folder_about"))
            .note(&t!("settings.profile.saved", count = saved))
            .note(&state)
            .buttons(labels);
        self.form = Some((form, Purpose::Profile(Asked::Page(actions))));
    }

    /// The master password asked for `what`, `problem` over it after a wrong one.
    pub(crate) fn ask_master(&mut self, what: Action, problem: Option<String>) {
        let (title, about) = match what {
            Action::Unlock => (t!("passwords.title.unlock"), t!("passwords.about.unlock")),
            Action::Remove => (t!("passwords.title.remove"), t!("passwords.about.remove")),
            _ => (t!("passwords.title.set"), t!("passwords.about.master")),
        };
        let mut form = Form::new(title);
        if let Some(problem) = problem {
            form = form.note(&problem);
        }
        form = form.note(&about);
        form = match what {
            Action::Set => form.secret(&t!("passwords.field.master")).secret(&t!("passwords.field.again")),
            Action::Change => form.secret(&t!("passwords.field.current")).secret(&t!("passwords.field.new")).secret(&t!("passwords.field.again")),
            _ => form.secret(&t!("passwords.field.master")),
        };
        self.form = Some((form, Purpose::Profile(Asked::Master(what))));
    }

    pub(crate) fn profile_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        match asked {
            Asked::Page(actions) => match actions.get(form.button()).filter(|_| ok) {
                Some(Action::Close) | None => self.settings_pages(PAGE),
                Some(Action::ForgetHere) => {
                    secrets::forget_here();
                    self.say(t!("passwords.done.forgotten_here"), false);
                }
                Some(Action::Forget) => {
                    let form = Form::new(t!("passwords.forgot.title")).note(&t!("passwords.forgot.confirm")).buttons(vec![t!("passwords.forgot.button"), t!("alert.cancel")]);
                    self.form = Some((form, Purpose::Profile(Asked::Forget)));
                }
                Some(Action::Backup) => {
                    let home = std::env::home_dir().unwrap_or_default().display().to_string();
                    let form = Form::new(t!("settings.profile.backup")).text(&t!("settings.profile.backup_into"), &home, Vec::new());
                    self.form = Some((form, Purpose::Profile(Asked::Backup)));
                }
                Some(&what) => self.ask_master(what, None),
            },
            Asked::Forget if ok && form.button() == 0 => match secrets::forget_all() {
                Ok(()) => self.profile_page(),
                Err(err) => self.say(err.to_string(), true),
            },
            Asked::Backup if ok => match sc_core::profile::backup(&PathBuf::from(form.value(0).trim())) {
                Ok(folder) => self.say(t!("settings.profile.backed_up", folder = folder.display().to_string()), false),
                Err(err) => self.say(err.to_string(), true),
            },
            Asked::Master(what) if ok => self.master_typed(what, form),
            // The one at start closes; the page's go back to it.
            Asked::Master(Action::Unlock) => {}
            _ => self.profile_page(),
        }
    }

    /// Checked here, then set or opened in the background: Argon2 takes its half second.
    fn master_typed(&mut self, what: Action, form: &Form) {
        let typed: Vec<String> = form.fields.iter().enumerate().filter(|(_, field)| matches!(field, crate::dialog::Field::Text { .. })).map(|(ix, _)| form.value(ix).to_owned()).collect();
        let new = matches!(what, Action::Set | Action::Change).then(|| &typed[typed.len() - 2..]);
        let problem = match new {
            _ if typed.iter().any(String::is_empty) => Some(t!("passwords.problem.empty")),
            Some([new, _]) if new.chars().count() < secrets::MIN_MASTER => Some(t!("passwords.problem.short")),
            Some([new, again]) if new != again => Some(t!("passwords.problem.differ")),
            _ => None,
        };
        if problem.is_some() {
            return self.ask_master(what, problem);
        }
        self.busy = Some(t!("passwords.working"));
        self.background(move || {
            let first = typed[0].as_str();
            let worked = match what {
                Action::Unlock => secrets::unlock(first),
                Action::Set => secrets::set_master(None, Some(first)),
                Action::Change => secrets::set_master(Some(first), Some(&typed[1])),
                _ => secrets::set_master(Some(first), None),
            };
            Box::new(move |app: &mut App| {
                app.busy = None;
                match worked {
                    Ok(()) => app.say(
                        match what {
                            Action::Unlock => t!("passwords.done.unlocked"),
                            Action::Remove => t!("passwords.done.removed"),
                            _ => t!("passwords.done.set"),
                        },
                        false,
                    ),
                    Err(err) => {
                        let text = err.to_string();
                        let mut chars = text.trim_end_matches('.').chars();
                        app.ask_master(what, chars.next().map(|first| format!("{}{}.", first.to_uppercase(), chars.as_str())));
                    }
                }
            })
        });
    }

    /// At start, in the background as the keyring may wait: a restored profile's master password asked.
    pub(crate) fn open_vault(&self) {
        self.background(|| {
            let opened = secrets::open();
            Box::new(move |app: &mut App| match opened {
                Opened::Locked if app.form.is_none() => app.ask_master(Action::Unlock, None),
                Opened::Reset => app.say(t!("passwords.reset_note"), true),
                _ => {}
            })
        });
    }
}
