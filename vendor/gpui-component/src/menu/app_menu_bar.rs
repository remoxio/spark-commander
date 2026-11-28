// Modified for Spark Commander (Apache-2.0, section 4b): menu-bar menus may
// use the window's height. Changes are marked "SparkCommander patch".
// Modified for SparkCommander: a bar of a window's own menus, each built as
// it opens; the menus' letters underlined, Alt+letter opening one (`open_by_key`);
// COSMIC's names (`MenuShape`). Changes are marked "SparkCommander patch".

use crate::{
    InteractiveElementExt as _, Selectable, Sizable,
    actions::{Cancel, SelectLeft, SelectRight},
    ActiveTheme as _,
    button::{Button, ButtonCustomVariant, ButtonVariant, ButtonVariants},
    global_state::GlobalState,
    h_flex,
    menu::PopupMenu,
    menu::popup_menu::{MenuMnemonics, hot_text, is_letter, letters_shown, typed_letter},
};
use gpui::{
    App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, OwnedMenu, ParentElement,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, anchored,
    deferred, div, prelude::FluentBuilder, px,
};

const CONTEXT: &str = "AppMenuBar";

/// SparkCommander patch: builds a window's own menu each time it opens.
pub type MenuBuilder =
    std::rc::Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// SparkCommander patch: the app's menu, or a window's own.
enum Items {
    App(OwnedMenu),
    Built(MenuBuilder),
}
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
    ]);
}

/// The application menu bar, for Windows and Linux.
pub struct AppMenuBar {
    menus: Vec<Entity<AppMenu>>,
    /// SparkCommander patch: the menus' names, for their letters.
    names: Vec<SharedString>,
    selected_index: Option<usize>,
    action_context: Option<FocusHandle>,
    /// SparkCommander patch: the open menu was opened by Alt and its letter.
    keyed: bool,
}

impl AppMenuBar {
    /// Create a new app menu bar.
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let mut this = Self {
                selected_index: None,
                action_context: None,
                keyed: false,
                menus: Vec::new(),
                names: Vec::new(),
            };
            this.reload(cx);
            this
        })
    }

    /// SparkCommander patch: a bar of a window's own menus instead of the app's.
    pub fn built(menus: Vec<(SharedString, MenuBuilder)>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let menu_bar = cx.entity();
            let names = menus.iter().map(|(name, _)| name.clone()).collect();
            let menus = menus.into_iter().enumerate();
            Self {
                names,
                selected_index: None,
                action_context: None,
                keyed: false,
                menus: menus
                    .map(|(ix, (name, build))| {
                        let items = Items::Built(build);
                        cx.new(|_| AppMenu::with_items(ix, name, items, menu_bar.clone()))
                    })
                    .collect(),
            }
        })
    }

    /// Reload the menus from the app.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let menu_bar = cx.entity();
        let menus: Vec<OwnedMenu> = GlobalState::global(cx)
            .app_menus()
            .iter()
            .cloned()
            .collect();
        self.names = menus.iter().map(|menu| menu.name.clone()).collect();
        self.menus = menus
            .iter()
            .enumerate()
            .map(|(ix, menu)| AppMenu::new(ix, menu, menu_bar.clone(), cx))
            .collect();
        self.selected_index = None;
        self.action_context = None;
        cx.notify();
    }

    fn on_move_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_index) = self.selected_index else {
            return;
        };

        let new_ix = if selected_index == 0 {
            self.menus.len().saturating_sub(1)
        } else {
            selected_index.saturating_sub(1)
        };
        self.set_selected_index(Some(new_ix), window, cx);
    }

    fn on_move_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected_index) = self.selected_index else {
            return;
        };

        let new_ix = if selected_index + 1 >= self.menus.len() {
            0
        } else {
            selected_index + 1
        };
        self.set_selected_index(Some(new_ix), window, cx);
    }

    fn on_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.set_selected_index(None, window, cx);
    }

    fn set_selected_index(
        &mut self,
        ix: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_index.is_none() && ix.is_some() {
            self.action_context = window.focused(cx);
        } else if ix.is_none() {
            self.keyed = false;
            if let Some(action_context) = self.action_context.as_ref() {
                action_context.focus(window, cx);
            }
            self.action_context = None;
        }

        self.selected_index = ix;
        cx.notify();
    }

    /// SparkCommander patch: the menus' names as shown and their letters; none without a `MenuMnemonics`.
    fn hot(&self, cx: &App) -> Vec<(String, Option<usize>)> {
        let Some(mnemonics) = cx.try_global::<MenuMnemonics>() else { return Vec::new() };
        (mnemonics.0)(&self.names.iter().map(|name| name.as_ref()).collect::<Vec<_>>(), true)
    }

    /// SparkCommander patch: Alt and a menu's letter opens it; whether one did.
    pub fn open_by_key(&mut self, keystroke: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = keystroke.modifiers;
        if !held.alt || held.control || held.platform || held.function || held.shift {
            return false;
        }
        let Some(letter) = typed_letter(keystroke) else { return false };
        let Some(ix) = self.hot(cx).iter().position(|(shown, at)| is_letter(shown, *at, letter)) else { return false };
        self.keyed = true;
        self.set_selected_index(Some(ix), window, cx);
        true
    }

    /// SparkCommander patch: opens the first menu, as by Alt and its letter (F9, as Midnight Commander's).
    pub fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menus.is_empty() {
            self.keyed = true;
            self.set_selected_index(Some(0), window, cx);
        }
    }

    #[inline]
    fn has_activated_menu(&self) -> bool {
        self.selected_index.is_some()
    }
}

