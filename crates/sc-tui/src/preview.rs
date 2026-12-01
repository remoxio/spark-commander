//! Quick View: the cursor's file shown in the other panel, read once per file and time.

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui_image::picker::Picker;
use sc_core::details::{self, Column};
use sc_core::ops::space::{self, Space};
use sc_core::t;
use sc_core::vfs::Local;

use crate::App;
use crate::picture::{self, Key, Picture};
use crate::skin::skin;
use crate::ui::fit;

/// How much of a file is read for its lines.
const HEAD: u64 = 64 * 1024;

/// A file's preview, kept while it stays the same.
pub struct Preview {
    key: (PathBuf, Option<SystemTime>, u64),
    lines: Vec<String>,
    picture: Option<Picture>,
    loading: Option<Key>,
    /// A folder's contents, once counted; the count stops when the preview goes.
    space: Option<Space>,
    stop: Arc<AtomicBool>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Under a folder's path, as the window's Quick View: what is in it, once counted.
fn folder_lines(space: Option<&Space>) -> Vec<String> {
    let Some(space) = space else {
        return vec![String::new(), t!("quick_view.counting")];
    };
    // The folder itself counts as one.
    let folders = space.dirs.saturating_sub(1);
    let (bytes, files) = (space.bytes, space.files);
    let totals = t!("quick_view.space.totals", bytes = bytes, bytes_grouped = sc_core::grouped(bytes), files = files, files_grouped = sc_core::grouped(files), folders = folders, folders_grouped = sc_core::grouped(folders));
    let mut lines = vec![String::new(), t!("quick_view.space.title"), totals, format!("(= {})", sc_core::human_size(bytes))];
    if space.unreadable > 0 {
        lines.extend([String::new(), t!("quick_view.space.unreadable", count = sc_core::grouped(space.unreadable))]);
    }
    lines
}

/// What it shows of `path`: its details, then its text's first lines; a folder its path.
fn read(path: &PathBuf, is_dir: bool, size: u64, modified: Option<SystemTime>) -> Vec<String> {
    if is_dir {
        return vec![path.display().to_string()];
    }
    let found = details::read(path, is_dir);
    let mut lines = vec![path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()];
    let mut add = |label: String, value: String| {
        if !value.is_empty() {
            lines.push(format!("{label} {value}"));
        }
    };
    add(t!("properties.type"), found.text(Column::Type));
    add(t!("properties.size_label"), format!("{} ({})", sc_core::grouped(size), sc_core::human_size(size)));
    add(t!("properties.modified"), modified.map(sc_core::dates::date_time).unwrap_or_default());
    add(format!("{}:", t!("panel.column.dimensions")), found.text(Column::Dimensions));
    add(format!("{}:", t!("panel.column.length")), found.text(Column::Length));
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
    let is_dir = entry.is_dir;
    if app.preview.as_ref().is_none_or(|preview| preview.key != key) {
        let lines = read(&path, is_dir, entry.size, entry.modified);
        let stop = Arc::new(AtomicBool::new(false));
        if is_dir {
            app.count_folder(path.clone(), key.clone(), stop.clone());
        }
        app.preview = Some(Preview { key, lines, picture: None, loading: None, space: None, stop });
    }
    let Some(preview) = &app.preview else { return };
    let folder = if is_dir { folder_lines(preview.space.as_ref()) } else { Vec::new() };
    for (row, line) in preview.lines.iter().chain(&folder).take(area.height as usize).enumerate() {
        let style = if row == 0 { skin().header } else { skin().panel };
        // A folder's long path keeps its end, its name.
        let line = if row == 0 && is_dir { crate::ui::tail(line, room) } else { line.clone() };
        buf.set_string(area.x, area.y + row as u16, crate::ui::clip(&line, room), style);
    }
    let top = preview.lines.len() as u16 + 1;
    if !picture::is_picture(&path) || area.height < top + 2 {
        return;
    }
    // A column short of the frame: Konsole blanks the column right of a picture.
    let under = Rect::new(area.x, area.y + top, area.width.saturating_sub(1), area.height - top);
    app.want_quick_picture(path, under);
    picture::draw(buf, under, app.preview.as_mut().and_then(|preview| preview.picture.as_mut()));
}

impl App {
    /// Counts a folder for Quick View off the UI thread, as long as it is still shown.
    fn count_folder(&self, path: PathBuf, key: (PathBuf, Option<SystemTime>, u64), stop: Arc<AtomicBool>) {
        self.background(move || {
            let mut space = Space::default();
            let counted = space::measure(&Local, &path, &mut space, &stop, &mut |_| {}).map(|()| space);
            Box::new(move |app: &mut App| {
                if let (Ok(space), Some(preview)) = (counted, app.preview.as_mut().filter(|preview| preview.key == key)) {
                    preview.space = Some(space);
                }
            })
        });
    }

