//! Help › Keyboard Shortcuts (F1): every command and its keys as they are now,
//! grouped as the menus have them, then the panels' keys that run no command.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::*;
use sc_core::keymap::KeySettings;
use sc_core::menu::{self, Command};

use super::keys_dialog::shown;

/// The panels' keys that run no command, and what they do.
const PANELS: [(&str, &str); 3] = [("A–Z", "help.quick_search"), ("ctrl-enter", "help.parent_folder"), ("escape", "help.stop_reading")];

pub fn open(keys: KeySettings, window: &mut Window, cx: &mut App) {
    let build = move |_, window: &mut Window, cx: &mut App| {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(sc_core::t!("keys.search.placeholder")));
        crate::dialogs::pack_dialog::focus_all(&search, window, cx);
        cx.new(|cx| {
            let changed = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            });
            let mut groups: Vec<(String, Vec<(String, String)>)> = menu::groups()
                .into_iter()
                .map(|(group, commands)| {
                    let rows = commands.into_iter().map(|(label, command)| {
                        let keys = keys.keys_of(command).iter().filter(|key| !key.is_empty()).map(|key| shown(key)).collect::<Vec<_>>();
                        (label, keys.join(", "))
                    });
                    (group, rows.collect())
                })
                .collect();
            let panels = PANELS.iter().map(|(key, text)| (sc_core::l10n::tr(text), shown(key))).collect();
            groups.push((sc_core::t!("help.panels"), panels));
            Help { search, _changed: changed, groups }
        })
    };
    crate::dialogs::dialog_window::show(menu::label(Command::Help), size(px(640.), px(520.)), window, cx, build, |_, _, _| false);
}

struct Help {
    search: Entity<InputState>,
    _changed: Subscription,
    /// Each group's name, and its rows: what, and its keys as shown.
    groups: Vec<(String, Vec<(String, String)>)>,
}

impl Render for Help {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let found = |(what, keys): &&(String, String)| query.is_empty() || what.to_lowercase().contains(&query) || keys.to_lowercase().contains(&query);
        let theme = cx.theme();
        let mut list = v_flex();
        for (group, rows) in &self.groups {
            let rows: Vec<_> = rows.iter().filter(found).collect();
            if rows.is_empty() {
                continue;
            }
            list = list.child(div().px_2().py_1().bg(theme.muted).text_color(theme.muted_foreground).child(group.clone()));
            for (what, keys) in rows {
                list = list.child(
                    h_flex()
                        .h(px(26.))
                        .px_2()
                        .gap_3()
                        .child(div().flex_1().min_w_0().truncate().child(what.clone()))
                        .child(div().flex_none().text_color(theme.muted_foreground).child(keys.clone())),
                );
            }
        }
        v_flex()
            .gap_3()
            .text_sm()
            .child(Input::new(&self.search).small())
            .child(v_flex().h(px(400.)).child(crate::dialogs::framed_list(div().id("help-list").child(list), cx)))
            .child(
                crate::dialogs::footer(cx).child(
                    Button::new("help-shortcuts").outline().label(menu::label(Command::Shortcuts)).on_click(|_, window, cx| {
                        crate::dialogs::dialog_window::close(window, cx);
                        cx.defer(|cx| crate::configure(None, cx));
                    }),
                ),
            )
    }
}
