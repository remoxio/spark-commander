//! Drawing in mc's colors, from the terminal's palette so its theme decides, or a skin's.

use sc_core::t;
use sc_core::{Entry, Panel, archive};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, Clear, Paragraph, Widget, Wrap};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::App;
use crate::skin::skin;

/// The function keys: the panels', or the sidebar's Connections'.
fn keys(app: &App) -> [String; 10] {
    if app.sidebar.as_ref().is_some_and(|sidebar| sidebar.tab == sc_core::sidebar::SidebarTab::Connections) {
        let none = String::new;
        let [help, edit, new, delete, menu, quit] = ["help", "edit", "new", "delete", "menu", "quit"].map(|key| sc_core::l10n::tr(&format!("scmd.key_bar.{key}")));
        return [help, none(), none(), edit, none(), none(), new, delete, menu, quit];
    }
    use sc_core::menu::Command::*;
    let (here, there) = (app.sides[app.active].tabs.current(), app.sides[1 - app.active].tabs.current());
    // What does nothing here is left blank, as the Connections' keys.
    let shown = |command, label: String| if here.allows(command, there) { label } else { String::new() };
    [
        t!("scmd.key_bar.help"),
        shown(RenameInPlace, sc_core::menu::button_label(RenameInPlace)),
        t!("scmd.key_bar.view"),
        shown(Edit, t!("scmd.key_bar.edit")),
        shown(Copy, t!("scmd.key_bar.copy")),
        shown(Move, t!("scmd.key_bar.move")),
        shown(NewFolder, t!("scmd.key_bar.mkdir")),
        shown(Delete, t!("scmd.key_bar.delete")),
        t!("scmd.key_bar.menu"),
        t!("scmd.key_bar.quit"),
    ]
}

/// Where the last frame put what the mouse can hit.
#[derive(Default)]
pub struct Places {
    /// Each side's file rows.
    pub rows: [Rect; 2],
    /// Each side's tab labels.
    pub tabs: [Vec<Rect>; 2],
    pub keys: Rect,
    /// Brief: each side's column width and columns; none in Full.
    pub brief: [(u16, u16); 2],
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.places.keys = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
    let caret = app.form.is_none() && app.message.is_none();
    match (app.editor.as_mut(), app.viewer.as_mut()) {
        (Some(editor), _) => {
            crate::editor::draw(frame, editor, caret);
            app.menus.hidden();
        }
        (None, Some(viewer)) => {
            crate::viewer::draw(frame, viewer);
            app.menus.hidden();
        }
        (None, None) if let Some(view) = app.sync.as_mut() => {
            crate::sync::draw(frame, view);
            app.menus.hidden();
        }
        (None, None) if let Some(view) = app.compare.as_mut() => {
            crate::compare::draw(frame, view);
            app.menus.hidden();
        }
        (None, None) => draw_panels(frame, app),
    }
    crate::ops::draw_jobs(frame, app);
    crate::palette::draw(frame, app);
    if let Some(chooser) = &app.chooser {
        chooser.draw(frame);
    }
    if let Some((form, _)) = &app.form {
        form.draw(frame);
    }
    if let Some(message) = &app.message {
        dialog(frame, &message.text, message.error);
    }
}

fn draw_panels(frame: &mut Frame, app: &mut App) {
    let key_bar_shown = app.settings.button_bar.0;
    let [menu, panels, command, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(u16::from(key_bar_shown)),
    ])
    .areas(frame.area());
    let halves: [Rect; 2] = match app.vertical {
        true => Layout::vertical([Constraint::Fill(1); 2]).areas(panels),
        false => Layout::horizontal([Constraint::Fill(1); 2]).areas(panels),
    };
    let buf = frame.buffer_mut();
    for (side, area) in halves.into_iter().enumerate() {
        app.places.rows[side] = panel(buf, area, app, side);
    }
    app.places.keys = keys;
    if key_bar_shown {
        key_bar(buf, keys, &self::keys(app));
    }
    command_line(frame, command, app);
    let screen = frame.area();
    app.menus.draw(frame.buffer_mut(), menu, screen);
}

