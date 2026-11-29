//! Synchronize Dirs: the two panels' folders compared (which files, in
//! subfolders, by content, the dates ignored, the right made the left's
//! copy), then what differs listed over the panels with what to do about each;
//! Space and the arrows change it, = shows the equal too, Enter synchronizes
//! in the queue after asking, Esc closes.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use sc_core::ops::sync_dirs::{self, Action, Item, Options, Root, Side, State};
use sc_core::{human_size, t};

use crate::dialog::Form;
use crate::skin::skin;
use crate::ui::{clip, fit, tilde};
use crate::{App, Purpose};

pub struct SyncView {
    left: Root,
    right: Root,
    items: Vec<Item>,
    /// The equal shown too.
    equal: bool,
    /// The cursor, among those shown.
    at: usize,
    top: usize,
    page: usize,
}

impl SyncView {
    fn shown(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&ix| self.equal || self.items[ix].state != State::Equal).collect()
    }
}

/// A side's size and time, or blank where it has none.
fn side_text(side: &Option<Side>, width: usize) -> String {
    match side {
        Some(side) if side.is_dir => fit("<DIR>", width),
        Some(side) => {
            let time = side.modified.map(sc_core::dates::date_time).unwrap_or_default();
            clip(&format!("{:>10} {time}", sc_core::grouped(side.size)), width)
        }
        None => " ".repeat(width),
    }
}

fn arrow(item: &Item) -> &'static str {
    match (item.action, item.state) {
        (Action::ToRight, _) => " → ",
        (Action::ToLeft, _) => " ← ",
        (Action::DeleteLeft, _) => "×  ",
        (Action::DeleteRight, _) => "  ×",
        (Action::Nothing, State::Equal) => " = ",
        (Action::Nothing, _) => " ≠ ",
    }
}

impl App {
    pub(crate) fn ask_sync(&mut self) {
        let usable = |ix: usize| {
            let panel = self.sides[ix].tabs.current();
            !panel.in_archive() && !panel.is_found()
        };
        if !usable(0) || !usable(1) {
            return self.say(t!("sync.error.no_folders"), true);
        }
        let options = Options::default();
        let form = Form::new(t!("sync.title"))
            .text(&t!("sync.mask.label"), "*", Vec::new())
            .check(&t!("sync.option.subfolders"), options.subfolders)
            .check(&t!("sync.option.by_content"), options.by_content)
            .check(&t!("sync.option.ignore_date"), options.ignore_date)
            .check(&t!("sync.option.asymmetric"), options.asymmetric);
        self.form = Some((form, Purpose::Tool(crate::tools::Asked::Sync)));
    }

    pub(crate) fn sync_compare(&mut self, form: &Form) {
        let options = Options { subfolders: form.checked(1), by_content: form.checked(2), ignore_date: form.checked(3), asymmetric: form.checked(4) };
        let mask = form.value(0).trim().to_owned();
        let root = |app: &App, ix: usize| {
            let panel = app.sides[ix].tabs.current();
            Root::new(panel.fs(), panel.remote().cloned(), panel.folder().to_owned())
        };
        let (left, right) = (root(self, 0), root(self, 1));
        let folder = Arc::new(Mutex::new(String::new()));
        self.busy = Some(t!("sync.status.comparing", folder = ""));
        self.sync_folder = Some(folder.clone());
        self.background(move || {
            let compared = sync_dirs::compare(&left, &right, options, &mask, &AtomicBool::new(false), &mut |at| {
                *folder.lock().unwrap_or_else(|err| err.into_inner()) = at.display().to_string();
            });
            Box::new(move |app: &mut App| {
                app.busy = None;
                app.sync_folder = None;
                match compared {
                    Ok(items) if items.is_empty() => app.say(t!("sync.status.both_empty"), false),
                    Ok(items) => app.sync = Some(SyncView { left, right, items, equal: false, at: 0, top: 0, page: 1 }),
                    Err(err) => app.say(t!("sync.error.compare", err = err), true),
                }
            })
        });
    }

    /// While it compares: the folder it is in.
    pub(crate) fn sync_status(&self) -> Option<String> {
        let folder = self.sync_folder.as_ref()?.lock().unwrap_or_else(|err| err.into_inner()).clone();
        Some(t!("sync.status.comparing", folder = tilde(&folder)))
    }

