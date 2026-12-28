//! Total Commander's panel keys: swap, folder to the other side, tabs, command line, new file.

use std::ffi::OsString;
use std::path::Path;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Sizable, WindowExt, h_flex};
use gpui_kit::*;
use sc_core::menu::Command;
use sc_core::{FileFilter, Panel, View};

use crate::{CancelRename, Commander, dialogs::name_dialog, remote};

/// Shift+F6: a name being changed in its row, as Total Commander's.
pub(crate) struct Renaming {
    side: usize,
    /// The entry's, which finds its row however the list changes meanwhile.
    name: OsString,
    /// The panel's place then: renamed only there.
    at: String,
    input: Entity<InputState>,
    _events: Subscription,
}

/// A folder at the cursor to open, not `..` nor a macOS application.
fn at_folder(panel: &Panel) -> bool {
    panel.current_entry().is_some_and(|entry| entry.is_dir && !entry.is_parent() && !entry.is_app())
}

/// The cursor is on an archive outside one: it opens as a folder, as Total Commander's.
fn at_archive(panel: &Panel) -> bool {
    !panel.in_archive() && panel.current_entry().is_some_and(|entry| !entry.is_dir && sc_core::archive::is_archive(&entry.name))
}

impl Commander {
    /// Ctrl+R and F2: the folder read again.
    pub(crate) fn reread_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let remote = self.panels[self.active].tabs.current().remote().is_some();
        self.navigate_on(self.active, remote, Panel::reload, window, cx);
    }

    /// Ctrl+U: the panels' folders change places; Ctrl+Shift+U, with all their tabs.
    pub(crate) fn swap_panels(&mut self, with_tabs: bool, cx: &mut Context<Self>) {
        // A folder still reading goes with its tabs; swapped alone, its tab holds the other's now: dropped.
        if !with_tabs {
            self.drop_move(0, cx);
            self.drop_move(1, cx);
        }
        let [left, right] = &mut self.panels;
        match with_tabs {
            true => {
                std::mem::swap(&mut left.tabs, &mut right.tabs);
                std::mem::swap(&mut left.pending, &mut right.pending);
            }
            false => std::mem::swap(left.tabs.current_mut(), right.tabs.current_mut()),
        }
        for side in &mut self.panels {
            side.scroll_to_cursor();
        }
        cx.notify();
    }

    /// Target = Source: the other panel shows this one's folder.
    pub(crate) fn target_equals_source(&mut self, cx: &mut Context<Self>) {
        let copy = self.panels[self.active].tabs.current().copy_elsewhere();
        let other = &mut self.panels[1 - self.active];
        let tab = other.tabs.active();
        other.tabs.navigated(tab, copy);
        other.scroll_to_cursor();
        cx.notify();
    }

    /// Ctrl+Left/Right: `target` shows the other panel's cursor folder, else its own; focus stays.
    pub(crate) fn show_in(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.panels[1 - target].tabs.current();
        let (folder, archive) = (at_folder(source), at_archive(source));
        let copy = source.copy_elsewhere();
        let remote = copy.remote().is_some();
        let side = &mut self.panels[target];
        let tab = side.tabs.active();
        side.tabs.navigated(tab, copy);
        side.scroll_to_cursor();
        if archive {
            return self.open_archive(target, window, cx);
        }
        if folder {
            return self.navigate_on(target, remote, |panel| panel.open().map(drop), window, cx);
        }
        cx.notify();
    }

    /// Ctrl+\ and Ctrl+Backspace.
    pub(crate) fn go_to_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let remote = self.panels[self.active].tabs.current().remote().is_some();
        self.navigate_on(self.active, remote, Panel::go_to_root, window, cx);
    }

    /// Ctrl+Up: the cursor's folder in a new tab (Ctrl+Shift+Up: other panel); a file: this folder.
    pub(crate) fn open_in_new_tab(&mut self, other: bool, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.panels[self.active].tabs.current();
        let (folder, archive) = (at_folder(source), at_archive(source));
        let copy = source.copy_elsewhere();
        let remote = copy.remote().is_some();
        let target = if other { 1 - self.active } else { self.active };
        self.panels[target].tabs.add(copy);
        self.panels[target].scroll_to_cursor();
        if archive {
            return self.open_archive(target, window, cx);
        }
        if folder {
            return self.navigate_on(target, remote, |panel| panel.open().map(drop), window, cx);
        }
        cx.notify();
    }

    /// Ctrl+P, Ctrl+Enter, Ctrl+Shift+Enter: folder, name or both to the command line, quoted.
    pub(crate) fn to_command_line(&mut self, folder: bool, name: bool, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panels[self.active].tabs.current();
        let entry = panel.current_entry().filter(|entry| !entry.is_parent()).map(|entry| entry.display_name());
        let text = match (folder, entry) {
            (true, Some(entry)) if name => panel.folder().join(entry).display().to_string(),
            (false, Some(entry)) => entry,
            (false, None) => return self.show_folder_in_system(window, cx),
            _ => {
                let path = panel.folder().display().to_string();
                match path.ends_with(std::path::MAIN_SEPARATOR) {
                    true => path,
                    false => format!("{path}{}", std::path::MAIN_SEPARATOR),
                }
            }
        };
        let text = match text.contains(' ') {
            true => format!("\"{text}\""),
            false => text,
        };
        self.command.update(cx, |input, cx| {
            let line = input.value();
            let line = match line.is_empty() || line.ends_with(' ') {
                true => format!("{line}{text}"),
                false => format!("{line} {text}"),
            };
            input.set_value(line, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Ctrl+Enter on "..", as Total Commander's: this computer's folder in the system's file manager.
    fn show_folder_in_system(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panels[self.active].tabs.current();
        if !panel.current_entry().is_some_and(|entry| entry.is_parent()) || panel.remote().is_some() || panel.in_archive() {
            return;
        }
        if let Err(err) = sc_core::associations::open(&[], panel.folder(), false) {
            window.push_notification(Notification::error(sc_core::t!("context_menu.show_failed", err = err)), cx);
        }
    }

    /// Shift+F6: rename in the row, the stem selected; Brief and Thumbnails views ask in a dialog.
    pub(crate) fn rename_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let panel = self.panels[side].tabs.current();
        // On "..", as Total Commander: the path bar is edited.
        if panel.current_entry().is_some_and(|entry| entry.is_parent()) {
            return self.edit_path(side, window, cx);
        }
        if panel.view() != View::Full {
            return self.rename_file(window, cx);
        }
        let Some(entry) = panel.current_entry() else {
            return;
        };
        let name = entry.name.clone();
        // A search result's path keeps its folder.
        let shown = Path::new(&name).file_name().unwrap_or(&name).to_string_lossy().into_owned();
        let stem = match entry.is_dir {
            true => shown.len(),
            false => shown.rfind('.').filter(|&dot| dot > 0).unwrap_or(shown.len()),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(shown));
        // Enter, or clicking elsewhere, renames; Escape (`CancelRename`) does not.
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_rename(true, window, cx);
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..stem, cx);
        });
        let at = self.panels[side].tabs.current().location();
        self.renaming = Some(Renaming { side, name, at, input, _events: events });
        cx.notify();
    }

    pub(crate) fn finish_rename(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        cx.notify();
        let to = renaming.input.read(cx).value().trim().to_owned();
        let shown = Path::new(&renaming.name).file_name().map(|name| name.to_string_lossy().into_owned());
        if !apply || to.is_empty() || shown.as_deref() == Some(to.as_str()) {
            return;
        }
        let (side, name) = (renaming.side, renaming.name);
        let panel = self.panels[side].tabs.current_mut();
        if panel.location() != renaming.at {
            return;
        }
        if panel.remote().is_some() || panel.in_archive() {
            let renamed = move |panel: &mut Panel| panel.rename_entry(&name, &to);
            return self.navigate_on(side, true, renamed, window, cx);
        }
        self.rename_here(side, name, to, window, cx);
    }

    /// Renames on this computer; a name taken offers `name (2)`, as Explorer does.
    pub(crate) fn rename_here(&mut self, side: usize, name: std::ffi::OsString, to: String, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panels[side].tabs.current_mut();
        let folder = panel.folder().to_owned();
        match panel.rename_entry(&name, &to) {
            Err(err) if crate::denied(&err) => {
                let action = sc_core::system::elevate::Action::Rename(folder.join(&name), folder.join(&to));
                self.offer_admin(sc_core::t!("panel.admin.renaming", name = to), action, window, cx);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let free = panel.free_name(&name, &to);
                let commander = cx.entity().downgrade();
                let (title, text) = (sc_core::t!("context_menu.rename_dialog.title"), sc_core::t!("panel.rename_taken", name = to.trim(), free = free));
                crate::dialogs::dialog_window::question(title, text, sc_core::t!("panel.rename_taken.use", free = free), false, window, cx, move |window, cx| {
                    let (name, free) = (name.clone(), free.clone());
                    let _ = commander.update(cx, |this, cx| this.rename_here(side, name, free, window, cx));
                });
            }
            Err(err) => window.push_notification(Notification::error(sc_core::t!("panel.error.rename", err = err)), cx),
            Ok(()) => {}
        }
        self.refresh_folder(&folder, cx);
    }

    /// A renamed row's name cell: a field `width` wide; Enter renames, Escape cancels.
    pub(crate) fn rename_cell(&self, ix: usize, row: usize, width: Pixels, icon: AnyElement, cx: &mut Context<Self>) -> Result<AnyElement, AnyElement> {
        let renaming = self.renaming.as_ref().filter(|renaming| {
            let entry = self.panels[ix].tabs.current().entries().get(row);
            renaming.side == ix && entry.is_some_and(|entry| entry.name == renaming.name)
        });
        let Some(renaming) = renaming else {
            return Err(icon);
        };
        let cell = h_flex()
            .w(width)
            .flex_none()
            .px_1()
            .gap_1()
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // The name stays where it was: the field's frame and padding go left of it.
                    .ml(px(-4.))
                    .key_context("RenameInPlace")
                    .on_action(cx.listener(|this, _: &CancelRename, window, cx| this.finish_rename(false, window, cx)))
                    // The field passes its Enter on: the panel's would open the file too.
                    .on_action(|_: &gpui_kit::component::input::Enter, _, _| {})
                    // Not the row's: a click here neither moves the cursor nor ends the edit.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&renaming.input).xsmall().text_sm()),
            );
        Ok(cell.into_any_element())
    }

    /// The View menu's filters: the active panel lists only these files.
    pub(crate) fn show_files(&mut self, filter: FileFilter, window: &mut Window, cx: &mut Context<Self>) {
        let remote = self.panels[self.active].tabs.current().remote().is_some();
        self.navigate_on(self.active, remote, move |panel| panel.set_file_filter(filter), window, cx);
        self.reload_menus(cx);
    }

    /// Custom...: file types typed, kept as the menu's next filter item.
    pub(crate) fn custom_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commander = cx.entity().downgrade();
        let label = sc_core::t!("panel.filter.custom.label");
        name_dialog::open(sc_core::t!("panel.filter.custom.title"), label, sc_core::t!("button.filter"), crate::menus::last_filter(), window, cx, move |masks, window, cx| {
            let masks = masks.trim().to_owned();
            if masks.is_empty() {
                return;
            }
            let _ = commander.update(cx, |this, cx| {
                crate::menus::set_last_filter(&masks);
                this.settings.last_filter = masks.clone();
                this.save_settings(window, cx);
                this.show_files(FileFilter::Masks(masks), window, cx);
            });
        });
    }

    /// The View menu's check mark: the active panel's filter.
    pub(crate) fn filter_checked(&self, command: Command) -> bool {
        let filter = self.panels[self.active].tabs.current().file_filter();
        match (command, filter) {
            (Command::AllFiles, FileFilter::All) => true,
            (Command::Programs, FileFilter::Programs) => true,
            (Command::AllWithExtension, FileFilter::Masks(masks)) => *masks == crate::menus::last_filter(),
            (Command::CustomFilter, FileFilter::Masks(masks)) => *masks != crate::menus::last_filter(),
            (Command::OnlySelectedFiles, FileFilter::Selected(_)) => true,
            _ => false,
        }
    }

    /// Shift+F4: a text file, new or there already, in the editor.
    pub(crate) fn new_text_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let commander = cx.entity().downgrade();
        name_dialog::open(sc_core::t!("panel.new_text_file.title"), sc_core::t!("panel.new_text_file.label"), sc_core::t!("button.create"), self.cursor_name(), window, cx, move |name, window, cx| {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return;
            }
            let _ = commander.update(cx, |this, cx| {
                let panel = this.panels[side].tabs.current_mut();
                // shortcut: on a server the file is made, not opened; F4 opens it then.
                if panel.remote().is_some() {
                    let made = move |panel: &mut Panel| panel.new_file(&name, None);
                    return this.navigate_on(side, true, made, window, cx);
                }
                let folder = panel.folder().to_owned();
                let path = folder.join(&name);
                let made = match path.exists() {
                    true => panel.go_to_file(&path, None),
                    false => panel.new_file(&name, None),
                };
                if let Err(err) = made {
                    window.push_notification(Notification::error(sc_core::t!("panel.error.make_file", err = err)), cx);
                    return;
                }
                this.refresh_folder(&folder, cx);
                this.active = side;
                this.open_file(remote::Open::Edit, window, cx);
            });
        });
    }
}
