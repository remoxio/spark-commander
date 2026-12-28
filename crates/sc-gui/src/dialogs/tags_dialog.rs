//! Linux and Windows: the chosen files' tags, ticked; the colour ones first, the folder's and new ones after.

use std::path::PathBuf;
use std::rc::Rc;

use crate::dialogs::Role;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, WindowExt, h_flex, v_flex};
use gpui_kit::*;
use sc_core::system::tags::{self, Tag};

use crate::Commander;

/// Adds and removes these tags on the chosen files.
#[derive(Action, Clone, PartialEq)]
#[action(namespace = tags, no_json)]
pub struct SetTags {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

actions!(tags, [EditTags]);

type Done = Rc<dyn Fn(Vec<String>, Vec<String>, &mut Window, &mut App)>;

struct Row {
    tag: Tag,
    /// None: some of the files have it.
    on: Option<bool>,
    was: Option<bool>,
}

/// Which of `tag`s the files have: all, none, or some (None).
pub fn have(of: &[Vec<String>], tag: &str) -> Option<bool> {
    match of.iter().filter(|names| names.iter().any(|name| name == tag)).count() {
        0 => Some(false),
        n if n == of.len() => Some(true),
        _ => None,
    }
}

impl Commander {
    /// The active panel's chosen files (or the cursor's), on this computer.
    pub(crate) fn tag_paths(&self) -> Option<Vec<PathBuf>> {
        let panel = self.panels[self.active].tabs.current();
        if panel.remote().is_some() || panel.in_archive() {
            return None;
        }
        let paths: Vec<PathBuf> = panel.chosen().iter().filter(|entry| !entry.is_parent()).map(|entry| panel.folder().join(&entry.name)).collect();
        (!paths.is_empty()).then_some(paths)
    }

    pub(crate) fn edit_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paths) = self.tag_paths() else {
            return;
        };
        let of: Vec<Vec<String>> = paths.iter().map(|path| tags::read(path).into_iter().map(|tag| tag.name).collect()).collect();
        let panel = self.panels[self.active].tabs.current();
        let mut known = tags::colour_tags();
        let others = panel.entries().iter().filter(|entry| !entry.is_parent() && !entry.tags.is_empty() || panel.is_marked(entry));
        let mut more: Vec<Tag> = others.flat_map(|entry| tags::read(&panel.folder().join(&entry.name))).collect();
        more.extend(paths.iter().flat_map(|path| tags::read(path)));
        more.sort_by_key(|tag| tag.name.to_lowercase());
        for tag in more {
            if !known.iter().any(|known| known.name.eq_ignore_ascii_case(&tag.name)) {
                known.push(tag);
            }
        }
        let rows = known
            .into_iter()
            .map(|tag| {
                // A colour tag stored in another language or case is the stored one.
                let name = of.iter().flatten().find(|name| name.eq_ignore_ascii_case(&tag.name)).cloned().unwrap_or(tag.name);
                let on = have(&of, &name);
                Row { tag: Tag { name, colour: tag.colour }, on, was: on }
            })
            .collect();
        let name = match paths.as_slice() {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            _ => String::new(),
        };
        let title = sc_core::t!("file_menu.tags_popover.title", count = paths.len(), name = name);
        let focus = self.focus.clone();
        let done: Done = Rc::new(move |add, remove, window, cx| focus.dispatch_action(&SetTags { add, remove }, window, cx));
        let build = move |main, window: &mut Window, cx: &mut App| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(sc_core::t!("tags_dialog.new")));
            cx.new(|_| TagsDialog { rows, input, done, main })
        };
        // Enter with a name typed adds it; else it is Change.
        let ok = |view: &Entity<TagsDialog>, window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| match this.input.read(cx).value().trim().is_empty() {
                true => {
                    this.finish(window, cx);
                    true
                }
                false => {
                    this.add(window, cx);
                    false
                }
            })
        };
        crate::dialogs::dialog_window::show(title, size(px(360.), px(440.)), window, cx, build, ok);
    }

    /// Changes the chosen files' tags away from the window, then shows them.
    pub(crate) fn set_tags(&mut self, add: Vec<String>, remove: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paths) = self.tag_paths() else {
            return;
        };
        let folder = self.panels[self.active].tabs.current().folder().to_owned();
        let task = cx.background_executor().spawn(async move { tags::change(&paths, &add, &remove) });
        cx.spawn_in(window, async move |this, cx| {
            let changed = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(err) = changed {
                    window.push_notification(Notification::error(sc_core::t!("file_menu.change_tags_failed", err = err)), cx);
                }
                this.refresh_folder(&folder, cx);
            });
        })
        .detach();
    }
}

