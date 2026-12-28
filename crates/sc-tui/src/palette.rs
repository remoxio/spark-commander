//! Quick Open: find a place or command and go or run it; Configuration › Shortcuts uses it too.

use std::path::PathBuf;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::{Block, Clear, Padding};
use sc_core::menu::Command;
use sc_core::remote::Address;
use sc_core::remote::connections::{self, Connections};
use sc_core::system::devices::{self, Volume, VolumeKind};
use sc_core::system::trash;
use sc_core::{command, t};
use unicode_width::UnicodeWidthStr;

use crate::App;
use crate::input::Input;
use crate::skin::skin;
use crate::ui::{fit, tilde};

#[derive(Clone)]
enum Pick {
    Folder(PathBuf),
    Volume(Volume),
    Server(Address),
    Workspace(usize),
    Command(Command),
    /// Typed: a path or an address.
    Location(String),
    /// Shortcuts' rows: shown, not run.
    Nothing,
}

pub struct Palette {
    title: String,
    /// In the empty line.
    placeholder: String,
    input: Input,
    /// Each row's group, label, keys and pick.
    rows: Vec<(String, String, String, Pick)>,
    /// The rows the query keeps, by index; the typed location's first.
    shown: Vec<usize>,
    typed: Option<(String, Pick)>,
    at: usize,
}

/// `/…`, `~…`, `\\server`, `C:` or `scheme://…`.
fn location(query: &str) -> Option<String> {
    let query = query.trim();
    let drive = cfg!(windows) && query.len() >= 2 && query.as_bytes()[1] == b':' && query.as_bytes()[0].is_ascii_alphabetic();
    (query.starts_with(['/', '~', '\\']) || query.contains("://") || query == trash::URL || drive).then(|| query.to_owned())
}

impl Palette {
    fn filter(&mut self) {
        let query = self.input.text().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        self.shown = (0..self.rows.len()).filter(|&ix| {
            let (_, label, keys, _) = &self.rows[ix];
            let text = format!("{label} {keys}").to_lowercase();
            words.iter().all(|word| text.contains(word))
        }).collect();
        self.typed = location(self.input.text()).map(|text| (t!("quick_open.go_to", path = text.clone()), Pick::Location(text)));
        self.at = 0;
    }

    fn count(&self) -> usize {
        self.shown.len() + usize::from(self.typed.is_some())
    }

    fn pick(&self, at: usize) -> Option<Pick> {
        match &self.typed {
            Some((_, pick)) if at == 0 => Some(pick.clone()),
            typed => self.shown.get(at - usize::from(typed.is_some())).map(|&ix| self.rows[ix].3.clone()),
        }
    }
}

impl App {
    /// A command's keys as shown, the shortcut first.
    fn keys_text(&self, command: Command) -> String {
        let keys = self.settings.keys.keys_of(command).into_iter().filter(|key| !key.is_empty());
        keys.map(|key| crate::keys::shown(&sc_core::keymap::normalize(&key, false))).collect::<Vec<_>>().join(", ")
    }

    /// Configuration › Shortcuts: every command's keys to look at; they are changed in the window.
    pub(crate) fn shortcuts(&mut self) {
        let shown = |key: &String| crate::keys::shown(&sc_core::keymap::normalize(key, false));
        let mut rows = Vec::new();
        for (group, commands) in sc_core::menu::groups() {
            for (name, command) in commands.into_iter().filter(|(_, command)| crate::works_here(*command)) {
                let [shortcut, alternate] = self.settings.keys.keys_of(command);
                rows.push((group.clone(), name, [shown(&shortcut), shown(&alternate)]));
            }
        }
        let widest = |slot: usize| rows.iter().map(|(_, _, keys)| keys[slot].width()).max().unwrap_or(0);
        let (first, second) = (widest(0), widest(1));
        let pad = |text: &str, width: usize| format!("{text}{}", " ".repeat(width.saturating_sub(text.width())));
        let rows = rows.into_iter().map(|(group, name, [shortcut, alternate])| {
            (group, name, format!("{}  {}", pad(&shortcut, first), pad(&alternate, second)), Pick::Nothing)
        });
        let mut palette = Palette { title: t!("keys.title"), placeholder: t!("keys.search.placeholder"), input: Input::default(), rows: rows.collect(), shown: Vec::new(), typed: None, at: 0 };
        palette.filter();
        self.palette = Some(palette);
    }

