//! Quick View (Ctrl+Q, or Alt+Shift+Q as the keys have it): the other
//! panel shows the file at the cursor, its details and, for text, its first
//! lines; a folder its contents' count. Read once for each file and time.

use std::io::Read;
use std::path::PathBuf;
use std::time::SystemTime;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use sc_core::details::{self, Column};
use sc_core::t;

use crate::App;
use crate::skin::skin;
use crate::ui::fit;

/// How much of a file is read for its lines.
const HEAD: u64 = 64 * 1024;

/// A file's preview, kept while it stays the same.
pub struct Preview {
    key: (PathBuf, Option<SystemTime>, u64),
    lines: Vec<String>,
}

/// What it shows of `path`: its details, then its text's first lines.
fn read(path: &PathBuf, is_dir: bool, size: u64, modified: Option<SystemTime>) -> Vec<String> {
    let found = details::read(path, is_dir);
    let mut lines = vec![path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()];
    let mut add = |label: String, value: String| {
        if !value.is_empty() {
            lines.push(format!("{label} {value}"));
        }
    };
    add(t!("properties.type"), found.text(Column::Type));
    if is_dir {
        let count = std::fs::read_dir(path).map(|dir| dir.count()).unwrap_or(0);
        add(t!("properties.contents_label"), count.to_string());
    } else {
        add(t!("properties.size_label"), format!("{} ({})", sc_core::grouped(size), sc_core::human_size(size)));
    }
    add(t!("properties.modified"), modified.map(sc_core::dates::date_time).unwrap_or_default());
    add(format!("{}:", t!("panel.column.dimensions")), found.text(Column::Dimensions));
    add(format!("{}:", t!("panel.column.length")), found.text(Column::Length));
    if is_dir {
        return lines;
    }
    let mut head = Vec::new();
    if std::fs::File::open(path).and_then(|file| file.take(HEAD).read_to_end(&mut head)).is_err() {
        return lines;
    }
    // Text: no NUL in what was read.
    if head.contains(&0) {
        return lines;
    }
    lines.push(String::new());
    let text = String::from_utf8_lossy(&head);
    lines.extend(text.lines().map(|line| line.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect()));
    lines
}

/// The preview of the active panel's cursor in `area`, the other panel's frame.
pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App) {
    let panel = app.sides[app.active].tabs.current();
    let entry = panel.current_entry().filter(|entry| !entry.is_parent());
    let room = area.width as usize;
    let local = panel.remote().is_none() && !panel.in_archive();
    let Some(entry) = entry.filter(|_| local) else {
        let text = match local {
            true => String::new(),
            false => t!("scmd.quick_view.local_only"),
        };
        buf.set_string(area.x, area.y, fit(&text, room), skin().panel);
        return;
    };
    let path = panel.folder().join(&entry.name);
    let key = (path.clone(), entry.modified, entry.size);
    if app.preview.as_ref().is_none_or(|preview| preview.key != key) {
        let lines = read(&path, entry.is_dir, entry.size, entry.modified);
        app.preview = Some(Preview { key, lines });
    }
    let Some(preview) = &app.preview else { return };
    for (row, line) in preview.lines.iter().take(area.height as usize).enumerate() {
        let style = if row == 0 { skin().header } else { skin().panel };
        buf.set_string(area.x, area.y + row as u16, crate::ui::clip(line, room), style);
    }
}