struct TagsDialog {
    rows: Vec<Row>,
    input: Entity<InputState>,
    done: Done,
    main: Option<crate::dialogs::dialog_window::Main>,
}

impl TagsDialog {
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input.read(cx).value().trim().replace(',', " ");
        if name.is_empty() {
            return;
        }
        match self.rows.iter_mut().find(|row| row.tag.name.eq_ignore_ascii_case(&name)) {
            Some(row) => row.on = Some(true),
            None => self.rows.push(Row { tag: Tag { colour: tags::colour_of(&name), name }, on: Some(true), was: Some(false) }),
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changed = |on: bool| -> Vec<String> {
            self.rows.iter().filter(|row| row.on == Some(on) && row.was != Some(on)).map(|row| row.tag.name.clone()).collect()
        };
        let (add, remove, done) = (changed(true), changed(false), self.done.clone());
        if add.is_empty() && remove.is_empty() {
            return;
        }
        crate::dialogs::dialog_window::answer(self.main, window, cx, move |window, cx| done(add, remove, window, cx));
    }
}

impl Render for TagsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edge = cx.theme().border;
        let rows = self.rows.iter().enumerate().map(|(ix, row)| {
            let dot = match tags::rgb(row.tag.colour) {
                Some([r, g, b]) => div().size(px(10.)).rounded_full().bg(rgb(u32::from_be_bytes([0, r, g, b]))),
                None => div().size(px(10.)).rounded_full().border_1().border_color(edge),
            };
            h_flex()
                .gap_2()
                .child(
                    Checkbox::new(("tag", ix))
                        .checked(row.on == Some(true))
                        .indeterminate(row.on.is_none())
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            this.rows[ix].on = Some(*on);
                            cx.notify();
                        })),
                )
                .child(dot)
                .child(row.tag.name.clone())
        });
        v_flex()
            .size_full()
            .gap_3()
            .text_sm()
            .child(v_flex().id("tags").flex_1().min_h_0().overflow_y_scroll().gap_1p5().children(rows))
            .child(
                h_flex().gap_2().child(div().flex_1().child(Input::new(&self.input))).child(
                    Button::new("tag-add").outline().label(sc_core::t!("tags_dialog.add")).on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            )
            .child(crate::dialogs::responses(cx, [
                (Role::Main, Button::new("tags-ok").primary().label(sc_core::t!("button.change")).min_w(px(80.)).on_click(cx.listener(|this, _, window, cx| {
                    this.finish(window, cx);
                    crate::dialogs::dialog_window::close(window, cx);
                }))),
                (Role::Dismiss, Button::new("tags-cancel")
                    .outline()
                    .label(sc_core::t!("name_dialog.cancel"))
                    .min_w(px(80.))
                    .on_click(|_, window, cx| crate::dialogs::dialog_window::close(window, cx))),
            ]))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_none_or_some() {
        let of = vec![vec!["Red".to_owned(), "work".to_owned()], vec!["Red".to_owned()]];
        assert_eq!(super::have(&of, "Red"), Some(true));
        assert_eq!(super::have(&of, "work"), None);
        assert_eq!(super::have(&of, "Blue"), Some(false));
    }
}
