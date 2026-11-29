//! What other programs ask the app to show: a later start's folders and
//! files, the desktop's "Show in folder", Finder's Open With.

use gpui_kit::*;
use sc_core::Panel;
use sc_core::system::instance::Show;

use crate::{Commander, MainWindow};

/// The main window to the front, each shown in its active panel.
pub(crate) fn show(shown: Vec<Show>, cx: &mut App) {
    let Some(MainWindow(main, commander)) = cx.try_global::<MainWindow>().cloned() else {
        return;
    };
    let _ = main.update(cx, |_, window, cx| {
        window.activate_window();
        let _ = commander.update(cx, |this, cx| this.show_asked(shown, window, cx));
    });
}

impl Commander {
    /// In a tab that shows its folder already, else in a new one.
    fn show_asked(&mut self, shown: Vec<Show>, window: &mut Window, cx: &mut Context<Self>) {
        for show in shown {
            let (item, properties) = match show {
                Show::Folder(path) => (path, None),
                Show::Item(path) => (path, Some(false)),
                Show::Properties(path) => (path, Some(true)),
            };
            let folder = match properties {
                Some(_) => item.parent().unwrap_or(&item).to_owned(),
                None => item.clone(),
            };
            let side = &mut self.panels[self.active];
            let showing = |panel: &Panel| panel.remote().is_none() && !panel.in_archive() && !panel.is_found() && panel.path() == folder;
            match side.tabs.panels().iter().position(showing) {
                Some(tab) => side.tabs.select(tab),
                None => {
                    let copy = side.tabs.current().copy_elsewhere();
                    side.tabs.add(copy);
                }
            }
            let remote = side.tabs.current().remote().is_some();
            let named = item.clone();
            let go = move |panel: &mut Panel| {
                if remote {
                    panel.disconnect(folder.clone())?;
                }
                match properties {
                    Some(_) => panel.go_to_file(&item, None),
                    None if remote => Ok(()),
                    None => panel.go_to_folder(folder),
                }
            };
            // shortcut: properties only once the folder is read within a quarter second, as this computer's are.
            if self.move_tab(self.active, false, go, Some(named), window, cx) == Some(true) && properties == Some(true) {
                self.own_properties(window, cx);
            }
        }
    }
}
