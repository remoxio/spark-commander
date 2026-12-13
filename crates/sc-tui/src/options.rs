//! Settings: the window's ones scmd uses, page by page; its colours and F4's editor its own.

use sc_core::dates::{self, Clock};
use sc_core::menu::{self, Command};
use sc_core::settings::{Settings, StartMode, TagsOrBinary};
use sc_core::system::shells;
use sc_core::{l10n, t};

use crate::dialog::{Chooser, Choice, Field, Form, List};
use crate::{App, Purpose, skin};

const PAGES: usize = 7;
const START_MODES: [StartMode; 4] = [StartMode::Text, StartMode::Binary, StartMode::Hex, StartMode::Auto];
const CLOCKS: [Clock; 3] = [Clock::System, Clock::H24, Clock::H12];

/// What F4 opens a song or a picture in, as `TagsOrBinary::ALL`.
fn f4() -> Vec<String> {
    vec![t!("settings.editor.ask"), t!("tag_editor.open"), t!("tag_editor.as_binary")]
}

fn page_name(page: usize) -> String {
    match page {
        0 => t!("settings.page.display"),
        1 => t!("settings.page.language"),
        2 => t!("settings.page.date_time"),
        3 => t!("settings.page.edit_view"),
        4 => t!("settings.page.operations"),
        crate::profile::PAGE => t!("settings.page.profile"),
        _ => t!("settings.page.terminal"),
    }
}

/// None for the system's, then each language's tag.
fn languages() -> Vec<Option<String>> {
    std::iter::once(None).chain(l10n::languages().into_iter().map(|language| Some(language.tag))).collect()
}

/// None for the default, then each other's program.
fn shells() -> Vec<Option<String>> {
    std::iter::once(None).chain(shells::others().into_iter().map(|shell| Some(shell.program))).collect()
}

/// The skin's name a choice shows, the settings' own kept when no folder has it.
fn skins(settings: &Settings) -> (Vec<String>, usize) {
    let mut names = skin::names();
    let ours = |name: &str| name.trim().trim_end_matches(".ini").to_lowercase().replace(' ', "-");
    let at = match &settings.scmd_skin {
        None => 0,
        Some(name) => names.iter().position(|known| *known == ours(name)).unwrap_or_else(|| {
            names.push(name.clone());
            names.len() - 1
        }),
    };
    (names, at)
}

