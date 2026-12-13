//! Sidebar sections in the active panel's place; Enter goes there, Esc back to the files.

use std::path::PathBuf;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use sc_core::remote::connections::{self, Connection, Connections};
use sc_core::remote::{Address, Scheme};
use sc_core::sidebar::{FolderTree, Group, SidebarTab};
use sc_core::system::devices::{self, Device, Volume, VolumeKind};
use sc_core::t;
use unicode_width::UnicodeWidthStr;

use crate::dialog::{Choice, Chooser, Form, List};
use crate::skin::skin;
use crate::{App, Purpose};
use crate::ui::{fit, tilde};

/// A line of a section.
#[derive(Clone)]
enum Row {
    Heading(String),
    Folder(PathBuf, String),
    Volume(Volume),
    Device(Device),
    /// Its address, name and detail, and its place among the saved (none: ~/.ssh/config's).
    Server(Address, String, String, Option<usize>),
    /// The tree's: its path, name, depth, open, and without subfolders.
    Node(PathBuf, String, usize, bool, bool),
    Job(u64),
}

impl Row {
    fn takes_cursor(&self) -> bool {
        !matches!(self, Row::Heading(_))
    }
}

/// Asked about saved connections.
pub enum Asked {
    /// New (none) or a saved one as shown, and it as typed: its protocol and folder kept.
    Edit(Option<Connection>, Connection),
    /// As shown.
    Delete(Connection),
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
                    rows.extend(servers.into_iter().map(|server| Row::Server(server.address, server.name, server.detail, server.saved)));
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
            // Plain keys only: Ctrl+Shift+F5…F8 open the sections.
            KeyCode::Delete | KeyCode::F(8) if plain && sidebar.tab == SidebarTab::Operations => {
                if let Some(Row::Job(id)) = sidebar.rows.get(sidebar.at) {
                    self.transfers.queue.cancel(*id);
                }
            }
            KeyCode::Char('p' | 'P') if plain && sidebar.tab == SidebarTab::Operations => {
                if let Some(Row::Job(id)) = sidebar.rows.get(sidebar.at)
                    && let Some(job) = self.transfers.queue.jobs().into_iter().find(|job| job.id == *id)
                {
                    self.transfers.queue.pause(job.id, !job.paused);
                }
            }
            KeyCode::F(7) | KeyCode::Insert if plain && sidebar.tab == SidebarTab::Connections => self.new_connection(),
            KeyCode::F(4) if plain && sidebar.tab == SidebarTab::Connections => self.edit_connection(),
            KeyCode::Delete | KeyCode::F(8) if plain && sidebar.tab == SidebarTab::Connections => self.ask_delete_connection(),
            // Blank on the key bar here, not the hidden panel's.
            KeyCode::F(2 | 3 | 5 | 6) if plain && sidebar.tab == SidebarTab::Connections => {}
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
    /// The saved connection at the cursor, found by its name and address: the window may have changed the list since.
    fn picked_connection(&self) -> Option<Connection> {
        let sidebar = self.sidebar.as_ref()?;
        let Some(Row::Server(address, name, _, Some(_))) = sidebar.rows.get(sidebar.at) else { return None };
        Connections::load().ok()?.saved.into_iter().find(|connection| connection.name == *name && connection.address() == *address)
    }

    /// F7: its protocol first, as each names its fields its own way; in the folder at the cursor.
    fn new_connection(&mut self) {
        let folder = self.picked_connection().and_then(|connection| connection.folder);
        let items = Scheme::ALL.iter().map(|scheme| scheme.label().to_owned()).collect();
        let title = t!("connections.new").trim_end_matches(['.', '…']).to_owned();
        self.chooser = Some(Chooser { title, items, at: 0, checked: None, keys: t!("scmd.list.keys"), list: List::Protocols(folder) });
    }

    pub(crate) fn chose_protocol(&mut self, choice: Choice) {
        match choice {
            Choice::Cancel => self.chooser = None,
            Choice::Pick(ix) => {
                let Some(Chooser { list: List::Protocols(folder), .. }) = self.chooser.take() else { return };
                if let Some(&scheme) = Scheme::ALL.get(ix) {
                    self.connection_form(None, Connection { scheme, folder, ..Connection::default() });
                }
            }
            _ => {}
        }
    }