/// One side; gives the area of its file rows.
fn panel(buf: &mut Buffer, area: Rect, app: &mut App, ix: usize) -> Rect {
    let active = ix == app.active;
    let tabs_shown = app.sides[ix].tabs.panels().len() > 1 || app.settings.tab_header_always.0;
    let skin = skin();
    Block::bordered().border_set(skin.frame).style(skin.panel).render(area, buf);
    let inner = area.inner(ratatui::layout::Margin::new(1, 1));
    if inner.height < 4 || inner.width < 10 {
        return Rect::default();
    }
    let side = &app.sides[ix];
    let panel = side.tabs.current();
    // Quick View in the other panel's place.
    if app.quick_view && ix != app.active {
        buf.set_string(area.x + 2, area.y, format!(" {} ", sc_core::menu::name(sc_core::menu::Command::QuickViewPanel)), skin.panel);
        app.places.tabs[ix] = Vec::new();
        crate::preview::draw(buf, inner, app);
        return Rect::default();
    }
    // A sidebar section in the panel's place, its name on the border.
    if let Some(tab) = app.sidebar.as_ref().filter(|sidebar| sidebar.side == ix).map(|sidebar| sidebar.tab) {
        let title_style = if active { skin.selected } else { skin.panel };
        buf.set_string(area.x + 2, area.y, format!(" {} ", crate::sidebar::title(tab)), title_style);
        app.places.tabs[ix] = Vec::new();
        crate::sidebar::draw(buf, inner, app);
        return Rect::default();
    }
    // The location on the top border, its end kept when long.
    let title = format!(" {} ", tilde(&panel.location()));
    let title = tail(&title, (area.width as usize).saturating_sub(4));
    let title_style = if active { skin.selected } else { skin.panel };
    buf.set_string(area.x + 2, area.y, title, title_style);

    let mut y = inner.y;
    app.places.tabs[ix] = match tabs_shown {
        true => tab_strip(buf, Rect::new(inner.x, y, inner.width, 1), app, ix),
        false => Vec::new(),
    };
    y += tabs_shown as u16;
    let brief = panel.view() == sc_core::View::Brief;
    let columns = match brief {
        true => Columns::brief(inner.width),
        false => Columns::new(inner.width),
    };
    columns.header(buf, inner.x, y);
    y += 1;
    let status_y = inner.bottom() - 1;
    let rows = Rect::new(inner.x, y, inner.width, status_y - 1 - y);
    // The separator above the status line, joined to the column lines.
    let line = status_y - 1;
    let [horiz, left, right, joint] = skin.split;
    buf.set_string(area.x, line, left, skin.panel);
    buf.set_string(area.right() - 1, line, right, skin.panel);
    for x in inner.x..inner.right() {
        let joins = columns.lines.iter().any(|&at| inner.x + at == x);
        buf.set_string(x, line, if joins { joint } else { horiz }, skin.panel);
    }

    let quick = app.quick_search.clone().filter(|_| ix == app.active);
    let side = &mut app.sides[ix];
    let panel = side.tabs.current();
    app.places.brief[ix] = (0, 0);
    if brief {
        app.places.brief[ix] = brief_rows(buf, rows, side, &columns, active);
        draw_status(buf, Rect::new(inner.x, status_y, inner.width, 1), side, quick.as_deref());
        return rows;
    }
    let visible = rows.height as usize;
    let cursor = panel.cursor();
    if cursor < side.top {
        side.top = cursor;
    } else if visible > 0 && cursor >= side.top + visible {
        side.top = cursor + 1 - visible;
    }
    side.top = side.top.min(panel.entries().len().saturating_sub(visible));
    for row in 0..visible {
        let at = side.top + row;
        let y = rows.y + row as u16;
        let entry = panel.entries().get(at);
        let style = match entry {
            Some(entry) => entry_style(panel, at, entry, active && at == cursor),
            None => skin.panel,
        };
        buf.set_style(Rect::new(rows.x, y, rows.width, 1), style);
        columns.row(buf, rows.x, y, entry.map(|entry| (panel, entry)), style);
    }
    draw_status(buf, Rect::new(inner.x, status_y, inner.width, 1), side, quick.as_deref());
    rows
}

/// The status line; a move reading on shows Esc in the keys' colour, as the sections' footers.
fn draw_status(buf: &mut Buffer, line: Rect, side: &crate::Side, quick: Option<&str>) {
    let (reading, cancel) = (t!("panel.opening.reading"), format!("Esc {}", t!("panel.opening.cancel")));
    if side.pending.is_some() && reading.width() + 2 + cancel.width() <= line.width as usize {
        buf.set_string(line.x, line.y, &reading, skin().panel);
        return crate::sidebar::keys_line(buf, line.right() - cancel.width() as u16, line.y, &cancel);
    }
    // A kept server listing's time at the right corner, the counts cut before it.
    let listed = side.tabs.current().listed_text().filter(|_| quick.is_none());
    let room = listed.as_ref().map_or(line.width as usize, |listed| (line.width as usize).saturating_sub(listed.width() + 2));
    buf.set_string(line.x, line.y, take_width(status(side, quick).chars(), room), skin().panel);
    if let Some(listed) = listed.filter(|listed| listed.width() < line.width as usize) {
        buf.set_string(line.right() - listed.width() as u16, line.y, &listed, skin().panel);
    }
}

