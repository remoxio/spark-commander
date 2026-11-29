//! The window's sidebar sections, in the active panel's place: Places
//! (bookmarks, drives, cloud folders, phones, network shares), Folders (the
//! tree), Connections (saved servers, ~/.ssh/config's hosts) and Operations.
//! Enter goes there in that panel, a server's connected; Esc goes back to the files.

use std::path::PathBuf;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use sc_core::remote::Address;
use sc_core::remote::connections::{self, Connections};
use sc_core::sidebar::{FolderTree, Group, SidebarTab};
use sc_core::system::devices::{self, Device, Volume, VolumeKind};
use sc_core::t;

use crate::App;
use crate::skin::skin;
use crate::ui::{fit, tilde};

/// A line of a section.
#[derive(Clone)]
enum Row {
    Heading(String),
    Folder(PathBuf, String),
    Volume(Volume),
    Device(Device),
    Server(Address, String, String),
    /// The tree's: its path, name, depth, open, and without subfolders.
    Node(PathBuf, String, usize, bool, bool),
    Job(u64),
}

impl Row {
    fn takes_cursor(&self) -> bool {
        !matches!(self, Row::Heading(_))
    }
}

/// A section open on a side.
pub struct Sidebar {
    pub tab: SidebarTab,
    pub side: usize,
    rows: Vec<Row>,
    at: usize,
    top: usize,
    /// The rows' area at the last frame, for the mouse.
    pub area: Rect,
}

impl App {
    /// The section in the active panel's place; the same again goes back to the files.
    pub(crate) fn open_sidebar(&mut self, tab: SidebarTab) {
        if self.sidebar.as_ref().is_some_and(|open| open.tab == tab && open.side == self.active) {
            self.sidebar = None;
            return;
        }
        let mut sidebar = Sidebar { tab, side: self.active, rows: Vec::new(), at: 0, top: 0, area: Rect::default() };
        if tab == SidebarTab::Tree {
            let hidden = self.settings.show_hidden;
            let tree = self.tree.get_or_insert_with(|| FolderTree::new(hidden));
            tree.refresh(hidden);
            let panel = self.sides[self.active].tabs.current();
            if panel.remote().is_none() {
                tree.reveal(panel.folder());
            }
        }
        sidebar.rows = self.section_rows(tab);
        // On the active panel's folder where it is listed, else the first that takes the cursor.
        let here = self.panel().folder().to_owned();
        let on = |row: &Row| match row {
            Row::Folder(path, _) | Row::Node(path, ..) => *path == here,
            _ => false,
        };
        sidebar.at = sidebar.rows.iter().position(on).or_else(|| sidebar.rows.iter().position(Row::takes_cursor)).unwrap_or(0);
        self.sidebar = Some(sidebar);
    }

    fn section_rows(&self, tab: SidebarTab) -> Vec<Row> {
        let mut rows = Vec::new();
        match tab {
            SidebarTab::Places => {
                rows.push(Row::Heading(t!("sidebar.group.bookmarks")));
                let bookmarks = self.settings.bookmarks.iter().map(|path| Row::Folder(path.clone(), self.settings.bookmark_name(path)));
                rows.extend(bookmarks);
                let volumes = devices::volumes();
                let group = |rows: &mut Vec<Row>, heading: String, kinds: &[VolumeKind], extra: Vec<Row>| {
                    let listed: Vec<Row> = volumes.iter().filter(|volume| kinds.contains(&volume.kind)).cloned().map(Row::Volume).chain(extra).collect();
                    if !listed.is_empty() {
                        rows.push(Row::Heading(heading));
                        rows.extend(listed);
                    }
                };
                group(&mut rows, t!("sidebar.group.drives"), &[VolumeKind::System, VolumeKind::Drive, VolumeKind::Removable], Vec::new());
                group(&mut rows, t!("sidebar.group.cloud"), &[VolumeKind::Cloud], Vec::new());
                let phones = devices::paired().into_iter().map(Row::Device).collect();
                group(&mut rows, t!("sidebar.group.devices"), &[VolumeKind::Phone], phones);
                group(&mut rows, t!("sidebar.group.network"), &[VolumeKind::Network], Vec::new());
            }
            SidebarTab::Tree => {
                if let Some(tree) = &self.tree {
                    rows.extend(tree.rows().into_iter().map(|row| Row::Node(row.path.to_owned(), row.name.to_owned(), row.depth, row.expanded, row.leaf)));
                }
            }
            SidebarTab::Connections => {
                let all = Connections::load().unwrap_or_default();
                for (group, servers) in sc_core::sidebar::servers(&all, &connections::ssh_hosts()) {
                    match group {
                        Group::Top => {}
                        Group::Folder(name) => rows.push(Row::Heading(name)),
                        Group::SshConfig => rows.push(Row::Heading("~/.ssh/config".into())),
                    }
                    rows.extend(servers.into_iter().map(|server| Row::Server(server.address, server.name, server.detail)));
                }
            }
            SidebarTab::Operations => rows.extend(self.transfers.queue.jobs().iter().map(|job| Row::Job(job.id))),
        }
        rows
    }

