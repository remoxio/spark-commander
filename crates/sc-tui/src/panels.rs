//! The window's panel commands in scmd: swaps, tabs, history, drives, filters, views.

use sc_core::system::devices::{self, Volume, VolumeKind};
use sc_core::{FileFilter, Panel, View, t};

use crate::dialog::{Chooser, Choice, Form, List};
use crate::{App, Purpose};

/// What a panel command's dialog asks.
pub enum Asked {
    RenameTab(usize, usize),
    CustomFilter,
    QuickFilter,
}

/// The cursor is on a folder, `..` not.
fn at_folder(panel: &Panel) -> bool {
    panel.current_entry().is_some_and(|entry| entry.is_dir && !entry.is_parent())
}

impl App {
    /// Ctrl+U: the panels' folders change places; Ctrl+Shift+U, with all their tabs.
    pub(crate) fn swap_panels(&mut self, with_tabs: bool) {
        // A folder still reading goes with its tabs; swapped alone, its tab holds the other's now: dropped.
        if !with_tabs {
            self.drop_move(0);
            self.drop_move(1);
        }
        let [left, right] = &mut self.sides;
        match with_tabs {
            true => {
                std::mem::swap(&mut left.tabs, &mut right.tabs);
                std::mem::swap(&mut left.pending, &mut right.pending);
            }
            false => std::mem::swap(left.tabs.current_mut(), right.tabs.current_mut()),
        }
    }

    /// The other panel shows this one's folder.
    pub(crate) fn target_equals_source(&mut self) {
        let copy = self.panel().copy_elsewhere();
        let other = &mut self.sides[1 - self.active].tabs;
        let tab = other.active();
        other.navigated(tab, copy);
    }

    /// Open in Left or Right Panel: the folder at the other side's cursor, or its folder.
    pub(crate) fn show_in(&mut self, target: usize) {
        let source = self.sides[1 - target].tabs.current();
        let folder = at_folder(source);
        let copy = source.copy_elsewhere();
        let tabs = &mut self.sides[target].tabs;
        let tab = tabs.active();
        tabs.navigated(tab, copy);
        if folder {
            self.navigate_on(target, |panel| panel.open().map(drop));
        }
    }

    /// Ctrl+Up: the folder at the cursor in a new tab; with `other`, in one of the other panel.
    pub(crate) fn open_in_new_tab(&mut self, other: bool) {
        let source = self.panel();
        let folder = at_folder(source);
        let copy = source.copy_elsewhere();
        let target = if other { 1 - self.active } else { self.active };
        self.sides[target].tabs.add(copy);
        if folder {
            self.navigate_on(target, |panel| panel.open().map(drop));
        }
    }

    pub(crate) fn copy_tab_to_other_panel(&mut self) {
        let copy = self.panel().clone();
        self.sides[1 - self.active].tabs.add(copy);
    }

    pub(crate) fn ask_tab_name(&mut self) {
        let (side, tab) = (self.active, self.sides[self.active].tabs.active());
        let name = self.panel().name();
        let form = Form::new(t!("tabs.rename.title")).text(&t!("tabs.rename.label"), &name, Vec::new());
        self.form = Some((form, Purpose::Panel(Asked::RenameTab(side, tab))));
    }