/// The panel's counts; what Quick Search has; or that a move reads on and Esc drops it.
fn status(side: &crate::Side, quick: Option<&str>) -> String {
    match (side.pending, quick) {
        (Some(_), _) => format!("{}  Esc {}", t!("panel.opening.reading"), t!("panel.opening.cancel")),
        (None, Some(typed)) => {
            let shown = if typed.is_empty() { t!("panel.quick_search.hint") } else { typed.to_owned() };
            format!("{}: {shown}", sc_core::menu::name(sc_core::menu::Command::QuickSearch))
        }
        (None, None) => {
            // A text search's find: the line it is on, unless files are marked.
            let panel = side.tabs.current();
            let line = panel.entries().get(panel.cursor()).and_then(|entry| panel.found_line(entry));
            match line.filter(|_| !panel.entries().iter().any(|entry| panel.is_marked(entry))) {
                Some((number, text)) => format!("{number}: {text}"),
                None => panel.status_text(),
            }
        }
    }
}

/// Gives where each label is.
fn tab_strip(buf: &mut Buffer, area: Rect, app: &App, ix: usize) -> Vec<Rect> {
    let tabs = &app.sides[ix].tabs;
    let mut x = area.x;
    let mut labels = Vec::new();
    for (n, panel) in tabs.panels().iter().enumerate() {
        let current = n == tabs.active();
        let style = match current {
            true if ix == app.active => skin().selected,
            true => skin().reverse,
            false => skin().panel,
        };
        let label = format!(" {}:{} ", n + 1, panel.title());
        let room = area.right().saturating_sub(x) as usize;
        if room == 0 {
            break;
        }
        let label = fit(&label, room.min(label.width()));
        buf.set_string(x, area.y, &label, style);
        labels.push(Rect::new(x, area.y, label.width() as u16, 1));
        x += label.width() as u16;
    }
    labels
}

fn entry_style(panel: &Panel, at: usize, entry: &Entry, cursor: bool) -> Style {
    let skin = skin();
    let file = match () {
        _ if panel.is_marked(entry) && cursor => skin.mark_selected,
        _ if panel.is_marked(entry) => skin.marked,
        _ if cursor => skin.selected,
        _ if entry.is_dir => skin.panel.patch(skin.directory),
        _ if archive::is_archive(&entry.name) => skin.panel.patch(skin.archive),
        _ if entry.attributes.contains('x') => skin.panel.patch(skin.executable),
        // By the name alone: a TypeScript file is no video.
        _ if sc_core::viewer::media::is_media(std::path::Path::new(&entry.name)) => skin.panel.patch(skin.media),
        _ if is_picture(entry) => skin.panel.patch(skin.picture),
        _ => skin.panel,
    };
    // Duplicates: a line under each set.
    match panel.ends_set(at) {
        true => file.add_modifier(Modifier::UNDERLINED),
        false => file,
    }
}

fn is_picture(entry: &Entry) -> bool {
    let extension = std::path::Path::new(&entry.name).extension().map(|e| e.to_string_lossy().to_lowercase());
    extension.is_some_and(|extension| crate::picture::PICTURES.contains(&extension.as_str()))
}

/// Brief's names in columns a page wide, a column at a time: gives the column width and count.
fn brief_rows(buf: &mut Buffer, rows: Rect, side: &mut crate::Side, columns: &Columns, active: bool) -> (u16, u16) {
    let panel = side.tabs.current();
    let (count, width) = (columns.lines.len() + 1, columns.name);
    let height = rows.height as usize;
    let page = height * count;
    let cursor = panel.cursor();
    if height == 0 {
        return (0, 0);
    }
    // Whole columns scroll.
    if cursor < side.top {
        side.top = cursor / height * height;
    } else if cursor >= side.top + page {
        side.top = (cursor / height + 1).saturating_sub(count) * height;
    }
    for column in 0..count {
        let x = rows.x + (column * (width + 1)) as u16;
        for row in 0..height {
            let at = side.top + column * height + row;
            let y = rows.y + row as u16;
            let entry = panel.entries().get(at);
            let style = match entry {
                Some(entry) => entry_style(panel, at, entry, active && at == cursor),
                None => skin().panel,
            };
            let name = entry.map(|entry| match entry.is_dir {
                true => format!("/{}", entry.display_name()),
                false => entry.display_name(),
            });
            buf.set_string(x, y, fit(&name.unwrap_or_default(), width), style);
            if column + 1 < count {
                buf.set_string(x + width as u16, y, skin().vert, skin().panel);
            }
        }
    }
    ((width + 1) as u16, count as u16)
}