    /// The section's keys; false for those it leaves to the panels (F9, F10, Alt+letters).
    pub(crate) fn sidebar_key(&mut self, key: &KeyEvent) -> bool {
        let Some(sidebar) = self.sidebar.as_mut() else {
            return false;
        };
        if sidebar.tab == SidebarTab::Operations {
            sidebar.rows = self.transfers.queue.jobs().iter().map(|job| Row::Job(job.id)).collect();
        }
        let Some(sidebar) = self.sidebar.as_mut() else {
            return false;
        };
        let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        let count = sidebar.rows.len();
        let step = |sidebar: &Sidebar, from: usize, by: isize| {
            let mut at = from as isize;
            loop {
                at += by;
                if at < 0 || at >= count as isize {
                    return from;
                }
                if sidebar.rows[at as usize].takes_cursor() {
                    return at as usize;
                }
            }
        };
        let page = sidebar.area.height.max(2) as isize - 1;
        match key.code {
            KeyCode::Esc => self.sidebar = None,
            KeyCode::Tab if plain => {
                self.sidebar = None;
                self.active = 1 - self.active;
            }
            KeyCode::Up if plain => sidebar.at = step(sidebar, sidebar.at, -1),
            KeyCode::Down if plain => sidebar.at = step(sidebar, sidebar.at, 1),
            KeyCode::PageUp if plain => sidebar.at = (0..page).fold(sidebar.at, |at, _| step(sidebar, at, -1)),
            KeyCode::PageDown if plain => sidebar.at = (0..page).fold(sidebar.at, |at, _| step(sidebar, at, 1)),
            KeyCode::Home if plain => sidebar.at = sidebar.rows.iter().position(Row::takes_cursor).unwrap_or(0),
            KeyCode::End if plain => sidebar.at = sidebar.rows.iter().rposition(Row::takes_cursor).unwrap_or(0),
            KeyCode::Enter if plain => self.sidebar_open(),
            KeyCode::Right | KeyCode::Char('+') if plain => self.sidebar_fold(Some(true)),
            KeyCode::Left | KeyCode::Char('-') if plain => self.sidebar_fold(Some(false)),
            KeyCode::Delete | KeyCode::F(8) if sidebar.tab == SidebarTab::Operations => {
                if let Some(Row::Job(id)) = sidebar.rows.get(sidebar.at) {
                    self.transfers.queue.cancel(*id);
                }
            }
            _ => return false,
        }
        true
    }

    /// The tree: Right opens a folder, Left closes it (or goes to its parent); none: either.
    fn sidebar_fold(&mut self, open: Option<bool>) {
        let Some(sidebar) = self.sidebar.as_mut() else { return };
        let Some(Row::Node(path, _, depth, expanded, leaf)) = sidebar.rows.get(sidebar.at).cloned() else {
            return;
        };
        let Some(tree) = self.tree.as_mut() else { return };
        match open {
            Some(false) if !expanded && depth > 0 => {
                // Closed already: its parent.
                let parent = sidebar.rows[..sidebar.at].iter().rposition(|row| matches!(row, Row::Node(_, _, d, ..) if *d < depth));
                if let Some(parent) = parent {
                    sidebar.at = parent;
                }
                return;
            }
            Some(want) if want == expanded || (want && leaf) => return,
            _ => tree.toggle(&path),
        }
        sidebar.rows = tree.rows().into_iter().map(|row| Row::Node(row.path.to_owned(), row.name.to_owned(), row.depth, row.expanded, row.leaf)).collect();
    }

    /// Enter: the row's place in its panel, which shows the files again.
    fn sidebar_open(&mut self) {
        let Some(sidebar) = self.sidebar.as_ref() else { return };
        let (side, row) = (sidebar.side, sidebar.rows.get(sidebar.at).cloned());
        let go_local = move |app: &mut App, path: PathBuf| {
            app.navigate_on(side, move |panel| match panel.remote() {
                Some(_) => panel.disconnect(path),
                None => panel.go_to_folder(path),
            })
        };
        match row {
            Some(Row::Folder(path, _) | Row::Node(path, ..)) => {
                self.sidebar = None;
                go_local(self, path);
            }
            Some(Row::Volume(volume)) => {
                self.sidebar = None;
                self.active = side;
                self.open_volume(side, volume);
            }
            Some(Row::Device(device)) if device.browsable => {
                self.sidebar = None;
                self.busy = Some(t!("sidebar.device.opening", name = device.name));
                self.background(move || {
                    let mounted = devices::mount(&device.id);
                    Box::new(move |app: &mut App| {
                        app.busy = None;
                        match mounted.map(|folders| folders.into_iter().next()) {
                            Ok(Some((path, _))) => go_local(app, path),
                            Ok(None) => {}
                            Err(err) => app.say(format!("{}: {err}", device.name), true),
                        }
                    })
                });
            }
            Some(Row::Server(address, ..)) => {
                self.sidebar = None;
                self.active = side;
                self.connect(address);
            }
            _ => {}
        }
    }