    pub(crate) fn sync_key(&mut self, key: &KeyEvent) {
        let Some(view) = self.sync.as_mut() else { return };
        let shown = view.shown();
        let last = shown.len().saturating_sub(1);
        let page = view.page.max(1);
        let current = shown.get(view.at.min(last)).copied();
        let mut set = |want: Option<Action>| {
            let Some(ix) = current else { return };
            let item = &mut view.items[ix];
            let choices = item.choices();
            item.action = match want {
                Some(action) if choices.contains(&action) => action,
                Some(_) => return,
                None => choices[(choices.iter().position(|action| *action == item.action).map_or(0, |at| at + 1)) % choices.len()],
            };
        };
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => self.sync = None,
            KeyCode::Char(' ') => set(None),
            KeyCode::Right => set(Some(Action::ToRight)),
            KeyCode::Left => set(Some(Action::ToLeft)),
            KeyCode::Delete => set(Some(Action::Nothing)),
            KeyCode::Up => view.at = view.at.saturating_sub(1),
            KeyCode::Down => view.at = (view.at + 1).min(last),
            KeyCode::PageUp => view.at = view.at.saturating_sub(page),
            KeyCode::PageDown => view.at = (view.at + page).min(last),
            KeyCode::Home => view.at = 0,
            KeyCode::End => view.at = last,
            KeyCode::Char('=') => {
                view.equal = !view.equal;
                view.at = 0;
            }
            KeyCode::Enter | KeyCode::F(5) => self.ask_synchronize(),
            _ => {}
        }
    }

    /// What it does, counted, asked first.
    fn ask_synchronize(&mut self) {
        let Some(view) = &self.sync else { return };
        let count = |action: Action| view.items.iter().filter(|item| item.action == action).count();
        let bytes = |action: Action, side: fn(&Item) -> &Option<Side>| -> u64 {
            view.items.iter().filter(|item| item.action == action).filter_map(|item| side(item).as_ref()).filter(|side| !side.is_dir).map(|side| side.size).sum()
        };
        let (right, left, gone_left, gone_right) = (count(Action::ToRight), count(Action::ToLeft), count(Action::DeleteLeft), count(Action::DeleteRight));
        if right + left + gone_left + gone_right == 0 {
            return;
        }
        let mut lines = Vec::new();
        if right > 0 {
            lines.push(t!("sync.confirm.copy_right", count = right, size = human_size(bytes(Action::ToRight, |item| &item.left))));
        }
        if left > 0 {
            lines.push(t!("sync.confirm.copy_left", count = left, size = human_size(bytes(Action::ToLeft, |item| &item.right))));
        }
        if gone_left > 0 {
            lines.push(t!("sync.confirm.delete_left", count = gone_left));
        }
        if gone_right > 0 {
            lines.push(t!("sync.confirm.delete_right", count = gone_right));
        }
        let trash = if gone_left + gone_right > 0 { "yes" } else { "no" };
        let text = t!("sync.confirm.text", actions = lines.join(", "), trash = trash);
        let form = Form::new(t!("sync.confirm.title")).note(&text).buttons(vec![t!("sync.confirm.ok"), t!("alert.cancel")]);
        self.form = Some((form, Purpose::Tool(crate::tools::Asked::Synchronize)));
    }

    pub(crate) fn synchronize(&mut self) {
        let Some(view) = self.sync.take() else { return };
        self.transfers.queue.push_task(sync_dirs::synchronize(view.left, view.right, view.items));
    }
}

pub fn draw(frame: &mut Frame, view: &mut SyncView) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    buf.set_style(area, skin().panel);
    let width = area.width as usize;
    let sides = 28.min(width / 3);
    let name = width.saturating_sub(sides * 2 + 3);
    let place = |root: &Root| sync_dirs::place(root);
    buf.set_string(area.x, area.y, clip(&format!(" {} ↔ {}", tilde(&place(&view.left)), tilde(&place(&view.right))), width), skin().header);
    let rows = area.height.saturating_sub(2) as usize;
    view.page = rows;
    let shown = view.shown();
    view.at = view.at.min(shown.len().saturating_sub(1));
    if view.at < view.top {
        view.top = view.at;
    } else if rows > 0 && view.at >= view.top + rows {
        view.top = view.at + 1 - rows;
    }
    for (row, &ix) in shown.iter().skip(view.top).take(rows).enumerate() {
        let item = &view.items[ix];
        let cursor = view.top + row == view.at;
        let style = if cursor { skin().selected } else { skin().panel };
        let line = format!("{}{}{}{}", fit(&item.path.display().to_string(), name), side_text(&item.left, sides), arrow(item), side_text(&item.right, sides));
        buf.set_string(area.x, area.y + 1 + row as u16, clip(&line, width), style);
    }
    let count = |action: Action| view.items.iter().filter(|item| item.action == action).count();
    let equal = view.items.iter().filter(|item| item.state == State::Equal).count();
    let alone = view.items.iter().filter(|item| item.action == Action::Nothing && item.state != State::Equal).count();
    let counts = t!("sync.status.counts", right = count(Action::ToRight), left = count(Action::ToLeft), delete = count(Action::DeleteLeft) + count(Action::DeleteRight), equal = equal, alone = alone);
    let foot = format!("{counts}   {}", t!("scmd.sync.keys"));
    buf.set_string(area.x, area.bottom().saturating_sub(1), clip(&foot, width), Style::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn copies_what_only_the_left_has_to_the_right() {
        let root = std::env::temp_dir().join(format!("sc-tui-sync-dirs-{}", std::process::id()));
        std::fs::create_dir_all(root.join("l")).unwrap();
        std::fs::create_dir_all(root.join("r")).unwrap();
        std::fs::write(root.join("l/only.txt"), "left").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("l"), root.join("r")].into_iter());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        app.command(sc_core::menu::Command::SynchronizeDirs);
        app.key(key(KeyCode::Enter));
        for _ in 0..100 {
            if let Ok(done) = app.done.1.recv_timeout(std::time::Duration::from_millis(20)) {
                done(&mut app);
                break;
            }
        }
        assert!(app.sync.as_ref().is_some_and(|view| view.items.len() == 1 && view.items[0].action == Action::ToRight));
        app.key(key(KeyCode::Enter));
        app.key(key(KeyCode::Enter));
        crate::ops::tests::settle(&mut app);
        assert_eq!(std::fs::read_to_string(root.join("r/only.txt")).unwrap(), "left");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