fn form(page: usize, settings: &Settings) -> Form {
    let form = Form::new(format!("{} › {}", t!("settings.title"), page_name(page)));
    match page {
        0 => {
            let (skins, skin) = skins(settings);
            let form = form
                .check(&t!("settings.files_shown.hidden"), settings.show_hidden)
                .choice(&t!("settings.sort_folders.title"), vec![t!("settings.sort_folders.by_name"), t!("settings.sort_folders.like_files")], usize::from(settings.folders_like_files))
                .check(&t!("settings.tabs.header_always"), settings.tab_header_always.0)
                .check(&menu::label(Command::FunctionKeys), settings.button_bar.0)
                .choice(&t!("scmd.settings.skin"), skins, skin);
            // Linux and macOS have no system attribute.
            match cfg!(windows) {
                true => form.check(&t!("settings.files_shown.system"), settings.show_system),
                false => form,
            }
        }
        1 => {
            let system = l10n::system_language().and_then(|tag| l10n::languages().into_iter().find(|language| language.tag == tag));
            let first = system.map_or_else(|| t!("settings.language.system"), |language| t!("settings.language.system_named", language = language.native));
            let names = l10n::languages().into_iter().map(|language| match language.native == language.name {
                true => language.native,
                false => format!("{} ({})", language.native, language.name),
            });
            let at = languages().iter().position(|tag| *tag == settings.language).unwrap_or(0);
            form.choice(&t!("settings.page.language"), std::iter::once(first).chain(names).collect(), at)
        }
        2 => {
            let custom = t!("settings.date.custom");
            let date = vec![t!("settings.date.as_system", date = dates::system_date(std::time::SystemTime::now())), custom.trim_end_matches([':', '：', ' ']).to_owned()];
            let clocks = vec![t!("settings.time.as_system"), t!("settings.time.h24"), t!("settings.time.h12")];
            form.choice(&t!("settings.date.title"), date, usize::from(settings.date.custom.is_some()))
                .text(&custom, settings.date.custom.as_deref().unwrap_or("yyyy-MM-dd"), Vec::new())
                .note(&t!("settings.date.pattern_help"))
                .choice(&t!("settings.time.title"), clocks, CLOCKS.iter().position(|clock| *clock == settings.date.clock).unwrap_or(0))
        }
        3 => {
            let viewer = &settings.viewer;
            let starts = vec![t!("settings.viewer.start.text"), t!("settings.viewer.start.binary"), t!("settings.viewer.start.hex"), t!("settings.viewer.start.auto")];
            let width = t!("settings.viewer.width.label");
            form.choice(&t!("settings.viewer.start.label"), starts, START_MODES.iter().position(|mode| *mode == viewer.start).unwrap_or(3))
                .check(&t!("settings.viewer.wrap"), viewer.wrap)
                .text(&format!("{width} {}", t!("settings.viewer.width.text")), &viewer.text_width.to_string(), Vec::new())
                .text(&format!("{width} {}", t!("settings.viewer.width.binary")), &viewer.binary_width.to_string(), Vec::new())
                .text(&format!("{} ({})", t!("settings.editor.limit"), t!("settings.editor.limit_unit")), &settings.editor.limit_mb.to_string(), Vec::new())
                .text(&t!("settings.editor.external"), &settings.editor.external, Vec::new())
                .check(&t!("scmd.settings.external_editor"), settings.scmd_external_editor)
                .choice(&t!("settings.editor.songs"), f4(), TagsOrBinary::ALL.iter().position(|choice| *choice == settings.editor.songs).unwrap_or(0))
                .choice(&t!("settings.editor.pictures"), f4(), TagsOrBinary::ALL.iter().position(|choice| *choice == settings.editor.pictures).unwrap_or(0))
        }
        4 => {
            let queue = &settings.queue;
            form.text(&format!("{} ({})", t!("settings.queue.clear_after"), t!("settings.queue.clear_after_unit")), &queue.clear_after_minutes.to_string(), Vec::new())
                .note(&t!("settings.queue.clear_after_note"))
                .text(&format!("{} ({})", t!("settings.queue.download_limit"), t!("settings.queue.download_limit_unit")), &queue.download_limit_kb.to_string(), Vec::new())
                .note(&t!("settings.queue.download_limit_help"))
                .text(&format!("{} ({})", t!("settings.queue.copy_limit"), t!("settings.queue.download_limit_unit")), &queue.copy_limit_kb.to_string(), Vec::new())
                .note(&t!("settings.queue.copy_limit_help"))
                .check(&t!("transfer.verify"), queue.verify)
                .note(&t!("settings.queue.verify_help"))
        }
        _ => {
            let default = t!("settings.shell.default", shell = shells::default_name());
            let names = std::iter::once(default).chain(shells::others().into_iter().map(|shell| shell.name)).collect();
            let at = shells().iter().position(|program| *program == settings.terminal_shell).unwrap_or(0);
            form.choice(&t!("settings.shell.title"), names, at)
        }
    }
}

/// The page's answers into `settings`; a number that does not read stays as it was.
fn put(page: usize, form: &Form, settings: &mut Settings) {
    let number = |ix: usize| form.value(ix).trim().parse::<u64>().ok();
    match page {
        0 => {
            settings.show_hidden = form.checked(0);
            settings.folders_like_files = form.chosen(1) == 1;
            settings.tab_header_always.0 = form.checked(2);
            settings.button_bar.0 = form.checked(3);
            if let Some(Field::Choice { options, at, .. }) = form.fields.get(4) {
                settings.scmd_skin = (*at > 0).then(|| options[*at].clone());
            }
            settings.show_system = match cfg!(windows) {
                true => form.checked(5),
                false => settings.show_hidden,
            };
        }
        1 => settings.language = languages().into_iter().nth(form.chosen(0)).flatten(),
        2 => {
            let pattern = form.value(1).trim();
            settings.date.custom = (form.chosen(0) == 1 && !pattern.is_empty()).then(|| pattern.to_owned());
            settings.date.clock = CLOCKS[form.chosen(3).min(CLOCKS.len() - 1)];
        }
        3 => {
            settings.viewer.start = START_MODES[form.chosen(0).min(START_MODES.len() - 1)];
            settings.viewer.wrap = form.checked(1);
            if let Some(width @ 1..) = number(2) {
                settings.viewer.text_width = width as usize;
            }
            if let Some(width @ 1..) = number(3) {
                settings.viewer.binary_width = width as usize;
            }
            if let Some(mb @ 1..) = number(4) {
                settings.editor.limit_mb = mb;
            }
            settings.editor.external = form.value(5).trim().to_owned();
            settings.scmd_external_editor = form.checked(6);
            settings.editor.songs = TagsOrBinary::ALL[form.chosen(7).min(2)];
            settings.editor.pictures = TagsOrBinary::ALL[form.chosen(8).min(2)];
        }
        // Empty is 0.
        4 => {
            settings.queue.clear_after_minutes = form.value(0).trim().parse().unwrap_or(0);
            settings.queue.download_limit_kb = number(2).unwrap_or(0);
            settings.queue.copy_limit_kb = number(4).unwrap_or(0);
            settings.queue.verify = form.checked(6);
        }
        _ => settings.terminal_shell = shells().into_iter().nth(form.chosen(0)).flatten(),
    }
}