/// Name, Size and Modified, as wide as the panel lets them be; Brief: names alone, in columns.
struct Columns {
    name: usize,
    size: usize,
    date: usize,
    /// Where the column lines are, from the left.
    lines: Vec<u16>,
}

impl Columns {
    /// As many name columns as 26 cells each let, at least one.
    fn brief(width: u16) -> Self {
        let count = (width / 26).max(1) as usize;
        let name = (width as usize + 1) / count - 1;
        let lines = (1..count).map(|n| (n * (name + 1) - 1) as u16).collect();
        Columns { name, size: 0, date: 0, lines }
    }

    fn new(width: u16) -> Self {
        let width = width as usize;
        let size = 10;
        // As wide as the user's date format needs (Windows' US one: 12/28/2026 10:58 PM).
        let widest = sc_core::dates::widest().width();
        let date = if width >= 36 + widest { widest } else { 0 };
        let name = width.saturating_sub(size + date + 1 + usize::from(date > 0));
        let mut lines = vec![name as u16];
        if date > 0 {
            lines.push((name + 1 + size) as u16);
        }
        Columns {
            name,
            size,
            date,
            lines,
        }
    }

    fn header(&self, buf: &mut Buffer, x: u16, y: u16) {
        if self.size == 0 {
            let title = t!("scmd.column.name");
            for column in 0..=self.lines.len() {
                let at = x + (column * (self.name + 1)) as u16;
                let centred = format!("{}{title}", " ".repeat(self.name.saturating_sub(title.width()) / 2));
                buf.set_string(at, y, fit(&centred, self.name), skin().header);
                if column < self.lines.len() {
                    buf.set_string(at + self.name as u16, y, skin().vert, skin().panel);
                }
            }
            return;
        }
        let titles = [
            (t!("scmd.column.name"), self.name),
            (t!("scmd.column.size"), self.size),
            (t!("scmd.column.modified"), self.date),
        ];
        let mut at = x;
        for (n, (title, width)) in titles.into_iter().enumerate() {
            if width == 0 {
                continue;
            }
            if n > 0 {
                buf.set_string(at, y, skin().vert, skin().panel);
                at += 1;
            }
            // Centred by display width, cut when a translation is longer.
            let centred = format!("{}{title}", " ".repeat(width.saturating_sub(title.width()) / 2));
            buf.set_string(at, y, fit(&centred, width), skin().header);
            at += width as u16;
        }
    }

    fn row(&self, buf: &mut Buffer, x: u16, y: u16, row: Option<(&Panel, &Entry)>, style: Style) {
        let (name, size, date) = match row {
            Some((panel, entry)) => {
                let name = match entry.is_dir {
                    true => format!("/{}", entry.display_name()),
                    false => entry.display_name(),
                };
                (
                    name,
                    size_text(panel, entry, self.size),
                    entry.modified_text(),
                )
            }
            None => Default::default(),
        };
        buf.set_string(x, y, fit(&name, self.name), style);
        let mut at = x + self.name as u16;
        buf.set_string(at, y, skin().vert, style);
        at += 1;
        let size = format!("{}{size}", " ".repeat(self.size.saturating_sub(size.width())));
        buf.set_string(at, y, fit(&size, self.size), style);
        if self.date > 0 {
            at += self.size as u16;
            buf.set_string(at, y, skin().vert, style);
            buf.set_string(at + 1, y, fit(&date, self.date), style);
        }
    }
}

/// Digits grouped, or shorter units when they do not fit.
fn size_text(panel: &Panel, entry: &Entry, width: usize) -> String {
    if entry.is_parent() {
        return t!("scmd.column.up_dir");
    }
    let text = panel.size_text(entry);
    match text.width() <= width {
        true => text,
        false => sc_core::human_size(panel.measured_size(entry).unwrap_or(entry.size)),
    }
}

/// `text` in exactly `width` columns, cut mid-way with `~` as mc does, so the extension stays.
pub fn fit(text: &str, width: usize) -> String {
    let len = text.width();
    if len <= width {
        return format!("{text}{}", " ".repeat(width - len));
    }
    if width == 0 {
        return String::new();
    }
    let keep_end = (width - 1) / 3;
    let head = take_width(text.chars(), width - 1 - keep_end);
    let tail: String = take_width(text.chars().rev(), keep_end)
        .chars()
        .rev()
        .collect();
    let out = format!("{head}~{tail}");
    let pad = width.saturating_sub(out.width());
    format!("{out}{}", " ".repeat(pad))
}