impl Render for AppMenuBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("app-menu-bar")
            .role(Role::MenuBar)
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_cancel))
            .size_full()
            .gap_x_1()
            .overflow_x_scroll()
            .lock_scroll_axis()
            .children(self.menus.clone())
    }
}

/// A menu in the menu bar.
pub(super) struct AppMenu {
    menu_bar: Entity<AppMenuBar>,
    ix: usize,
    name: SharedString,
    items: Items,
    popup_menu: Option<Entity<PopupMenu>>,

    _subscription: Option<Subscription>,
}

impl AppMenu {
    pub(super) fn new(
        ix: usize,
        menu: &OwnedMenu,
        menu_bar: Entity<AppMenuBar>,
        cx: &mut App,
    ) -> Entity<Self> {
        let items = Items::App(menu.clone());
        cx.new(|_| Self::with_items(ix, menu.name.clone(), items, menu_bar))
    }

    fn with_items(
        ix: usize,
        name: SharedString,
        items: Items,
        menu_bar: Entity<AppMenuBar>,
    ) -> Self {
        Self {
            ix,
            menu_bar,
            name,
            items,
            popup_menu: None,
            _subscription: None,
        }
    }

    /// Whether this menu's popup is the one the menu bar currently has open.
    fn is_open(&self, cx: &App) -> bool {
        self.menu_bar.read(cx).selected_index == Some(self.ix)
    }

    fn build_popup_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PopupMenu> {
        let action_context = self.menu_bar.read(cx).action_context.clone();
        let popup_menu = match self.popup_menu.as_ref() {
            None => {
                // SparkCommander patch: room for long menus (the default limit is half the
                // window, at most 450px).
                let max_height = window.viewport_size().height - px(48.);
                let popup_menu = match &self.items {
                    Items::App(menu) => {
                        let items = menu.items.clone();
                        PopupMenu::build(window, cx, |menu, window, cx| {
                            menu.mnemonics(true).with_menu_items(items, window, cx).max_h(max_height)
                        })
                    }
                    Items::Built(build) => {
                        let build = build.clone();
                        PopupMenu::build(window, cx, move |menu, window, cx| {
                            build(menu.mnemonics(true), window, cx).max_h(max_height)
                        })
                    }
                };
                popup_menu.update(cx, |menu, cx| {
                    menu.set_action_context(action_context.clone(), cx);
                });
                self._subscription =
                    Some(cx.subscribe_in(&popup_menu, window, Self::handle_dismiss));
                self.popup_menu = Some(popup_menu.clone());

                popup_menu
            }
            Some(menu) => {
                menu.update(cx, |menu, cx| {
                    menu.set_action_context(action_context.clone(), cx);
                });
                menu.clone()
            }
        };

        let keyed = self.menu_bar.read(cx).keyed;
        popup_menu.update(cx, |menu, _| menu.keyed = keyed);
        let focus_handle = popup_menu.read(cx).focus_handle(cx);
        if !focus_handle.contains_focused(window, cx) {
            focus_handle.focus(window, cx);
        }

        popup_menu
    }

    fn handle_dismiss(
        &mut self,
        _: &Entity<PopupMenu>,
        _: &DismissEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._subscription.take();
        self.popup_menu.take();
        self.menu_bar.update(cx, |state, cx| {
            state.on_cancel(&Cancel, window, cx);
        });
    }

    fn handle_trigger_click(
        &mut self,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, ClickEvent::Mouse(_)) {
            return;
        }

        self.toggle(window, cx);
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_open = self.is_open(cx);
        _ = self.menu_bar.update(cx, |state, cx| {
            // SparkCommander patch: opened by the pointer, its letters unseen (`MnemonicsOnAlt`).
            state.keyed = false;
            let new_ix = if is_open { None } else { Some(self.ix) };
            state.set_selected_index(new_ix, window, cx);
        });
    }

    fn handle_hover(&mut self, hovered: &bool, window: &mut Window, cx: &mut Context<Self>) {
        if !*hovered {
            return;
        }

        let has_activated_menu = self.menu_bar.read(cx).has_activated_menu();
        if !has_activated_menu {
            return;
        }

        _ = self.menu_bar.update(cx, |state, cx| {
            state.set_selected_index(Some(self.ix), window, cx);
        });
    }
}

