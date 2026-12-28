//! The trash in a panel (`trash:`): a bar to put the chosen back, delete them for good, or empty it.

use std::ffi::OsString;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex};
use gpui_kit::*;
use sc_core::system::trash;

use crate::Commander;

impl Commander {
    pub(crate) fn shows_trash(&self, ix: usize) -> bool {
        self.panels[ix].tabs.current().remote().is_some_and(|remote| remote.url() == trash::URL)
    }

    /// The trash in panel `ix` at `path` (`/`, or a trashed folder), listed in the background.
    pub(crate) fn open_trash(&mut self, ix: usize, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate_on(ix, true, move |panel| panel.go_remote(trash::open(), path), window, cx);
    }

    pub(crate) fn render_trash_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<Div> {
        if !self.shows_trash(ix) {
            return None;
        }
        let panel = self.panels[ix].tabs.current();
        let (any, chosen) = (panel.entries().iter().any(|entry| !entry.is_parent()), !panel.chosen().is_empty() && panel.folder() == std::path::Path::new("/"));
        let theme = cx.theme();
        Some(
            h_flex()
                .px_2()
                .py_1()
                .gap_2()
                .bg(theme.muted)
                .border_b_1()
                .border_color(theme.border)
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().text_color(theme.muted_foreground).child(sc_core::t!("trash.bar")))
                .child(Button::new(("trash-restore", ix)).small().outline().label(sc_core::t!("trash.restore")).disabled(!chosen).on_click(cx.listener(move |this, _, window, cx| {
                    this.active = ix;
                    this.restore_chosen(window, cx)
                })))
                .child(Button::new(("trash-delete", ix)).small().outline().label(sc_core::t!("trash.delete")).disabled(!chosen).on_click(cx.listener(move |this, _, window, cx| {
                    this.active = ix;
                    this.confirm_delete(false, window, cx)
                })))
                .child(Button::new(("trash-empty", ix)).small().danger().label(sc_core::t!("trash.empty")).disabled(!any).on_click(cx.listener(move |this, _, window, cx| this.confirm_empty_trash(window, cx)))),
        )
    }

    /// The active panel's chosen items back where they were; the panels there show them.
    pub(crate) fn restore_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let names: Vec<OsString> = self.panels[side].tabs.current().chosen().iter().map(|entry| entry.name.clone()).collect();
        if names.is_empty() {
            return;
        }
        let folders: Vec<_> = trash::originals(&names).into_iter().filter_map(|path| path.parent().map(|parent| parent.to_owned())).collect();
        let task = cx.background_executor().spawn(async move { trash::restore(&names) });
        cx.spawn_in(window, async move |this, cx| {
            let restored = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(err) = restored {
                    window.push_notification(Notification::error(sc_core::t!("trash.restore_failed", err = err)), cx);
                }
                this.reload_trash(window, cx);
                for folder in &folders {
                    this.refresh_folder(folder, cx);
                }
            });
        })
        .detach();
    }

    fn confirm_empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commander = cx.entity().downgrade();
        let (title, text) = (sc_core::t!("trash.empty"), sc_core::t!("trash.empty_question"));
        crate::dialogs::dialog_window::question(title.clone(), text, title, true, window, cx, move |window, cx| {
            let _ = commander.update(cx, |_, cx| {
                let task = cx.background_executor().spawn(async { trash::empty() });
                cx.spawn_in(window, async move |this, cx| {
                    let emptied = task.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Err(err) = emptied {
                            window.push_notification(Notification::error(sc_core::t!("trash.empty_failed", err = err)), cx);
                        }
                        this.reload_trash(window, cx);
                    });
                })
                .detach();
            });
        });
    }

    /// Each panel on the trash lists it again.
    fn reload_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for ix in 0..self.panels.len() {
            if self.shows_trash(ix) {
                self.navigate_on(ix, true, sc_core::Panel::reload, window, cx);
            }
        }
    }
}