/// `text`'s start in exactly `width` columns, padded: a line of text, cut at its end.
pub fn clip(text: &str, width: usize) -> String {
    let start = take_width(text.chars(), width);
    let pad = width.saturating_sub(start.width());
    format!("{start}{}", " ".repeat(pad))
}

/// The home folder as `~`, as shells show it.
pub fn tilde(path: &str) -> String {
    sc_core::tilde(std::path::Path::new(path))
}

/// The end of `text` in `width` columns, `…` first when cut.
pub fn tail(text: &str, width: usize) -> String {
    if text.width() <= width || width == 0 {
        return text.into();
    }
    let end: String = take_width(text.chars().rev(), width - 1)
        .chars()
        .rev()
        .collect();
    format!("…{end}")
}

pub(crate) fn take_width(chars: impl Iterator<Item = char>, width: usize) -> String {
    let mut used = 0;
    chars
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= width
        })
        .collect()
}

pub fn key_bar(buf: &mut Buffer, area: Rect, labels: &[String; 10]) {
    let slot = area.width / 10;
    for (n, label) in labels.iter().enumerate() {
        let x = area.x + slot * n as u16;
        let width = match n {
            9 => area.right() - x,
            _ => slot,
        };
        buf.set_string(x, area.y, format!("{:>2}", n + 1), skin().key_number);
        let room = width.saturating_sub(2) as usize;
        buf.set_string(x + 2, area.y, fit(label, room), skin().key_label);
    }
}

/// The folder as the prompt, then what is typed; the end stays in sight.
fn command_line(frame: &mut Frame, area: Rect, app: &App) {
    let folder = tilde(
        &app.sides[app.active]
            .tabs
            .current()
            .folder()
            .display()
            .to_string(),
    );
    let prompt = tail(&format!("{folder}>"), (area.width / 2) as usize);
    let buf = frame.buffer_mut();
    buf.set_string(area.x, area.y, &prompt, Style::new());
    let x = area.x + prompt.width() as u16;
    let room = area.right().saturating_sub(x) as usize;
    if room == 0 {
        return;
    }
    // What runs meanwhile, at the row's end.
    let busy = app.sync_status().or_else(|| app.busy.clone()).or_else(|| app.search_status()).or_else(|| app.transfer_status());
    let room = match &busy {
        Some(busy) => {
            // Its start: how far it is.
            let busy = fit(busy, (room / 2).min(busy.width()));
            let at = area.right().saturating_sub(busy.width() as u16);
            buf.set_string(at, area.y, &busy, Style::new().add_modifier(ratatui::style::Modifier::BOLD));
            room.saturating_sub(busy.width() + 1)
        }
        None => room,
    };
    if room == 0 {
        return;
    }
    let chars: Vec<char> = app.command.text().chars().collect();
    let start = app.command.cursor().saturating_sub(room - 1);
    let shown: String = chars[start..].iter().collect();
    let shown = take_width(shown.chars(), room);
    buf.set_string(x, area.y, &shown, Style::new());
    let before: String = chars[start..app.command.cursor()].iter().collect();
    if app.message.is_none() && app.form.is_none() {
        frame.set_cursor_position(Position::new(x + before.width() as u16, area.y));
    }
}

/// A message in a box in the middle; any key closes it.
fn dialog(frame: &mut Frame, text: &str, error: bool) {
    let area = frame.area();
    let width = (text.width() as u16 + 6).clamp(30, area.width.saturating_sub(4).max(1));
    let lines =
        (text.width() as u16).div_ceil(width - 4).max(1) + text.matches('\n').count() as u16;
    let height = (lines + 4).min(area.height);
    let at = Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    );
    let style = if error { skin().error } else { skin().dialog };
    let title = if error {
        format!(" {} ", t!("scmd.message.error"))
    } else {
        " Spark Commander ".into()
    };
    frame.render_widget(Clear, at);
    let block = Block::bordered().border_set(skin().frame).title(title).style(style);
    let body = Paragraph::new(format!("{text}\n\n[ {} ]", t!("scmd.message.ok")))
        .wrap(Wrap { trim: false })
        .centered()
        .block(block.padding(ratatui::widgets::Padding::horizontal(1)));
    frame.render_widget(body, at);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_names_into_columns() {
        assert_eq!(fit("a.txt", 7), "a.txt  ");
        assert_eq!(fit("a_very_long_name.txt", 10), "a_very~txt");
        assert_eq!(fit("ő東京.txt", 6).width(), 6);
        assert_eq!(tail("/home/user/projects", 9), "…projects");
        assert_eq!(fit("x", 0), "");
    }
}