impl Render for AppMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_open = self.is_open(cx);
        // SparkCommander patch: a window's own menu is built anew as it opens,
        // as what it shows may have changed.
        if !is_open && matches!(self.items, Items::Built(_)) {
            self.popup_menu = None;
            self._subscription = None;
        }

        // SparkCommander patch: an open menu's name in the accent, as KDE's; Windows 11's
        // the faint fill of the item under the pointer.
        let fluent = cx.try_global::<crate::NativeControls>().is_some_and(|native| native.card.is_some());
        // SparkCommander patch: GTK's open title as the theme draws it, see `ToolkitControls::menus`.
        let gtk = crate::toolkit::menus(cx);
        // SparkCommander patch: see `MenuShape`.
        let pill = gtk.is_none() && super::popup_menu::menu_shape(cx).is_some();
        // SparkCommander patch: the name with its letter underlined.
        let hot = self.menu_bar.read(cx).hot(cx).into_iter().nth(self.ix);
        let shown = letters_shown(self.menu_bar.read(cx).keyed, window, cx);
        let theme = cx.theme();
        let colors = match &gtk {
            Some((_, menus)) => ButtonCustomVariant::new(cx)
                .color(theme.transparent)
                .foreground(if is_open { menus.open_text } else { theme.foreground })
                .hover(theme.transparent)
                .active(theme.transparent),
            None if pill => ButtonCustomVariant::new(cx).color(theme.transparent).foreground(theme.primary).hover(theme.accent).active(theme.accent),
            None => ButtonCustomVariant::new(cx)
                .color(theme.transparent)
                .foreground(match is_open && !fluent {
                    true => theme.primary_foreground,
                    false => theme.foreground,
                })
                // WinUI's SubtleFillColorSecondary: the menu's own hover colour vanished on the bar.
                .hover(if fluent { theme.foreground.opacity(0.06) } else { theme.accent })
                .active(if fluent { theme.foreground.opacity(0.06) } else { theme.primary }),
        };
        div()
            .id(self.ix)
            .relative()
            .when_some(gtk.filter(|_| is_open), |this, (scale, menus)| {
                this.child(crate::toolkit::slices(scale, menus.open).absolute().inset_0())
            })
            .child(
                Button::new("menu")
                    .small()
                    .py_0p5()
                    .compact()
                    .with_variant(ButtonVariant::Custom(colors))
                    .when(pill, |button| button.rounded(cx.theme().radius_full()))
                    .map(|button| match hot {
                        Some((name, at)) => button.child(hot_text(name.into(), at.filter(|_| shown))),
                        None => button.label(self.name.clone()),
                    })
                    .open(is_open)
                    .on_mouse_down(
                        MouseButton::Left,
                        window.listener_for(&cx.entity(), move |this, _, window, cx| {
                            // Stop propagation to avoid dragging the window.
                            window.prevent_default();
                            cx.stop_propagation();
                            this.toggle(window, cx);
                        }),
                    )
                    .on_click(cx.listener(Self::handle_trigger_click)),
            )
            .on_hover(cx.listener(Self::handle_hover))
            .when(is_open, |this| {
                this.child(deferred(
                    anchored()
                        .anchor(gpui::Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .size_full()
                                .occlude()
                                .top_1()
                                .child(self.build_popup_menu(window, cx)),
                        ),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::TestAppContext;

    struct TestRoot {
        menu_bar: Entity<AppMenuBar>,
        first_focus: FocusHandle,
        second_focus: FocusHandle,
    }

    impl Render for TestRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(div().id("first").track_focus(&self.first_focus))
                .child(div().id("second").track_focus(&self.second_focus))
                .child(self.menu_bar.clone())
        }
    }

    #[gpui::test]
    fn preserves_action_context_while_switching_menus(cx: &mut TestAppContext) {
        let (root, cx) = cx.add_window_view(|window, cx| {
            let first_focus = cx.focus_handle();
            let second_focus = cx.focus_handle();
            first_focus.focus(window, cx);

            TestRoot {
                menu_bar: cx.new(|_| AppMenuBar {
                    menus: Vec::new(),
                    names: Vec::new(),
                    selected_index: None,
                    action_context: None,
                    keyed: false,
                }),
                first_focus,
                second_focus,
            }
        });

        let (menu_bar, first_focus, second_focus) = root.read_with(cx, |root, _| {
            (
                root.menu_bar.clone(),
                root.first_focus.clone(),
                root.second_focus.clone(),
            )
        });

        menu_bar.update_in(cx, |menu_bar, window, cx| {
            menu_bar.set_selected_index(Some(0), window, cx);
            assert_eq!(menu_bar.action_context.as_ref(), Some(&first_focus));

            second_focus.focus(window, cx);
            menu_bar.set_selected_index(Some(1), window, cx);
            assert_eq!(menu_bar.action_context.as_ref(), Some(&first_focus));

            menu_bar.set_selected_index(None, window, cx);
            assert!(menu_bar.action_context.is_none());
            assert_eq!(window.focused(cx).as_ref(), Some(&first_focus));

            second_focus.focus(window, cx);
            menu_bar.set_selected_index(Some(0), window, cx);
            assert_eq!(menu_bar.action_context.as_ref(), Some(&second_focus));
        });
    }
}
