//! Compare By Content: two files side by side, text line by line with the
//! changed lines paired, other files byte by byte; N and P go from one
//! difference to the next, Esc closes. The files a server or an archive
//! has are copied out first, as for the viewer.

use std::ops::Range;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use sc_core::t;
use sc_core::viewer::compare::{self, Compared, Kind, Options};

use crate::App;
use crate::skin::skin;
use crate::ui::clip;

pub struct CompareView {
    names: [String; 2],
    compared: Compared,
    runs: Vec<Range<usize>>,
    top: usize,
    /// The rows in sight at the last frame.
    page: usize,
}

impl App {
    /// The cursor's file in each panel, or two marked: compared in the background.
    pub(crate) fn compare_files(&mut self) {
        let other = self.sides[1 - self.active].tabs.current();
        let Some([left, right]) = compare::pair(self.panel(), other) else {
            return self.say(t!("compare.need_two_files"), true);
        };
        let names = [left.name(), right.name()];
        self.busy = Some(t!("compare.status.comparing"));
        self.background(move || {
            let compared = left.view().and_then(|a| right.view().map(|b| (a, b))).and_then(|(a, b)| compare::compare_files(&a, &b, Options::default()));
            Box::new(move |app: &mut App| {
                app.busy = None;
                match compared {
                    Ok(compared) => {
                        let runs = compared.runs();
                        if runs.is_empty() {
                            app.say(t!("compare.status.no_differences"), false);
                        }
                        let top = runs.first().map_or(0, |run| run.start.saturating_sub(3));
                        app.compare = Some(CompareView { names, compared, runs, top, page: 1 });
                    }
                    Err(err) => app.say(err.to_string(), true),
                }
            })
        });
    }

    pub(crate) fn compare_key(&mut self, key: &KeyEvent) {
        let Some(view) = self.compare.as_mut() else { return };
        let last = view.compared.rows().saturating_sub(1);
        let page = view.page.max(1);
        match key.code {
            KeyCode::Esc | KeyCode::F(10) | KeyCode::F(3) | KeyCode::Char('q') => self.compare = None,
            KeyCode::Up => view.top = view.top.saturating_sub(1),
            KeyCode::Down => view.top = (view.top + 1).min(last),
            KeyCode::PageUp => view.top = view.top.saturating_sub(page),
            KeyCode::PageDown | KeyCode::Char(' ') => view.top = (view.top + page).min(last),
            KeyCode::Home => view.top = 0,
            KeyCode::End => view.top = last.saturating_sub(page - 1),
            KeyCode::Char('n' | 'N') => {
                if let Some(run) = view.runs.iter().find(|run| run.start > view.top + 3) {
                    view.top = run.start.saturating_sub(3);
                }
            }
            KeyCode::Char('p' | 'P') => {
                if let Some(run) = view.runs.iter().rev().find(|run| run.start + 3 < view.top) {
                    view.top = run.start.saturating_sub(3);
                }
            }
            _ => {}
        }
    }
}

pub fn draw(frame: &mut Frame, view: &mut CompareView) {
    let area = frame.area();
    let half = area.width / 2;
    let rows = area.height.saturating_sub(2) as usize;
    view.page = rows;
    let buf = frame.buffer_mut();
    buf.set_style(area, skin().panel);
    for (side, name) in view.names.iter().enumerate() {
        let x = area.x + half * side as u16;
        let width = (half - u16::from(side == 0)) as usize;
        // The end in sight: the file's name.
        let shown = crate::ui::tail(&format!(" {}", crate::ui::tilde(name)), width);
        buf.set_string(x, area.y, clip(&shown, width), skin().header);
    }
    let style = |kind: Kind| match kind {
        Kind::Same => skin().panel,
        Kind::Changed => skin().marked,
        Kind::Removed | Kind::Added => skin().selected,
    };
    for row in 0..rows {
        let at = view.top + row;
        let y = area.y + 1 + row as u16;
        if at >= view.compared.rows() {
            break;
        }
        let (texts, kind): ([String; 2], Kind) = match &view.compared {
            Compared::Text(lines) => {
                let line = &lines[at];
                let text = |side: &Option<(usize, String)>| side.as_ref().map(|(n, text)| format!("{n:>5} {}", text.replace('\t', "    "))).unwrap_or_default();
                ([text(&line.left), text(&line.right)], line.kind)
            }
            Compared::Bytes(bytes) => {
                let [(left, a), (right, b)] = bytes.row(at);
                let kind = if a.is_empty() && b.is_empty() { Kind::Same } else { Kind::Changed };
                ([left, right], kind)
            }
        };
        for (side, text) in texts.iter().enumerate() {
            let width = (half - u16::from(side == 0)) as usize;
            let x = area.x + half * side as u16;
            buf.set_string(x, y, clip(text, width), style(kind));
        }
        buf.set_string(area.x + half - 1, y, skin().vert, skin().panel);
    }
    let status = match view.runs.len() {
        0 => t!("compare.status.no_differences"),
        count => t!("compare.status.differences", count = count),
    };
    let foot = format!("{status}   {}", t!("scmd.compare.keys"));
    let y = area.bottom().saturating_sub(1);
    buf.set_string(area.x, y, clip(&foot, area.width as usize), Style::new());
}