    /// A click opens its row.
    pub(crate) fn sidebar_click(&mut self, column: u16, row: u16) -> bool {
        let Some(sidebar) = self.sidebar.as_mut() else {
            return false;
        };
        if !sidebar.area.contains(ratatui::layout::Position::new(column, row)) {
            return false;
        }
        let at = sidebar.top + (row - sidebar.area.y) as usize;
        if sidebar.rows.get(at).is_some_and(Row::takes_cursor) {
            sidebar.at = at;
            self.sidebar_open();
        }
        true
    }
}

/// The section in a panel's frame; gives where its rows are.
pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App) -> Rect {
    if let Some(sidebar) = app.sidebar.as_mut()
        && sidebar.tab == SidebarTab::Operations
    {
        sidebar.rows = app.transfers.queue.jobs().iter().map(|job| Row::Job(job.id)).collect();
    }
    let jobs = app.transfers.queue.jobs();
    let Some(sidebar) = app.sidebar.as_mut() else {
        return Rect::default();
    };
    let room = area.width as usize;
    let height = area.height.saturating_sub(1) as usize;
    sidebar.at = sidebar.at.min(sidebar.rows.len().saturating_sub(1));
    if sidebar.at < sidebar.top {
        sidebar.top = sidebar.at;
    } else if height > 0 && sidebar.at >= sidebar.top + height {
        sidebar.top = sidebar.at + 1 - height;
    }
    let empty = match sidebar.tab {
        SidebarTab::Connections => t!("scmd.places.empty"),
        SidebarTab::Operations => t!("operations.empty"),
        _ => String::new(),
    };
    if sidebar.rows.is_empty() {
        buf.set_string(area.x, area.y, fit(&empty, room), skin().panel);
    }
    for (line, row) in sidebar.rows.iter().enumerate().skip(sidebar.top).take(height) {
        let y = area.y + (line - sidebar.top) as u16;
        let cursor = line == sidebar.at;
        let text = match row {
            Row::Heading(name) => format!("{name}:"),
            Row::Folder(path, name) => format!("  {name}   {}", tilde(&path.to_string_lossy())),
            Row::Volume(volume) => match &volume.path {
                Some(path) => format!("  {}   {}", volume.name, tilde(&path.to_string_lossy())),
                None => format!("  {}", volume.name),
            },
            Row::Device(device) => match (device.reachable, device.browsable) {
                (false, _) => format!("  {}   {}", device.name, t!("sidebar.device.not_connected")),
                (true, false) => format!("  {}   {}", device.name, t!("sidebar.device.no_files")),
                (true, true) => format!("  {}", device.name),
            },
            Row::Server(_, name, detail) => format!("  {name}   {detail}"),
            Row::Node(_, name, depth, expanded, leaf) => {
                let mark = match (leaf, expanded) {
                    (true, _) => ' ',
                    (false, true) => '▾',
                    (false, false) => '▸',
                };
                format!("{}{mark} {name}", "  ".repeat(*depth))
            }
            Row::Job(id) => match jobs.iter().find(|job| job.id == *id) {
                Some(job) => format!("{} · {}", job.title, crate::ops::state(job)),
                None => String::new(),
            },
        };
        let style = match (row, cursor) {
            (Row::Heading(_), _) => skin().header,
            (_, true) => skin().selected,
            _ => skin().panel,
        };
        buf.set_string(area.x, y, fit(&text, room), style);
    }
    let keys = match sidebar.tab {
        SidebarTab::Tree => t!("scmd.sidebar.tree_keys"),
        SidebarTab::Operations => t!("scmd.jobs.keys"),
        _ => t!("scmd.list.keys"),
    };
    buf.set_string(area.x, area.bottom().saturating_sub(1), fit(&keys, room), skin().panel);
    sidebar.area = Rect::new(area.x, area.y, area.width, height as u16);
    sidebar.area
}

/// The section's name, for the panel's top border.
pub fn title(tab: SidebarTab) -> String {
    match tab {
        SidebarTab::Places => t!("sidebar.section.places"),
        SidebarTab::Tree => t!("sidebar.section.folders"),
        SidebarTab::Connections => t!("sidebar.section.connections"),
        SidebarTab::Operations => t!("sidebar.section.operations"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn folders_open_in_the_panels_place_and_enter_goes_there() {
        let root = std::env::temp_dir().join(format!("sc-tui-sidebar-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/inner")).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a")].into_iter());
        app.command(sc_core::menu::Command::SidebarTree);
        assert!(app.sidebar.as_ref().is_some_and(|sidebar| sidebar.tab == SidebarTab::Tree && sidebar.side == 0));
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        app.key(key(KeyCode::Right));
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Enter));
        assert!(app.sidebar.is_none(), "back to the files");
        assert_eq!(app.panel().folder(), root.join("a/inner"));
        app.command(sc_core::menu::Command::SidebarPlaces);
        app.key(key(KeyCode::Esc));
        assert!(app.sidebar.is_none(), "Esc");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