    pub(crate) fn quick_open(&mut self) {
        let mut rows: Vec<(String, String, String, Pick)> = Vec::new();
        let group = t!("quick_open.group.bookmarks");
        rows.extend(self.settings.bookmarks.iter().map(|path| (group.clone(), format!("{}   {}", self.settings.bookmark_name(path), tilde(&path.to_string_lossy())), String::new(), Pick::Folder(path.clone()))));
        if trash::offered() {
            rows.push((group.clone(), format!("{}   {}", t!("sidebar.trash"), trash::URL), String::new(), Pick::Location(trash::URL.to_owned())));
        }
        // Every tab's places, the newest first.
        let group = t!("quick_open.group.recent_folders");
        let mut recent: Vec<String> = Vec::new();
        for side in &self.sides {
            for panel in side.tabs.panels() {
                for place in panel.history.places.iter().rev() {
                    if !recent.contains(place) && !place.contains("://") && !place.starts_with(trash::URL) {
                        recent.push(place.clone());
                    }
                }
            }
        }
        rows.extend(recent.into_iter().map(|place| (group.clone(), tilde(&place), String::new(), Pick::Folder(place.into()))));
        let group = t!("quick_open.group.drives");
        let drives = devices::volumes().into_iter().filter(|volume| matches!(volume.kind, VolumeKind::System | VolumeKind::Drive | VolumeKind::Removable));
        rows.extend(drives.map(|volume| {
            let label = match &volume.path {
                Some(path) => format!("{}   {}", volume.name, tilde(&path.to_string_lossy())),
                None => volume.name.clone(),
            };
            (group.clone(), label, String::new(), Pick::Volume(volume))
        }));
        let group = t!("quick_open.group.connections");
        let all = Connections::load().unwrap_or_default();
        for (_, servers) in sc_core::sidebar::servers(&all, &connections::ssh_hosts()) {
            rows.extend(servers.into_iter().map(|server| (group.clone(), format!("{}   {}", server.name, server.detail), String::new(), Pick::Server(server.address))));
        }
        let group = t!("quick_open.group.workspaces");
        rows.extend(self.workspaces.list.iter().enumerate().map(|(ix, workspace)| (group.clone(), workspace.name.clone(), String::new(), Pick::Workspace(ix))));
        for (group, commands) in sc_core::menu::groups() {
            let works = commands.into_iter().filter(|(_, command)| *command != Command::QuickOpen && crate::works_here(*command));
            rows.extend(works.map(|(name, command)| (group.clone(), name, self.keys_text(command), Pick::Command(command))));
        }
        let mut palette = Palette { title: t!("quick_open.title"), placeholder: t!("quick_open.placeholder"), input: Input::default(), rows, shown: Vec::new(), typed: None, at: 0 };
        palette.filter();
        self.palette = Some(palette);
    }

    pub(crate) fn palette_key(&mut self, key: &KeyEvent) {
        let Some(palette) = self.palette.as_mut() else { return };
        let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        match key.code {
            KeyCode::Esc => self.palette = None,
            KeyCode::Up if plain => palette.at = palette.at.saturating_sub(1),
            KeyCode::Down if plain => palette.at = (palette.at + 1).min(palette.count().saturating_sub(1)),
            KeyCode::PageUp if plain => palette.at = palette.at.saturating_sub(10),
            KeyCode::PageDown if plain => palette.at = (palette.at + 10).min(palette.count().saturating_sub(1)),
            KeyCode::Enter => {
                let pick = palette.pick(palette.at);
                self.palette = None;
                if let Some(pick) = pick {
                    self.picked_place(pick);
                }
            }
            _ => {
                if palette.input.handle(key) {
                    palette.filter();
                }
            }
        }
    }

    fn picked_place(&mut self, pick: Pick) {
        let go_local = |app: &mut App, path: PathBuf| {
            app.navigate(move |panel| match panel.remote() {
                Some(_) => panel.disconnect(path),
                None => panel.go_to_folder(path),
            })
        };
        match pick {
            Pick::Folder(path) => go_local(self, path),
            Pick::Volume(volume) => self.open_volume(self.active, volume),
            Pick::Server(address) => self.connect(address),
            Pick::Workspace(ix) => {
                self.open_workspace(ix);
                self.save_session();
            }
            Pick::Command(command) => self.command(command),
            // The trash, listed: its files viewed, copied out, or deleted for good.
            Pick::Location(text) if text.trim() == trash::URL && trash::offered() => {
                self.navigate_on(self.active, |panel| panel.go_remote(trash::open(), "/".into()))
            }
            Pick::Location(text) if text.contains("://") => match Address::parse(&text) {
                Some(address) => self.connect(address),
                None => self.say(t!("scmd.server.bad", address = text), true),
            },
            Pick::Location(text) => {
                let path = command::resolve(&text, self.panel().folder());
                go_local(self, path);
            }
            Pick::Nothing => {}
        }
    }
}