    /// Quick View's picture, which the screen is cleared for when it changes.
    pub fn quick_picture(&self) -> Option<(Key, (u32, u32))> {
        let picture = self.preview.as_ref().filter(|_| self.quick_view)?.picture.as_ref()?;
        Some((picture.key.clone(), picture.size))
    }

    /// Starts loading the picture at `path` to fit `room`, unless Quick View has it or loads it.
    fn want_quick_picture(&mut self, path: PathBuf, room: Rect) {
        // Half blocks when the terminal was not asked, as in tests.
        let font = self.picker.get_or_insert_with(Picker::halfblocks).font_size();
        let pixels = (u32::from(room.width) * u32::from(font.width), u32::from(room.height) * u32::from(font.height));
        let key = Key { path, page: None, room: pixels, office: None };
        let Some(preview) = self.preview.as_mut() else { return };
        if preview.picture.as_ref().is_some_and(|picture| picture.key == key) || preview.loading.as_ref() == Some(&key) {
            return;
        }
        preview.loading = Some(key.clone());
        self.load_picture(key, |app, picture, _| {
            // Another file or size is wanted by now.
            if let Some(preview) = app.preview.as_mut().filter(|preview| preview.loading.as_ref() == Some(&picture.key)) {
                (preview.loading, preview.picture) = (None, Some(picture));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use sc_core::menu::Command;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    fn screen(app: &mut App) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn text(buf: &Buffer) -> String {
        buf.content().iter().map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn counts_a_folder_as_the_window_does() {
        let root = std::env::temp_dir().join(format!("sc-tui-quick-folder-{}", std::process::id()));
        std::fs::create_dir_all(root.join("box/inner")).unwrap();
        std::fs::write(root.join("box/a"), "abc").unwrap();
        std::fs::write(root.join("box/inner/b"), "12345").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        app.panel_mut().set_cursor(1);
        app.command(Command::QuickViewPanel);
        let shown = text(&screen(&mut app));
        assert!(shown.contains(&root.join("box").display().to_string()) && shown.contains("Counting…"), "{shown}");
        app.done.1.recv_timeout(std::time::Duration::from_secs(5)).unwrap()(&mut app);
        let shown = text(&screen(&mut app));
        assert!(shown.contains("Total space occupied:") && shown.contains("8 bytes in 2 files, 1 folder"), "{shown}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn shows_a_picture_under_its_details() {
        let root = std::env::temp_dir().join(format!("sc-tui-quick-view-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 0, 0, 255])).save(root.join("a.png")).unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        app.panel_mut().set_cursor(1);
        app.command(Command::QuickViewPanel);
        assert!(text(&screen(&mut app)).contains("64 × 32"), "its details first");
        app.done.1.recv_timeout(std::time::Duration::from_secs(5)).unwrap()(&mut app);
        assert!(app.preview.as_ref().and_then(|preview| preview.picture.as_ref()).is_some_and(|picture| picture.shown.is_ok()));
        let red = ratatui::style::Color::Rgb(200, 0, 0);
        assert!(screen(&mut app).content().iter().any(|cell| cell.fg == red || cell.bg == red), "drawn in half blocks");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