    /// F4: the saved connection at the cursor; ~/.ssh/config's hosts are edited there.
    fn edit_connection(&mut self) {
        match self.picked_connection() {
            Some(connection) => self.connection_form(Some(connection.clone()), connection),
            None => self.say(t!("connections.ssh_config.read_only"), false),
        }
    }

    /// Its fields as its protocol names them; the password is asked when connecting.
    fn connection_form(&mut self, was: Option<Connection>, connection: Connection) {
        let names = match connection.scheme {
            Scheme::S3 => ["name", "endpoint", "port", "access_key", "bucket"],
            Scheme::B2 => ["name", "server", "port", "key_id", "bucket"],
            Scheme::Swift => ["name", "server", "port", "user", "container"],
            _ => ["name", "server", "port", "user", "start_folder"],
        };
        let label = |at: usize| sc_core::l10n::tr(&format!("connections.field.{}", names[at]));
        let port = connection.port.map(|port| port.to_string()).unwrap_or_default();
        let values = [connection.name.as_str(), &connection.host, &port, connection.user.as_deref().unwrap_or(""), connection.path.as_deref().unwrap_or("")];
        let title = format!("{} › {}", t!("connections.dialog.title"), connection.scheme.label());
        let mut form = (0..5).fold(Form::new(title), |form, at| form.text(&label(at), values[at], Vec::new()));
        if connection.scheme == Scheme::S3 {
            form = form.text(&t!("connections.field.region"), connection.region.as_deref().unwrap_or(""), Vec::new());
        }
        self.form = Some((form, Purpose::Connection(Asked::Edit(was, connection))));
    }

    /// F8: the saved connection at the cursor, once asked.
    fn ask_delete_connection(&mut self) {
        let Some(connection) = self.picked_connection() else { return };
        let delete = t!("connections.delete");
        let form = Form::new(delete.clone()).note(&t!("scmd.connections.delete_confirm", name = connection.name)).buttons(vec![delete, t!("alert.cancel")]);
        self.form = Some((form, Purpose::Connection(Asked::Delete(connection))));
    }

    pub(crate) fn connection_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        let changed = match asked {
            Asked::Edit(was, mut connection) if ok => {
                let value = |at: usize| form.value(at).trim().to_owned();
                let some = |text: String| (!text.is_empty()).then_some(text);
                let port = value(2);
                let port = match port.parse() {
                    _ if port.is_empty() => Ok(None),
                    Ok(port) => Ok(Some(port)),
                    Err(_) => Err(t!("connections.error.port", text = port)),
                };
                (connection.name, connection.host, connection.user, connection.path) = (value(0), value(1), some(value(3)), some(value(4)));
                if connection.scheme == Scheme::S3 {
                    connection.region = some(value(5));
                }
                // Asked again with what was typed.
                let wrong = if connection.host.is_empty() { Some(t!("connections.error.no_server")) } else { port.clone().err() };
                if let Some(wrong) = wrong {
                    self.connection_form(was, connection);
                    return self.say(wrong, true);
                }
                connection.port = port.ok().flatten();
                Connections::load().and_then(|mut all| {
                    all.put(was.as_ref(), connection);
                    all.save()
                })
            }
            Asked::Delete(shown) if ok && form.button() == 0 => Connections::load().and_then(|mut all| {
                if let Some(gone) = all.take(&shown) {
                    connections::forget_password(&all.saved, &gone);
                }
                all.save()
            }),
            _ => return,
        };
        if let Err(err) = changed {
            self.say(err.to_string(), true);
        }
        let rows = self.section_rows(SidebarTab::Connections);
        if let Some(sidebar) = self.sidebar.as_mut().filter(|sidebar| sidebar.tab == SidebarTab::Connections) {
            let at = (sidebar.at..rows.len()).find(|&at| rows[at].takes_cursor());
            sidebar.at = at.or_else(|| rows.iter().rposition(Row::takes_cursor)).unwrap_or(0);
            sidebar.rows = rows;
        }
    }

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
    // Under the list, as a panel's: a line, then the keys (Connections' F-keys are on the key bar).
    let height = area.height.saturating_sub(2) as usize;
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
            Row::Server(_, name, detail, _) => format!("  {name}   {detail}"),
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
    if area.height > 2 && area.x > 0 {
        let [horiz, left, right, _] = skin().split;
        let line = area.bottom() - 2;
        buf.set_string(area.x - 1, line, left, skin().panel);
        buf.set_string(area.right(), line, right, skin().panel);
        (area.x..area.right()).for_each(|x| buf.set_string(x, line, horiz, skin().panel));
    }
    // Esc's at the right corner, the rest at the left.
    let footer = area.bottom().saturating_sub(1);
    let (rest, last) = keys.rsplit_once("  ").unwrap_or(("", &keys));
    let rest = rest.trim_end();
    match rest.width() + 1 + last.width() <= room && !rest.is_empty() {
        true => {
            keys_line(buf, area.x, footer, rest);
            keys_line(buf, area.right() - last.width() as u16, footer, last);
        }
        false => {
            buf.set_string(area.x, footer, fit(&keys, room), skin().panel);
        }
    }
    sidebar.area = Rect::new(area.x, area.y, area.width, height as u16);
    sidebar.area
}

