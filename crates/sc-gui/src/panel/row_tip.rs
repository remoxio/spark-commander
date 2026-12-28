//! A row's bubble, as Explorer's: type, size, date, picture size, length, version and tags.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::*;

use crate::Commander;

/// The bubble a row shows when the pointer rests on it; its details fill in as they are read.
pub(crate) fn row_tip(commander: WeakEntity<Commander>, ix: usize, row: usize, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::element(move |_, cx| {
            let lines = commander.update(cx, |this, _| this.tip_lines(ix, row)).ok().flatten().unwrap_or_default();
            let (labels, values): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
            h_flex()
                .gap_3()
                .text_xs()
                .child(v_flex().text_color(cx.theme().muted_foreground).children(labels))
                .child(v_flex().children(values))
        })
    .build(window, cx)
}

impl Commander {
    fn tip_lines(&mut self, ix: usize, row: usize) -> Option<Vec<(String, String)>> {
        let panel = self.panels[ix].tabs.current();
        let entry = panel.entries().get(row).filter(|entry| !entry.is_parent())?.clone();
        let path = panel.folder().join(&entry.name);
        let local = panel.remote().is_none() && !panel.in_archive();
        let mut lines = Vec::new();
        // The trash's items: where they were.
        if self.shows_trash(ix) && panel.folder() == std::path::Path::new("/") {
            let was = sc_core::system::trash::originals(std::slice::from_ref(&entry.name));
            if let Some(parent) = was.first().and_then(|path| path.parent()) {
                lines.push((sc_core::t!("trash.original"), parent.display().to_string()));
            }
        }
        let details = self.details_of(ix, row);
        if let Some(kind) = details.as_ref().map(|details| details.kind.clone()).filter(|kind| !kind.is_empty()) {
            lines.push((sc_core::t!("panel.column.type"), kind));
        }
        if !entry.is_dir {
            let size = match entry.size < 1024 {
                true => sc_core::human_size(entry.size),
                false => format!("{} ({})", sc_core::human_size(entry.size), entry.size_text()),
            };
            lines.push((sc_core::t!("panel.column.size"), size));
        }
        if let Some(modified) = entry.modified {
            lines.push((sc_core::t!("panel.column.date"), sc_core::dates::date_time(modified)));
        }
        let details = details.unwrap_or_default();
        let shown = [
            (sc_core::t!("panel.column.dimensions"), details.text(sc_core::details::Column::Dimensions)),
            (sc_core::t!("panel.column.length"), details.text(sc_core::details::Column::Length)),
            (sc_core::t!("panel.tip.version"), details.version.clone().unwrap_or_default()),
        ];
        lines.extend(shown.into_iter().filter(|(_, value)| !value.is_empty()));
        let names: Vec<String> = match local {
            true => sc_core::system::tags::read(&path).into_iter().map(|tag| tag.name).collect(),
            false => Vec::new(),
        };
        if !names.is_empty() {
            lines.push((sc_core::t!("context_menu.tags"), names.join(", ")));
        }
        Some(lines)
    }
}