pub fn draw(frame: &mut Frame, app: &App) {
    let Some(palette) = &app.palette else { return };
    let area = frame.area();
    let width = area.width.saturating_sub(8).clamp(20, 90);
    let height = area.height.saturating_sub(4).clamp(5, 24);
    let place = Rect::new(area.x + area.width.saturating_sub(width) / 2, area.y + 2, width.min(area.width), height.min(area.height));
    frame.render_widget(Clear, place);
    let block = Block::bordered()
        .border_set(skin().frame)
        .title(format!(" {} ", palette.title))
        .title_style(skin().title)
        .style(skin().dialog)
        .padding(Padding::horizontal(1));
    let inner = block.inner(place);
    frame.render_widget(block, place);
    let room = inner.width as usize;
    let text = palette.input.text();
    let line = if text.is_empty() { palette.placeholder.clone() } else { text.to_owned() };
    frame.buffer_mut().set_string(inner.x, inner.y, fit(&line, room), skin().input);
    let before: String = text.chars().take(palette.input.cursor()).collect();
    frame.set_cursor_position(Position::new(inner.x + (before.width() as u16).min(inner.width.saturating_sub(1)), inner.y));
    // The rows with their group's name at its first: the group a row of its own.
    let mut lines: Vec<(String, &str, Option<usize>)> = Vec::new();
    if let Some((label, _)) = &palette.typed {
        lines.push((t!("quick_open.group.path"), "", None));
        lines.push((label.clone(), "", Some(0)));
    }
    let offset = usize::from(palette.typed.is_some());
    let mut group = None;
    for (n, &ix) in palette.shown.iter().enumerate() {
        let (name, label, keys, _) = &palette.rows[ix];
        if group != Some(name) {
            lines.push((name.clone(), "", None));
            group = Some(name);
        }
        lines.push((format!("  {label}"), keys, Some(n + offset)));
    }
    let visible = inner.height.saturating_sub(1) as usize;
    let cursor_line = lines.iter().position(|(_, _, at)| *at == Some(palette.at)).unwrap_or(0);
    let first = (cursor_line + 1).saturating_sub(visible);
    let buf = frame.buffer_mut();
    for (row, (text, keys, at)) in lines.iter().skip(first).take(visible).enumerate() {
        let style = match at {
            Some(at) if *at == palette.at => skin().focus,
            Some(_) => skin().dialog,
            None => skin().title,
        };
        let y = inner.y + 1 + row as u16;
        // The keys at the right, the label cut before them.
        let keys = crate::ui::take_width(keys.chars(), room / 2);
        let label_room = room.saturating_sub(keys.width() + usize::from(!keys.is_empty()));
        buf.set_style(Rect::new(inner.x, y, inner.width, 1), style);
        buf.set_string(inner.x, y, fit(text, label_room), style);
        buf.set_string(inner.x + (room - keys.width()) as u16, y, &keys, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn f1_opens_it_with_each_commands_keys() {
        let mut app = App::new(Settings::default(), &Session::default(), [std::env::temp_dir()].into_iter());
        app.key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
        let palette = app.palette.as_ref().expect("F1, as Ctrl+Shift+P");
        let reread = sc_core::menu::name(Command::RereadSource);
        assert!(palette.rows.iter().any(|(_, label, keys, _)| *label == reread && keys == "Ctrl+R"), "its key beside it");
    }

    #[test]
    fn shortcuts_shows_each_commands_keys_and_runs_none() {
        let root = std::env::temp_dir().join(format!("sc-tui-shortcuts-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a"), root.join("b")].into_iter());
        app.command(Command::Shortcuts);
        let list = app.palette.as_ref().expect("its list");
        let reread = sc_core::menu::name(Command::RereadSource);
        assert!(list.rows.iter().any(|(_, label, keys, _)| *label == reread && keys.trim() == "Ctrl+R"), "its key beside it");
        assert!(list.rows.iter().all(|(_, _, _, pick)| matches!(pick, Pick::Nothing)));
        for c in "ctrl+u".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert!(app.palette.as_ref().is_some_and(|list| !list.shown.is_empty()), "found by its key");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.palette.is_none());
        assert_eq!(app.sides[0].tabs.current().folder(), root.join("a"), "Swap Panels (Ctrl+U) not run");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_a_command_by_words_and_runs_it() {
        let root = std::env::temp_dir().join(format!("sc-tui-palette-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a"), root.join("b")].into_iter());
        app.quick_open();
        for c in "panels swap".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.palette.is_none());
        assert_eq!(app.sides[0].tabs.current().folder(), root.join("b"), "Swap Panels, its words in another order");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