/// `Enter Open  Esc Close`: each key in the headings' colour, what it does in the panel's.
pub(crate) fn keys_line(buf: &mut Buffer, x: u16, y: u16, text: &str) {
    let mut at = x;
    for part in text.split("  ") {
        let (key, what) = part.split_once(' ').unwrap_or((part, ""));
        buf.set_string(at, y, key, skin().header);
        buf.set_string(at + key.width() as u16 + 1, y, what, skin().panel);
        at += (part.width() + 2) as u16;
    }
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
    fn connections_are_made_changed_and_asked_before_going() {
        let mut app = App::new(Settings::default(), &Session::default(), [std::env::temp_dir()].into_iter());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let typed = |app: &mut App, text: &str| text.chars().for_each(|c| app.key(key(KeyCode::Char(c))));
        let saved = || Connections::load().unwrap().saved;
        app.command(sc_core::menu::Command::SidebarConnections);
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, &mut app)).unwrap();
        let bar: String = (0..100).map(|x| terminal.backend().buffer()[(x, 19)].symbol().to_owned()).collect();
        assert!(bar.contains("4Edit") && bar.contains("7New") && bar.contains("8Delete") && !bar.contains("Copy"), "{bar}");
        app.key(key(KeyCode::F(5)));
        assert!(app.form.is_none() && app.chooser.is_none(), "F5 blank here");
        app.key(key(KeyCode::F(7)));
        assert!(matches!(app.chooser.as_ref().map(|chooser| &chooser.list), Some(List::Protocols(None))), "its protocol first");
        app.key(key(KeyCode::Enter));
        typed(&mut app, "nas");
        app.key(key(KeyCode::Tab));
        typed(&mut app, "nas.local");
        app.key(key(KeyCode::Enter));
        let ix = saved().iter().position(|connection| connection.name == "nas").expect("saved");
        assert_eq!((saved()[ix].scheme, saved()[ix].host.as_str()), (Scheme::Sftp, "nas.local"));
        let sidebar = app.sidebar.as_mut().unwrap();
        sidebar.at = sidebar.rows.iter().position(|row| matches!(row, Row::Server(.., Some(at)) if *at == ix)).expect("listed");
        app.key(key(KeyCode::F(4)));
        typed(&mut app, "2");
        app.key(key(KeyCode::Enter));
        assert_eq!(saved()[ix].name, "nas2", "changed in its place");
        app.key(key(KeyCode::F(8)));
        assert!(matches!(&app.form, Some((_, Purpose::Connection(Asked::Delete(gone)))) if gone.name == "nas2"), "asked first");
        app.key(key(KeyCode::Esc));
        assert!(saved().iter().any(|connection| connection.name == "nas2"), "kept when not confirmed");
        // The sections' own keys pass: Ctrl+Shift+F5 is Places'.
        app.key(KeyEvent::new(KeyCode::F(5), KeyModifiers::CONTROL | KeyModifiers::SHIFT));
        assert!(app.sidebar.as_ref().is_some_and(|sidebar| sidebar.tab == SidebarTab::Places), "to Places");
    }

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