impl App {
    /// The pages, `page` chosen.
    pub(crate) fn settings_pages(&mut self, page: usize) {
        let items = (0..PAGES).map(page_name).collect();
        self.chooser = Some(Chooser { title: t!("settings.title"), items, at: page, checked: None, keys: t!("scmd.list.keys"), list: List::Settings });
    }

    pub(crate) fn chose_settings_page(&mut self, choice: Choice) {
        match choice {
            Choice::Cancel => self.chooser = None,
            Choice::Pick(crate::profile::PAGE) => self.profile_page(),
            Choice::Pick(page) if page < PAGES => self.form = Some((form(page, &self.settings), Purpose::Settings(page))),
            _ => {}
        }
    }

    /// Saved over what the window may have changed meanwhile, then in use here.
    pub(crate) fn settings_answered(&mut self, page: usize, form: &Form, ok: bool) {
        if ok && self.change_settings(|fresh| put(page, form, fresh)).is_some() {
            let old = self.settings.clone();
            put(page, form, &mut self.settings);
            self.settings_changed(&old);
        }
        self.settings_pages(page);
    }

    fn settings_changed(&mut self, old: &Settings) {
        let settings = &self.settings;
        settings.apply_globally();
        for side in &mut self.sides {
            if settings.filter() != old.filter() {
                side.tabs.set_filter(settings.filter());
            }
            if settings.folders_like_files != old.folders_like_files {
                side.tabs.resort();
            }
        }
        if self.settings.scmd_skin != old.scmd_skin {
            match skin::load(self.settings.scmd_skin.as_deref().unwrap_or("pastel-night")) {
                Ok(skin) => skin::set(skin),
                Err(err) => self.say(t!("scmd.error.read_skin", name = self.settings.scmd_skin.clone().unwrap_or_default(), err = err), true),
            }
        }
        if self.settings.language != old.language {
            self.make_menus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use sc_core::session::Session;

    #[test]
    fn a_page_saves_its_settings_and_shows_hidden_files() {
        let root = std::env::temp_dir().join(format!("sc-tui-settings-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".hidden"), "").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let shown = |app: &App| app.panel().entries().iter().any(|entry| entry.name == ".hidden");
        assert!(!shown(&app));
        app.command(Command::Settings);
        app.key(key(KeyCode::Enter));
        // Display: Hidden files ticked.
        app.key(key(KeyCode::Char(' ')));
        app.key(key(KeyCode::Enter));
        assert!(app.settings.show_hidden && shown(&app));
        assert!(matches!(app.chooser.as_ref().map(|chooser| &chooser.list), Some(List::Settings)), "back at the pages");
        // Edit/View: a width that does not read stays.
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Enter));
        app.key(key(KeyCode::Tab));
        app.key(key(KeyCode::Tab));
        app.key(key(KeyCode::Char('x')));
        app.key(key(KeyCode::Enter));
        assert_eq!(app.settings.viewer.text_width, Settings::default().viewer.text_width);
        // Edit/View again: F4 on a song, the last field but one, to the Tag Editor.
        app.key(key(KeyCode::Enter));
        app.key(key(KeyCode::Up));
        app.key(key(KeyCode::Up));
        app.key(key(KeyCode::Right));
        app.key(key(KeyCode::Enter));
        assert_eq!((app.settings.editor.songs, app.settings.editor.pictures), (TagsOrBinary::TagEditor, TagsOrBinary::Ask));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