    pub(crate) fn panel_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        if !ok {
            return;
        }
        let text = form.value(0).trim().to_owned();
        match asked {
            Asked::RenameTab(side, tab) => self.sides[side].tabs.rename(tab, &text),
            Asked::CustomFilter if !text.is_empty() => {
                let masks = text.clone();
                if let Some(fresh) = self.change_settings(move |settings| settings.last_filter = masks) {
                    self.settings.last_filter = fresh.last_filter;
                }
                self.show_files(FileFilter::Masks(text));
            }
            Asked::QuickFilter => self.show_files(match text.is_empty() {
                true => FileFilter::All,
                false => FileFilter::Quick(text),
            }),
            Asked::CustomFilter => {}
        }
    }

    /// The tabs of the active side, the open one checked.
    pub(crate) fn list_tabs(&mut self) {
        let tabs = &self.sides[self.active].tabs;
        let items = tabs.panels().iter().map(|panel| panel.title()).collect();
        let at = tabs.active();
        self.chooser = Some(Chooser { title: t!("scmd.tabs.title"), items, at, checked: Some(at), keys: t!("scmd.list.keys"), list: List::Tabs });
    }

    /// Alt+Down: the tab's last places, newest first, the one it is at checked.
    pub(crate) fn folder_history(&mut self) {
        let history = &self.panel().history;
        if history.places.is_empty() {
            return self.say(t!("tabs.history.empty"), false);
        }
        let order: Vec<usize> = (0..history.places.len()).rev().collect();
        let items = order.iter().map(|&ix| crate::ui::tilde(&history.places[ix])).collect();
        let at = order.iter().position(|&ix| ix == history.at).unwrap_or(0);
        self.chooser = Some(Chooser { title: sc_core::menu::name(sc_core::menu::Command::FolderHistory), items, at, checked: Some(at), keys: t!("scmd.list.keys"), list: List::History(order) });
    }

    /// Alt+F1/Alt+F2: drives and mounted shares for that side, the one its folder is on checked.
    pub(crate) fn list_drives(&mut self, side: usize) {
        self.active = side;
        let local = devices::volumes().into_iter().filter(|volume| matches!(volume.kind, VolumeKind::System | VolumeKind::Drive | VolumeKind::Removable | VolumeKind::Network));
        let volumes: Vec<Volume> = local.collect();
        if volumes.is_empty() {
            return;
        }
        let panel = self.panel();
        let here = panel.remote().is_none().then(|| panel.folder().to_owned());
        let on = volumes
            .iter()
            .enumerate()
            .filter(|(_, volume)| volume.path.as_ref().is_some_and(|path| here.as_ref().is_some_and(|here| here.starts_with(path))))
            .max_by_key(|(_, volume)| volume.path.as_ref().map_or(0, |path| path.components().count()))
            .map(|(ix, _)| ix);
        let items = volumes
            .iter()
            .map(|volume| match &volume.path {
                Some(path) => format!("{}   {}", volume.name, crate::ui::tilde(&path.to_string_lossy())),
                None => volume.name.clone(),
            })
            .collect();
        let title = sc_core::menu::name(if side == 0 { sc_core::menu::Command::LeftDrives } else { sc_core::menu::Command::RightDrives });
        self.chooser = Some(Chooser { title, items, at: on.unwrap_or(0), checked: on, keys: t!("scmd.list.keys"), list: List::Drives(side, volumes) });
    }

    /// The tabs', history's and drives' lists: Enter goes, Esc closes.
    pub(crate) fn chose_listed(&mut self, choice: Choice) {
        let Some(chooser) = self.chooser.take() else {
            return;
        };
        let Choice::Pick(ix) = choice else {
            if !matches!(choice, Choice::Cancel) {
                self.chooser = Some(chooser);
            }
            return;
        };
        match chooser.list {
            List::Tabs => self.sides[self.active].tabs.select(ix),
            List::History(order) => {
                let place = order.get(ix).and_then(|&at| self.panel_mut().history.jump(at));
                if let Some(place) = place {
                    self.navigate(move |panel| panel.go_to_folder(place.into()));
                }
            }
            List::Drives(side, volumes) => {
                if let Some(volume) = volumes.get(ix).cloned() {
                    self.open_volume(side, volume);
                }
            }
            _ => {}
        }
    }

    /// A drive's folder, mounted first if need be, asking an encrypted one's passphrase.
    pub(crate) fn open_volume(&mut self, side: usize, volume: Volume) {
        if let Some(path) = volume.path.clone() {
            return self.navigate_on(side, move |panel| match panel.remote() {
                Some(_) => panel.disconnect(path),
                None => panel.go_to_folder(path),
            });
        }
        self.busy = Some(t!("sidebar.volume.mounting", name = volume.name));
        let (ask, _) = self.asker();
        self.background(move || {
            let mounted = devices::mount_volume(&volume, &ask);
            Box::new(move |app: &mut App| {
                app.busy = None;
                match mounted {
                    Ok(path) => app.navigate_on(side, move |panel| match panel.remote() {
                        Some(_) => panel.disconnect(path),
                        None => panel.go_to_folder(path),
                    }),
                    Err(err) => app.say(format!("{}: {err}", volume.name), true),
                }
            })
        });
    }

    /// Ctrl+P, Ctrl+Enter, Ctrl+Shift+Enter: folder, name or both onto the command line, quoted.
    pub(crate) fn to_command_line(&mut self, folder: bool, name: bool) {
        let panel = self.panel();
        let entry = panel.current_entry().filter(|entry| !entry.is_parent()).map(|entry| entry.display_name());
        let text = match (folder, entry) {
            (true, Some(entry)) if name => panel.folder().join(entry).display().to_string(),
            (false, Some(entry)) => entry,
            (false, None) => return self.show_folder_in_system(),
            _ => {
                let path = panel.folder().display().to_string();
                match path.ends_with(std::path::MAIN_SEPARATOR) {
                    true => path,
                    false => format!("{path}{}", std::path::MAIN_SEPARATOR),
                }
            }
        };
        let text = if text.contains(' ') { format!("\"{text}\"") } else { text };
        let spaced = match self.command.is_empty() || self.command.text().ends_with(' ') {
            true => format!("{text} "),
            false => format!(" {text} "),
        };
        self.command.insert(&spaced);
    }

    /// Ctrl+Enter on "..", as Total Commander's: this computer's folder in the desktop's file manager.
    fn show_folder_in_system(&mut self) {
        let panel = self.panel();
        if !crate::associations::desktop() || !panel.current_entry().is_some_and(|entry| entry.is_parent()) || panel.remote().is_some() || panel.in_archive() {
            return;
        }
        if let Err(err) = sc_core::associations::open(&[], panel.folder(), false) {
            self.say(t!("context_menu.show_failed", err = err), true);
        }
    }

    pub(crate) fn show_files(&mut self, filter: FileFilter) {
        self.navigate(move |panel| panel.set_file_filter(filter));
    }

    pub(crate) fn ask_custom_filter(&mut self) {
        let form = Form::new(t!("panel.filter.custom.title")).text(&t!("panel.filter.custom.label"), &self.settings.last_filter, Vec::new());
        self.form = Some((form, Purpose::Panel(Asked::CustomFilter)));
    }

    /// Ctrl+S or Ctrl+I: only the names with this text; empty, all again.
    pub(crate) fn ask_quick_filter(&mut self) {
        let typed = match self.panel().file_filter() {
            FileFilter::Quick(text) => text.clone(),
            _ => String::new(),
        };
        let form = Form::new(sc_core::menu::name(sc_core::menu::Command::QuickFilter)).text(&t!("scmd.quick_filter.label"), &typed, Vec::new());
        self.form = Some((form, Purpose::Panel(Asked::QuickFilter)));
    }

    /// Hidden and system files together, as Total Commander's button; kept in the settings.
    pub(crate) fn toggle_hidden(&mut self) {
        let show = !self.settings.show_hidden;
        if let Some(fresh) = self.change_settings(move |settings| (settings.show_hidden, settings.show_system) = (show, show)) {
            (self.settings.show_hidden, self.settings.show_system) = (fresh.show_hidden, fresh.show_system);
        }
        let filter = self.settings.filter();
        for side in &mut self.sides {
            side.tabs.set_filter(filter);
        }
    }

    pub(crate) fn toggle_key_bar(&mut self) {
        let shown = !self.settings.button_bar.0;
        if let Some(fresh) = self.change_settings(move |settings| settings.button_bar.0 = shown) {
            self.settings.button_bar = fresh.button_bar;
        }
    }

    pub(crate) fn set_view(&mut self, view: View) {
        self.panel_mut().set_view(view);
    }

    /// The saved settings changed and saved, the window's since kept; says why when they cannot be.
    pub(crate) fn change_settings(&mut self, change: impl FnOnce(&mut sc_core::settings::Settings)) -> Option<sc_core::settings::Settings> {
        let saved = sc_core::settings::Settings::load().and_then(|mut fresh| {
            change(&mut fresh);
            fresh.save().map(|()| fresh)
        });
        match saved {
            Ok(fresh) => Some(fresh),
            Err(err) => {
                self.say(t!("main.error.save_settings", err = err), true);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn swaps_shows_the_same_and_goes_a_column_over_in_brief() {
        let root = std::env::temp_dir().join(format!("sc-tui-panels-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        for n in 0..40 {
            std::fs::write(root.join(format!("a/f{n:02}")), "").unwrap();
        }
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a"), root.join("b")].into_iter());
        let folder = |app: &App, side: usize| app.sides[side].tabs.current().folder().to_owned();
        app.swap_panels(false);
        assert_eq!((folder(&app, 0), folder(&app, 1)), (root.join("b"), root.join("a")));
        app.active = 1;
        app.target_equals_source();
        assert_eq!(folder(&app, 0), root.join("a"), "Target = Source");
        app.set_view(View::Brief);
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, &mut app)).unwrap();
        let rows = app.places.rows[1].height as usize;
        assert!(app.places.brief[1].1 >= 1, "drawn in columns");
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.panel().cursor(), rows, "Right: a column over");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A folder still reading lands on the side its tabs went to; swapped alone, it is dropped.
    #[test]
    fn a_slow_move_follows_its_tabs() {
        let root = std::env::temp_dir().join(format!("sc-tui-swap-slow-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/slow")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a"), root.join("b")].into_iter());
        let slow = |to: std::path::PathBuf| {
            move |panel: &mut Panel| {
                std::thread::sleep(std::time::Duration::from_millis(400));
                panel.go_to_folder(to)
            }
        };
        let land = |app: &mut App| app.done.1.recv_timeout(std::time::Duration::from_secs(5)).unwrap()(app);
        let folder = |app: &App, side: usize| app.sides[side].tabs.current().folder().to_owned();
        app.navigate_on(0, slow(root.join("a/slow")));
        app.swap_panels(true);
        land(&mut app);
        assert_eq!((folder(&app, 0), folder(&app, 1)), (root.join("b"), root.join("a/slow")), "with its tabs");
        app.navigate_on(1, slow(root.join("a")));
        app.swap_panels(false);
        land(&mut app);
        assert_eq!((folder(&app, 0), folder(&app, 1)), (root.join("a/slow"), root.join("b")), "dropped, not landed in the other's");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
