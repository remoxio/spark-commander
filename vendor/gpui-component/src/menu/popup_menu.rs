// Modified for Spark Commander (Apache-2.0, section 4b): a long menu's
// scrollbar shows while it scrolls. Changes are marked "SparkCommander patch".
// Modified for SparkCommander: menus take the window's height, scroll only
// past it and show no scrollbar but GNOME's overlay one; `with_menu_items` is public; a submenu may
// run an action of its own when clicked; app menus' items take icons from a
// `MenuIcons` global; icons are 16 px; app menus' items have letters to press
// (underlined), from a `MenuMnemonics` global; GNOME's menus (`NativeControls::popover_menus`)
// open a submenu in their place, in libadwaita's sizes; COSMIC's (`MenuShape`) in its rows and corners.
// Changes are marked "SparkCommander patch".

use crate::ThemeStyled as _;
use crate::actions::{Cancel, Confirm, SelectDown, SelectUp};
use crate::actions::{SelectLeft, SelectRight};
use crate::menu::menu_item::MenuItemElement;
use crate::{ActiveTheme, ElementExt, Icon, IconName, Sizable as _, h_flex, v_flex};
use crate::{Side, Size, kbd::Kbd};
use gpui::{
    Action, Anchor, AnyElement, App, AppContext, Bounds, Context, DismissEvent, Edges, Entity,
    EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Pixels, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, WeakEntity, Window, anchored, deferred, div, prelude::FluentBuilder, px, rems,
};
use gpui::{ClickEvent, Half, MouseDownEvent, OwnedMenuItem, Point, Subscription};
use gpui_base::TestSupportExt as _;

use std::rc::Rc;

const CONTEXT: &str = "PopupMenu";

/// SparkCommander patch: GNOME's menus, see `NativeControls::popover_menus`.
fn popover_menus(cx: &App) -> bool {
    cx.try_global::<crate::NativeControls>().is_some_and(|native| native.popover_menus)
}

/// SparkCommander patch: a desktop's own menus where neither GNOME's nor a toolkit's apply
/// (COSMIC's): rows `row_height` high and touching, as wide as the menu, their label
/// `row_inset` in; separators `separator_inset` in; the menu's corners and its frame. The menu
/// bar's names in the accent, the open one on a pill.
#[derive(Clone, Copy)]
pub struct MenuShape {
    pub row_height: Pixels,
    pub row_inset: Pixels,
    pub separator_inset: Pixels,
    pub radius: Pixels,
    pub border: gpui::Hsla,
}

impl gpui::Global for MenuShape {}

/// SparkCommander patch: see `MenuShape`.
pub(crate) fn menu_shape(cx: &App) -> Option<MenuShape> {
    cx.try_global::<MenuShape>().copied()
}

/// SparkCommander patch: the icon of an app menu's action, as the app chooses.
pub struct MenuIcons(pub Rc<dyn Fn(&dyn Action) -> Option<Icon>>);

impl gpui::Global for MenuIcons {}

/// SparkCommander patch: the icon of an app menu's submenu, by its name, as the app chooses.
pub struct SubmenuIcons(pub Rc<dyn Fn(&str) -> Option<Icon>>);

impl gpui::Global for SubmenuIcons {}

/// SparkCommander patch: the letters of a menu's labels, as the app chooses (`true`:
/// the menu bar's): each label as shown and its letter's char index.
pub struct MenuMnemonics(pub Rc<dyn Fn(&[&str], bool) -> Vec<(String, Option<usize>)>>);

impl gpui::Global for MenuMnemonics {}

/// SparkCommander patch: the letters underlined only while Alt is held, or in
/// a menu opened by Alt and its letter, as GTK shows them; they work unseen.
pub struct MnemonicsOnAlt;

impl gpui::Global for MnemonicsOnAlt {}

/// SparkCommander patch: whether the letters show now: always, without `MnemonicsOnAlt`.
pub(crate) fn letters_shown(keyed: bool, window: &Window, cx: &App) -> bool {
    !cx.has_global::<MnemonicsOnAlt>() || keyed || window.modifiers().alt
}

/// SparkCommander patch: `shown`, its letter at char `at` underlined.
pub(crate) fn hot_text(shown: SharedString, at: Option<usize>) -> AnyElement {
    let Some((start, letter)) = at.and_then(|at| shown.char_indices().nth(at)) else {
        return shown.into_any_element();
    };
    let underline = gpui::HighlightStyle {
        underline: Some(gpui::UnderlineStyle { thickness: px(1.), ..Default::default() }),
        ..Default::default()
    };
    gpui::StyledText::new(shown).with_highlights([(start..start + letter.len_utf8(), underline)]).into_any_element()
}

/// SparkCommander patch: the letter a key types, lower case.
pub(crate) fn typed_letter(keystroke: &gpui::Keystroke) -> Option<char> {
    let one = |text: &str| {
        let mut chars = text.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    keystroke.key_char.as_deref().and_then(one).or_else(|| one(&keystroke.key)).and_then(|c| c.to_lowercase().next())
}

pub(crate) fn is_letter(shown: &str, at: Option<usize>, letter: char) -> bool {
    at.and_then(|at| shown.chars().nth(at)).and_then(|c| c.to_lowercase().next()) == Some(letter)
}

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
    ]);
}

/// An menu item in a popup menu.
pub enum PopupMenuItem {
    /// A menu separator item.
    Separator,
    /// A non-interactive label item.
    Label(SharedString),
    /// A standard menu item.
    Item {
        icon: Option<Icon>,
        label: SharedString,
        disabled: bool,
        checked: bool,
        is_link: bool,
        action: Option<Box<dyn Action>>,
        // For link item
        handler: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    },
    /// A menu item with custom element render.
    ElementItem {
        icon: Option<Icon>,
        disabled: bool,
        checked: bool,
        action: Option<Box<dyn Action>>,
        render: Box<dyn Fn(&mut Window, &mut App) -> AnyElement + 'static>,
        handler: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    },
    /// A submenu item that opens another popup menu.
    Submenu {
        icon: Option<Icon>,
        label: SharedString,
        disabled: bool,
        menu: Entity<PopupMenu>,
        /// SparkCommander patch: what a click on it runs, as Konsole's New Tab.
        action: Option<Box<dyn Action>>,
    },
}

impl FluentBuilder for PopupMenuItem {}
impl PopupMenuItem {
    /// Create a new menu item with the given label.
    #[inline]
    pub fn new(label: impl Into<SharedString>) -> Self {
        PopupMenuItem::Item {
            icon: None,
            label: label.into(),
            disabled: false,
            checked: false,
            action: None,
            is_link: false,
            handler: None,
        }
    }

    /// Create a new menu item with custom element render.
    #[inline]
    pub fn element<F, E>(builder: F) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        PopupMenuItem::ElementItem {
            icon: None,
            disabled: false,
            checked: false,
            action: None,
            render: Box::new(move |window, cx| builder(window, cx).into_any_element()),
            handler: None,
        }
    }

    /// Create a new submenu item that opens another popup menu.
    #[inline]
    pub fn submenu(label: impl Into<SharedString>, menu: Entity<PopupMenu>) -> Self {
        PopupMenuItem::Submenu {
            icon: None,
            label: label.into(),
            disabled: false,
            menu,
            action: None,
        }
    }

    /// Create a separator menu item.
    #[inline]
    pub fn separator() -> Self {
        PopupMenuItem::Separator
    }

    /// Creates a label menu item.
    #[inline]
    pub fn label(label: impl Into<SharedString>) -> Self {
        PopupMenuItem::Label(label.into())
    }

    /// Set the icon for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`], [`PopupMenuItem::ElementItem`] and [`PopupMenuItem::Submenu`].
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        match &mut self {
            PopupMenuItem::Item { icon: i, .. } => {
                *i = Some(icon.into());
            }
            PopupMenuItem::ElementItem { icon: i, .. } => {
                *i = Some(icon.into());
            }
            PopupMenuItem::Submenu { icon: i, .. } => {
                *i = Some(icon.into());
            }
            _ => {}
        }
        self
    }

    /// Set the action for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`] and [`PopupMenuItem::ElementItem`].
    pub fn action(mut self, action: Box<dyn Action>) -> Self {
        match &mut self {
            PopupMenuItem::Item { action: a, .. } => {
                *a = Some(action);
            }
            PopupMenuItem::ElementItem { action: a, .. } => {
                *a = Some(action);
            }
            _ => {}
        }
        self
    }

    /// Set the disabled state for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`], [`PopupMenuItem::ElementItem`] and [`PopupMenuItem::Submenu`].
    pub fn disabled(mut self, disabled: bool) -> Self {
        match &mut self {
            PopupMenuItem::Item { disabled: d, .. } => {
                *d = disabled;
            }
            PopupMenuItem::ElementItem { disabled: d, .. } => {
                *d = disabled;
            }
            PopupMenuItem::Submenu { disabled: d, .. } => {
                *d = disabled;
            }
            _ => {}
        }
        self
    }

    /// Set checked state for the menu item.
    ///
    /// NOTE: If `check_side` is [`Side::Left`], the icon will replace with a check icon.
    pub fn checked(mut self, checked: bool) -> Self {
        match &mut self {
            PopupMenuItem::Item { checked: c, .. } => {
                *c = checked;
            }
            PopupMenuItem::ElementItem { checked: c, .. } => {
                *c = checked;
            }
            _ => {}
        }
        self
    }

    /// Add a click handler for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`] and [`PopupMenuItem::ElementItem`].
    pub fn on_click<F>(mut self, handler: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        match &mut self {
            PopupMenuItem::Item { handler: h, .. } => {
                *h = Some(Rc::new(handler));
            }
            PopupMenuItem::ElementItem { handler: h, .. } => {
                *h = Some(Rc::new(handler));
            }
            _ => {}
        }
        self
    }

    /// Create a link menu item.
    #[inline]
    pub fn link(label: impl Into<SharedString>, href: impl Into<String>) -> Self {
        let href = href.into();
        PopupMenuItem::Item {
            icon: None,
            label: label.into(),
            disabled: false,
            checked: false,
            action: None,
            is_link: true,
            handler: Some(Rc::new(move |_, _, cx| cx.open_url(&href))),
        }
    }

    #[inline]
    fn is_clickable(&self) -> bool {
        !matches!(self, PopupMenuItem::Separator)
            && matches!(
                self,
                PopupMenuItem::Item {
                    disabled: false,
                    ..
                } | PopupMenuItem::ElementItem {
                    disabled: false,
                    ..
                } | PopupMenuItem::Submenu {
                    disabled: false,
                    ..
                }
            )
    }

    #[inline]
    fn is_separator(&self) -> bool {
        matches!(self, PopupMenuItem::Separator)
    }

    fn has_left_icon(&self, check_side: Side) -> bool {
        match self {
            PopupMenuItem::Item { icon, checked, .. } => {
                icon.is_some() || (check_side.is_left() && *checked)
            }
            PopupMenuItem::ElementItem { icon, checked, .. } => {
                icon.is_some() || (check_side.is_left() && *checked)
            }
            PopupMenuItem::Submenu { icon, .. } => icon.is_some(),
            _ => false,
        }
    }

    #[inline]
    fn is_checked(&self) -> bool {
        match self {
            PopupMenuItem::Item { checked, .. } => *checked,
            PopupMenuItem::ElementItem { checked, .. } => *checked,
            _ => false,
        }
    }

    fn a11y_label(&self) -> Option<SharedString> {
        match self {
            PopupMenuItem::Item { label, .. }
            | PopupMenuItem::Label(label)
            | PopupMenuItem::Submenu { label, .. } => Some(label.clone()),
            PopupMenuItem::Separator | PopupMenuItem::ElementItem { .. } => None,
        }
    }
}

pub struct PopupMenu {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) menu_items: Vec<PopupMenuItem>,
    /// The focus handle of Entity to handle actions.
    pub(crate) action_context: Option<FocusHandle>,
    /// The focus to restore on dismiss. Unlike `action_context`, this does not
    /// change where actions are dispatched: they still bubble from the menu's
    /// own focus path (through the trigger element's ancestors).
    pub(crate) previous_focus_handle: Option<FocusHandle>,
    /// A focus handle on the trigger's dispatch path, so shortcut hints can
    /// resolve against the key contexts the menu's actions bubble through on
    /// the very frame the menu opens. GPUI looks a handle up in the previously
    /// rendered frame, and the trigger was in it when the menu was not yet.
    pub(crate) trigger_focus_handle: Option<FocusHandle>,
    /// SparkCommander patch: the button a drop-down menu opened from, where it was drawn.
    pub(crate) trigger_bounds: Option<std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>>,
    selected_index: Option<usize>,
    min_width: Option<Pixels>,
    max_width: Option<Pixels>,
    max_height: Option<Pixels>,
    bounds: Bounds<Pixels>,
    size: Size,
    check_side: Side,

    /// The parent menu of this menu, if this is a submenu
    parent_menu: Option<WeakEntity<Self>>,
    external_link_icon: bool,
    scroll_handle: ScrollHandle,
    // This will update on render
    submenu_anchor: (Anchor, Pixels),

    /// Paint priority for this menu layer. The top-level menu starts at 1 and
    /// each nested submenu increments it, so deeper levels are always drawn on
    /// top of shallower ones. This fixes background content (e.g. the
    /// underlying list) bleeding through multi-level submenus, which happens
    /// when nested `anchored` popovers share the same paint order.
    ///
    /// The top-level menu relies on its container (e.g. `Popover`,
    /// `ContextMenu`) to `deferred`-draw it, and each submenu is deferred once
    /// in `render_item` with `priority + 1`. Keeping a single deferred layer
    /// per level matters because GPUI caps nested deferred depth (see
    /// `prepaint_deferred_draws`).
    ///
    /// Deferring is also what lets a submenu open from a `scrollable` menu:
    /// GPUI paints a deferred draw at the window level with no inherited
    /// content mask, so the items container's `overflow_y_scroll` clip never
    /// reaches it, while the scroll offset is still baked into its anchor.
    priority: usize,

    /// SparkCommander patch: whether its items have letters (an app menu's, its submenus'
    /// too), and each item's label as shown with its letter, as last drawn.
    mnemonics: bool,
    hot: Vec<(SharedString, Option<usize>)>,
    /// SparkCommander patch: opened by a key, its letters underlined (see `MnemonicsOnAlt`); whether they are, as last drawn.
    pub(crate) keyed: bool,
    shown: bool,

    /// SparkCommander patch: GNOME's: the selected submenu shown in this menu's
    /// place; this one drawn so inside its parent, without a frame of its own.
    in_place: bool,
    embedded: bool,

    _subscriptions: Vec<Subscription>,
}

impl PopupMenu {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            action_context: None,
            previous_focus_handle: None,
            trigger_focus_handle: None,
            trigger_bounds: None,
            parent_menu: None,
            menu_items: Vec::new(),
            selected_index: None,
            min_width: None,
            max_width: None,
            max_height: None,
            check_side: Side::Left,
            bounds: Bounds::default(),
            scroll_handle: ScrollHandle::default(),
            external_link_icon: true,
            size: Size::default(),
            submenu_anchor: (Anchor::TopLeft, Pixels::ZERO),
            priority: gpui_base::POPUP_PRIORITY,
            mnemonics: false,
            hot: Vec::new(),
            keyed: false,
            shown: true,
            in_place: false,
            embedded: false,
            _subscriptions: vec![],
        }
    }

    pub fn build(
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(Self, &mut Window, &mut Context<PopupMenu>) -> Self,
    ) -> Entity<Self> {
        cx.new(|cx| {
            // SparkCommander patch: closed when its window goes to the back (a dialog
            // opened over it, another app), as GTK's popovers.
            let behind = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if !window.is_window_active() {
                    this.dismiss(&Cancel, window, cx);
                }
            });
            let mut menu = f(Self::new(cx), window, cx);
            menu._subscriptions.push(behind);
            menu
        })
    }

    /// SparkCommander patch: its items (and its submenus') get letters to press, underlined.
    pub fn mnemonics(mut self, on: bool) -> Self {
        self.mnemonics = on;
        self
    }

    fn mnemonics_on(&self, cx: &App) -> bool {
        self.mnemonics || self.parent_menu.as_ref().and_then(|parent| parent.upgrade()).is_some_and(|parent| parent.read(cx).mnemonics_on(cx))
    }

    /// SparkCommander patch: whether it or the menu it hangs from was opened by a key.
    fn keyed_on(&self, cx: &App) -> bool {
        self.keyed || self.parent_menu.as_ref().and_then(|parent| parent.upgrade()).is_some_and(|parent| parent.read(cx).keyed_on(cx))
    }

    /// SparkCommander patch: the item with the letter typed, as a click on it (a submenu opens).
    fn on_letter(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        if held.control || held.alt || held.platform || held.function {
            return;
        }
        let Some(letter) = typed_letter(&event.keystroke) else { return };
        let Some(ix) = self.hot.iter().position(|(shown, at)| is_letter(shown, *at, letter)) else { return };
        cx.stop_propagation();
        match self.menu_items.get(ix) {
            Some(PopupMenuItem::Submenu { disabled: false, action: None, .. }) => {
                self.set_selected_index(ix, cx);
                self._select_submenu(window, cx);
            }
            Some(PopupMenuItem::Submenu { disabled: false, action: Some(_), .. }) => self.on_click(ix, window, cx),
            Some(item) if item.is_clickable() => self.on_click(ix, window, cx),
            _ => {}
        }
    }

    /// Set the focus handle of Entity to handle actions.
    ///
    /// When the menu is dismissed or before an action is triggered, the focus will be returned to this handle.
    ///
    /// Then the action will be dispatched to this handle.
    /// Submenus without their own action context use the nearest parent's
    /// explicit context for actions and shortcut hints.
    pub fn action_context(mut self, handle: FocusHandle) -> Self {
        self.action_context = Some(handle);
        self
    }

    pub(crate) fn set_action_context(
        &mut self,
        action_context: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.action_context = action_context.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_action_context(action_context.clone(), cx);
                });
            }
        }
    }

    /// Set the focus to restore when the menu is dismissed, without changing
    /// where actions are dispatched.
    pub(crate) fn set_previous_focus(
        &mut self,
        handle: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.previous_focus_handle = handle.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_previous_focus(handle.clone(), cx);
                });
            }
        }
    }

    /// Set the focus handle on the trigger's dispatch path that shortcut hints
    /// resolve against, without changing focus or where actions are dispatched.
    pub(crate) fn set_trigger_focus(
        &mut self,
        handle: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.trigger_focus_handle = handle.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_trigger_focus(handle.clone(), cx);
                });
            }
        }
    }

    /// Set min width of the popup menu, default is 120px
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = Some(width.into());
        self
    }

    /// Set max width of the popup menu, default is 500px
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self
    }

    /// Set max height of the popup menu, default is half of the window height
    pub fn max_h(mut self, height: impl Into<Pixels>) -> Self {
        self.max_height = Some(height.into());
        self
    }

    /// SparkCommander patch: no effect; every menu scrolls only past the window's height.
    pub fn scrollable(self, _scrollable: bool) -> Self {
        self
    }

    /// Set the side to show check icon, default is `Side::Left`.
    pub fn check_side(mut self, side: Side) -> Self {
        self.check_side = side;
        self
    }

    /// Set the menu to show external link icon, default is true.
    pub fn external_link_icon(mut self, visible: bool) -> Self {
        self.external_link_icon = visible;
        self
    }

    /// Add Menu Item
    pub fn menu(self, label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        self.menu_with_disabled(label, action, false)
    }

    /// Add Menu Item with enable state
    pub fn menu_with_enable(
        mut self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        enable: bool,
    ) -> Self {
        self.add_menu_item(label, None, action, !enable, false);
        self
    }

    /// Add Menu Item with disabled state
    pub fn menu_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.add_menu_item(label, None, action, disabled, false);
        self
    }

    /// Add label
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.menu_items.push(PopupMenuItem::label(label.into()));
        self
    }

    /// Add Menu to open link
    pub fn link(self, label: impl Into<SharedString>, href: impl Into<String>) -> Self {
        self.link_with_disabled(label, href, false)
    }

    /// Add Menu to open link with disabled state
    pub fn link_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        href: impl Into<String>,
        disabled: bool,
    ) -> Self {
        let href = href.into();
        self.menu_items
            .push(PopupMenuItem::link(label, href).disabled(disabled));
        self
    }

    /// Add Menu to open link
    pub fn link_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        href: impl Into<String>,
    ) -> Self {
        self.link_with_icon_and_disabled(label, icon, href, false)
    }

    /// Add Menu to open link with icon and disabled state
    fn link_with_icon_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        href: impl Into<String>,
        disabled: bool,
    ) -> Self {
        let href = href.into();
        self.menu_items.push(
            PopupMenuItem::link(label, href)
                .icon(icon)
                .disabled(disabled),
        );
        self
    }

    /// Add Menu Item with Icon.
    pub fn menu_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
    ) -> Self {
        self.menu_with_icon_and_disabled(label, icon, action, false)
    }

    /// Add Menu Item with Icon and disabled state
    pub fn menu_with_icon_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.add_menu_item(label, Some(icon.into()), action, disabled, false);
        self
    }

    /// Add Menu Item with check icon
    pub fn menu_with_check(
        self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.menu_with_check_and_disabled(label, checked, action, false)
    }

    /// Add Menu Item with check icon and disabled state
    pub fn menu_with_check_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.add_menu_item(label, None, action, disabled, checked);
        self
    }

    /// Add Menu Item with custom element render.
    pub fn menu_element<F, E>(self, action: Box<dyn Action>, builder: F) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check(false, action, builder)
    }

    /// Add Menu Item with custom element render with disabled state.
    pub fn menu_element_with_disabled<F, E>(
        self,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check_and_disabled(false, action, disabled, builder)
    }

    /// Add Menu Item with custom element render with icon.
    pub fn menu_element_with_icon<F, E>(
        self,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_icon_and_disabled(icon, action, false, builder)
    }

    /// Add Menu Item with custom element render with check state
    pub fn menu_element_with_check<F, E>(
        self,
        checked: bool,
        action: Box<dyn Action>,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check_and_disabled(checked, action, false, builder)
    }

    /// Add Menu Item with custom element render with icon and disabled state
    fn menu_element_with_icon_and_disabled<F, E>(
        mut self,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_items.push(
            PopupMenuItem::element(builder)
                .action(action)
                .icon(icon)
                .disabled(disabled),
        );
        self
    }

    /// Add Menu Item with custom element render with check state and disabled state
    fn menu_element_with_check_and_disabled<F, E>(
        mut self,
        checked: bool,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_items.push(
            PopupMenuItem::element(builder)
                .action(action)
                .checked(checked)
                .disabled(disabled),
        );
        self
    }

    /// Add a separator Menu Item
    pub fn separator(mut self) -> Self {
        if self.menu_items.is_empty() {
            return self;
        }

        if let Some(PopupMenuItem::Separator) = self.menu_items.last() {
            return self;
        }

        self.menu_items.push(PopupMenuItem::separator());
        self
    }

    /// Add a Submenu
    pub fn submenu(
        self,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.submenu_with_icon(None, label, window, cx, f)
    }

    /// Add a Submenu item with icon
    pub fn submenu_with_icon(
        mut self,
        icon: Option<Icon>,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        let submenu = PopupMenu::build(window, cx, f);
        let parent_menu = cx.entity().downgrade();
        let parent_priority = self.priority;
        submenu.update(cx, |view, _| {
            view.parent_menu = Some(parent_menu);
            view.priority = parent_priority + 1;
        });

        self.menu_items.push(
            PopupMenuItem::submenu(label, submenu).when_some(icon, |this, icon| this.icon(icon)),
        );
        self
    }

    /// Add menu item.
    pub fn item(mut self, item: impl Into<PopupMenuItem>) -> Self {
        let item: PopupMenuItem = item.into();
        self.menu_items.push(item);
        self
    }

    /// Replace all menu items by re-running a builder on this menu, keeping its
    /// identity (focus, parent menu, layer priority).
    ///
    /// For menus whose content arrives asynchronously after the menu is shown,
    /// e.g. swapping a "loading…" placeholder for the loaded items:
    ///
    /// ```ignore
    /// cx.spawn_in(window, async move |menu, cx| {
    ///     let items = fetch_items().await;
    ///     _ = menu.update_in(cx, |menu, window, cx| {
    ///         menu.rebuild(window, cx, |menu, _, _| {
    ///             items.into_iter().fold(menu, |menu, item| {
    ///                 menu.menu(item.label, Box::new(item.action))
    ///             })
    ///         });
    ///     });
    /// })
    /// .detach();
    /// ```
    pub fn rebuild(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) {
        let mut menu = std::mem::replace(self, Self::new(cx));
        menu.menu_items.clear();
        menu.selected_index = None;
        *self = f(menu, window, cx);
        cx.notify();
    }

    fn add_menu_item(
        &mut self,
        label: impl Into<SharedString>,
        icon: Option<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
        checked: bool,
    ) -> &mut Self {
        self.menu_items.push(
            PopupMenuItem::new(label)
                .when_some(icon, |item, icon| item.icon(icon))
                .disabled(disabled)
                .checked(checked)
                .action(action),
        );
        self
    }

    // SparkCommander patch: public, so a ☰ button's menu holds the app's menus as the menu bar does.
    pub fn with_menu_items<I>(
        mut self,
        items: impl IntoIterator<Item = I>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self
    where
        I: Into<OwnedMenuItem>,
    {
        for item in items {
            match item.into() {
                OwnedMenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    // SparkCommander patch: an icon where the app gives one, a checked item's beside its check.
                    let icon = cx.try_global::<MenuIcons>().and_then(|icons| (icons.0)(action.as_ref()));
                    self.add_menu_item(name, icon, action.boxed_clone(), disabled, checked);
                }
                OwnedMenuItem::Separator => {
                    self = self.separator();
                }
                // SparkCommander patch: a submenu whose first item is its own name runs that
                // when clicked, and lists the items after it (and a separator).
                // GNOME's opens on a click, so lists that item too.
                OwnedMenuItem::Submenu(submenu) => {
                    let own = match submenu.items.first() {
                        Some(OwnedMenuItem::Action { name, action, disabled: false, .. }) if *name == submenu.name && !popover_menus(cx) => Some(action.boxed_clone()),
                        _ => None,
                    };
                    let mut items = submenu.items.clone();
                    if own.is_some() {
                        let skip = if matches!(items.get(1), Some(OwnedMenuItem::Separator)) { 2 } else { 1 };
                        items.drain(..skip);
                    }
                    // Its own action's icon, as the item would have alone; else the app's for its name.
                    let icon = own.as_ref().and_then(|own| cx.try_global::<MenuIcons>().and_then(|icons| (icons.0)(own.as_ref())));
                    let icon = icon.or_else(|| cx.try_global::<SubmenuIcons>().and_then(|icons| (icons.0)(&submenu.name)));
                    self = self.submenu_with_icon(icon, submenu.name, window, cx, move |menu, window, cx| {
                        menu.with_menu_items(items.clone(), window, cx)
                    });
                    if let Some(PopupMenuItem::Submenu { action, .. }) = self.menu_items.last_mut() {
                        *action = own;
                    }
                }
                OwnedMenuItem::SystemMenu(_) => {}
            }
        }

        self
    }

    pub(crate) fn active_submenu(&self) -> Option<Entity<PopupMenu>> {
        if let Some(ix) = self.selected_index {
            if let Some(item) = self.menu_items.get(ix) {
                return match item {
                    PopupMenuItem::Submenu { menu, .. } => Some(menu.clone()),
                    _ => None,
                };
            }
        }

        None
    }

    pub fn is_empty(&self) -> bool {
        self.menu_items.is_empty()
    }

    fn clickable_menu_items(&self) -> impl Iterator<Item = (usize, &PopupMenuItem)> {
        self.menu_items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_clickable())
    }

    fn on_click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.prevent_default();
        self.selected_index = Some(ix);
        self.confirm(&Confirm { secondary: false }, window, cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected_index {
            Some(index) => {
                let item = self.menu_items.get(index);
                match item {
                    Some(PopupMenuItem::Item {
                        handler, action, ..
                    }) => {
                        if let Some(handler) = handler {
                            handler(&ClickEvent::default(), window, cx);
                        } else if let Some(action) = action.as_ref() {
                            self.dispatch_confirm_action(action, window, cx);
                        }

                        self.dismiss(&Cancel, window, cx)
                    }
                    Some(PopupMenuItem::ElementItem {
                        handler, action, ..
                    }) => {
                        if let Some(handler) = handler {
                            handler(&ClickEvent::default(), window, cx);
                        } else if let Some(action) = action.as_ref() {
                            self.dispatch_confirm_action(action, window, cx);
                        }
                        self.dismiss(&Cancel, window, cx)
                    }
                    // SparkCommander patch: a submenu's own action.
                    Some(PopupMenuItem::Submenu {
                        action: Some(action),
                        ..
                    }) => {
                        self.dispatch_confirm_action(action, window, cx);
                        self.dismiss(&Cancel, window, cx)
                    }
                    // SparkCommander patch: GNOME's submenu opens in the menu's place.
                    Some(PopupMenuItem::Submenu { .. }) if popover_menus(cx) => {
                        self._select_submenu(window, cx);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn dispatch_confirm_action(
        &self,
        action: &Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(context) = self.resolved_action_context(cx) {
            context.focus(window, cx);
        }

        window.dispatch_action(action.boxed_clone(), cx);
    }

    /// SparkCommander patch: on macOS, shows the built menu as an `NSMenu` at
    /// `position`, see `MacControls`, unless an item draws itself; whether it did.
    /// The item picked runs as a click on it would.
    #[cfg(target_os = "macos")]
    pub(crate) fn show_native(
        menu: &Entity<PopupMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !cx.has_global::<crate::MacControls>() {
            return false;
        }
        let Some(entries) = Self::native_entries(menu, window, cx) else {
            return false;
        };
        let menu = menu.clone();
        crate::native_menu::pop_up_entries(entries, position, window, cx, move |path, window, cx| {
            Self::activate_path(&menu, &path, window, cx)
        });
        true
    }

    #[cfg(target_os = "macos")]
    fn native_entries(
        menu: &Entity<PopupMenu>,
        window: &Window,
        cx: &App,
    ) -> Option<Vec<crate::native_menu::NativeEntry>> {
        use crate::native_menu::NativeEntry;
        let this = menu.read(cx);
        this.menu_items
            .iter()
            .map(|item| {
                Some(match item {
                    PopupMenuItem::Separator => NativeEntry::Separator,
                    PopupMenuItem::Label(label) => NativeEntry::Header(label.clone()),
                    PopupMenuItem::Item { icon, label, disabled, checked, action, .. } => NativeEntry::Item {
                        label: label.clone(),
                        disabled: *disabled,
                        checked: *checked,
                        icon: icon.clone(),
                        key: action.as_ref().and_then(|action| this.native_key(action.as_ref(), window, cx)),
                    },
                    PopupMenuItem::ElementItem { .. } => return None,
                    PopupMenuItem::Submenu { label, disabled, menu, .. } => NativeEntry::Submenu {
                        label: label.clone(),
                        disabled: *disabled,
                        items: Self::native_entries(menu, window, cx)?,
                    },
                })
            })
            .collect()
    }

    /// An action's shortcut, looked up as the drawn menu's hint is; one keystroke only.
    #[cfg(target_os = "macos")]
    fn native_key(&self, action: &dyn Action, window: &Window, cx: &App) -> Option<gpui::Keystroke> {
        let action_context = self.resolved_action_context(cx);
        let binding = [action_context.as_ref(), self.trigger_focus_handle.as_ref(), self.previous_focus_handle.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|handle| window.highest_precedence_binding_for_action_in(action, handle))
            .or_else(|| window.highest_precedence_binding_for_action_in_context(action, gpui::KeyContext::default()))?;
        match binding.keystrokes() {
            [stroke] => Some(stroke.inner().clone()),
            _ => None,
        }
    }

    #[cfg(target_os = "macos")]
    fn activate_path(menu: &Entity<PopupMenu>, path: &[usize], window: &mut Window, cx: &mut App) {
        let Some((&ix, rest)) = path.split_first() else {
            return;
        };
        let submenu = match menu.read(cx).menu_items.get(ix) {
            Some(PopupMenuItem::Submenu { menu, .. }) => Some(menu.clone()),
            _ => None,
        };
        match submenu {
            Some(submenu) => Self::activate_path(&submenu, rest, window, cx),
            None => menu.update(cx, |this, cx| {
                this.selected_index = Some(ix);
                this.confirm(&Confirm { secondary: false }, window, cx);
            }),
        }
    }

    fn resolved_action_context(&self, cx: &App) -> Option<FocusHandle> {
        self.action_context.clone().or_else(|| {
            let parent = self.parent_menu.as_ref()?.upgrade()?;
            parent.read(cx).resolved_action_context(cx)
        })
    }

    fn set_selected_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.selected_index != Some(ix) {
            self.selected_index = Some(ix);
            self.scroll_handle.scroll_to_item(ix);
            cx.notify();
        }
    }

    /// The highlighted item, as the arrow keys leave it.
    pub fn highlighted(&self) -> Option<usize> {
        self.selected_index
    }

    /// Highlights item `ix`, as the arrow keys do.
    pub fn highlight(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.set_selected_index(ix, cx);
    }

    /// Chooses item `ix`, as Enter does.
    pub fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_index = Some(ix);
        self.confirm(&Confirm { secondary: false }, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let ix = self.selected_index.unwrap_or(0);

        if let Some((prev_ix, _)) = self
            .menu_items
            .iter()
            .enumerate()
            .rev()
            .find(|(i, item)| *i < ix && item.is_clickable())
        {
            self.set_selected_index(prev_ix, cx);
            return;
        }

        let last_clickable_ix = self.clickable_menu_items().last().map(|(ix, _)| ix);
        self.set_selected_index(last_clickable_ix.unwrap_or(0), cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(ix) = self.selected_index else {
            self.set_selected_index(0, cx);
            return;
        };

        if let Some((next_ix, _)) = self
            .menu_items
            .iter()
            .enumerate()
            .find(|(i, item)| *i > ix && item.is_clickable())
        {
            self.set_selected_index(next_ix, cx);
            return;
        }

        self.set_selected_index(0, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        // SparkCommander patch: GNOME's submenu goes back to its parent's items.
        if popover_menus(cx) {
            if !self.back_to_parent(window, cx) && self.parent_menu.is_none() {
                cx.propagate();
            }
            return;
        }
        let handled = if matches!(self.submenu_anchor.0, Anchor::TopLeft | Anchor::BottomLeft) {
            self._unselect_submenu(window, cx)
        } else {
            self._select_submenu(window, cx)
        };

        if self.parent_side(cx).is_left() {
            self._focus_parent_menu(window, cx);
        }

        if handled {
            return;
        }

        // For parent AppMenuBar to handle.
        if self.parent_menu.is_none() {
            cx.propagate();
        }
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        if popover_menus(cx) {
            if !self._select_submenu(window, cx) && self.parent_menu.is_none() {
                cx.propagate();
            }
            return;
        }
        let handled = if matches!(self.submenu_anchor.0, Anchor::TopLeft | Anchor::BottomLeft) {
            self._select_submenu(window, cx)
        } else {
            self._unselect_submenu(window, cx)
        };

        if self.parent_side(cx).is_right() {
            self._focus_parent_menu(window, cx);
        }

        if handled {
            return;
        }

        // For parent AppMenuBar to handle.
        if self.parent_menu.is_none() {
            cx.propagate();
        }
    }

    fn _select_submenu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(active_submenu) = self.active_submenu() {
            // SparkCommander patch: GNOME's in this menu's place, its first item
            // highlighted only when opened by a key, as GTK's.
            let gnome = popover_menus(cx);
            if gnome {
                self.in_place = true;
                let trigger = self.trigger_bounds.clone();
                active_submenu.update(cx, |view, _| {
                    view.embedded = true;
                    view.trigger_bounds = trigger;
                });
            }
            let first = !gnome || window.last_input_was_keyboard();
            // Focus the submenu, so that can be handle the action.
            active_submenu.update(cx, |view, cx| {
                if first {
                    view.set_selected_index(0, cx);
                }
                view.focus_handle.focus(window, cx);
            });
            cx.notify();
            return true;
        }

        return false;
    }

    fn _unselect_submenu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(active_submenu) = self.active_submenu() {
            active_submenu.update(cx, |view, cx| {
                view.selected_index = None;
                cx.notify();
            });
            return true;
        }

        return false;
    }

    /// SparkCommander patch: GNOME's: from this submenu, shown in its parent's
    /// place, back to the parent's items, its own item still highlighted.
    fn back_to_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(parent) = self.parent_menu.as_ref().and_then(|parent| parent.upgrade()) else {
            return false;
        };
        self.selected_index = None;
        parent.update(cx, |view, cx| view.close_in_place(window, cx));
        true
    }

    fn close_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_place = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn _focus_parent_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.parent_menu.as_ref() else {
            return;
        };
        let Some(parent) = parent.upgrade() else {
            return;
        };

        self.selected_index = None;
        parent.update(cx, |view, cx| {
            view.focus_handle.focus(window, cx);
            cx.notify();
        });
    }

    fn parent_side(&self, cx: &App) -> Side {
        let Some(parent) = self.parent_menu.as_ref() else {
            return Side::Left;
        };

        let Some(parent) = parent.upgrade() else {
            return Side::Left;
        };

        match parent.read(cx).submenu_anchor.0 {
            Anchor::TopLeft | Anchor::BottomLeft => Side::Left,
            Anchor::TopRight | Anchor::BottomRight => Side::Right,
            // Center anchors are not used for submenu positioning, but we must cover them.
            _ => Side::Left,
        }
    }

    /// Dismiss the menu and the entire parent chain.
    ///
    /// The submenu is closed together with its parent, same as macOS menus.
    fn dismiss(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_index = None;
        self.in_place = false;
        cx.emit(DismissEvent);

        // Focus back to the previous focused handle, unless the item's click
        // handler has already moved focus elsewhere (e.g. opened a dialog and
        // focused its input) -- stealing focus back would break that.
        let focus_moved_away =
            window.focused(cx).is_some() && !self.focus_handle.contains_focused(window, cx);
        if !focus_moved_away {
            if let Some(handle) = self
                .previous_focus_handle
                .as_ref()
                .or(self.action_context.as_ref())
            {
                window.focus(handle, cx);
            }
        }

        let Some(parent_menu) = self.parent_menu.clone() else {
            return;
        };

        // Dismiss parent menu, when this menu is dismissed
        _ = parent_menu.update(cx, |view, cx| {
            view.dismiss(&Cancel, window, cx);
        });
    }

    fn handle_dismiss(
        &mut self,
        position: &Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Do not dismiss, if click inside the parent menu
        if let Some(parent) = self.parent_menu.as_ref() {
            if let Some(parent) = parent.upgrade() {
                if parent.read(cx).bounds.contains(position) {
                    return;
                }
            }
        }

        // Do not dismiss, if there have an active submenu, the click may be
        // inside the submenu, let the submenu to handle it.
        //
        // Otherwise the submenu will be dismissed before its item's `on_click`.
        // SparkCommander patch: GNOME's only while shown in its place, not its item merely highlighted.
        if self.active_submenu().is_some() && (!popover_menus(cx) || self.in_place) {
            return;
        }

        self.dismiss(&Cancel, window, cx);
    }

    fn on_mouse_down_out(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_dismiss(&e.position, window, cx);
    }

    fn render_key_binding(
        &self,
        action: Option<Box<dyn Action>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Kbd> {
        let action = action?;

        // Each handle names a dispatch path GPUI can resolve in the previously
        // rendered frame: the explicit action target, the trigger the menu
        // opened from (already rendered when the menu first draws), the focus
        // the menu interrupted, then the menu's own path once it has been
        // rendered. A binding registered without a key context applies on
        // every path, so it is the last resort rather than the window's
        // leftover context stack, which only holds the path of whatever
        // element happened to paint last.
        let action_context = self.resolved_action_context(cx);
        [
            action_context.as_ref(),
            self.trigger_focus_handle.as_ref(),
            self.previous_focus_handle.as_ref(),
            Some(&self.focus_handle),
        ]
        .into_iter()
        .flatten()
        .find_map(|handle| Kbd::binding_for_action_in(action.as_ref(), handle, window))
        .or_else(|| Kbd::global_binding_for_action(action.as_ref(), window))
        .map(|this| {
            this.p_0()
                .flex_nowrap()
                .border_0()
                .bg(gpui::transparent_white())
        })
    }

    fn render_icon(
        has_icon: bool,
        check_column: bool,
        checked: bool,
        icon: Option<Icon>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !has_icon {
            return None;
        }

        // SparkCommander patch: where a checked item has an icon, the checks in a column of
        // their own before the icons, as Breeze's and Windows 11's menus.
        if check_column {
            let check = if checked { Icon::new(IconName::Check) } else { Icon::empty() };
            let icon = icon.unwrap_or_else(Icon::empty);
            return Some(h_flex().flex_none().gap_1().mr_1().child(check.size_4()).child(icon.size_4()).into_any_element());
        }

        let icon = if let Some(icon) = icon {
            icon.clone()
        } else if checked {
            Icon::new(IconName::Check)
        } else {
            Icon::empty()
        };

        // SparkCommander patch: 16 px and 8 px from the label, as Breeze's and Windows 11's menus.
        Some(icon.size_4().mr_1().into_any_element())
    }

    #[inline]
    fn max_width(&self) -> Pixels {
        self.max_width.unwrap_or(px(500.))
    }

    /// Calculate the anchor corner and left offset for child submenu
    fn update_submenu_menu_anchor(&mut self, window: &Window) {
        let bounds = self.bounds;
        let max_width = self.max_width();
        let (anchor, left) = if max_width + bounds.origin.x > window.bounds().size.width {
            (Anchor::TopRight, -px(16.))
        } else {
            (Anchor::TopLeft, bounds.size.width - px(8.))
        };

        let is_bottom_pos = bounds.origin.y + bounds.size.height > window.bounds().size.height;
        self.submenu_anchor = if is_bottom_pos {
            (anchor.other_side_along(gpui::Axis::Vertical), left)
        } else {
            (anchor, left)
        };
    }

    /// SparkCommander patch: item `ix`'s label, its letter underlined if it has one.
    fn hot_label(&self, ix: usize, label: &SharedString) -> AnyElement {
        match self.hot.get(ix) {
            Some((shown, at)) => hot_text(shown.clone(), at.filter(|_| self.shown)),
            None => label.clone().into_any_element(),
        }
    }

    fn render_item(
        &self,
        ix: usize,
        item: &PopupMenuItem,
        options: RenderOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MenuItemElement {
        let has_left_icon = options.has_left_icon;
        let check_column = options.check_column;
        let is_left_check = options.check_side.is_left() && item.is_checked();
        let right_check_icon = if options.check_side.is_right() && item.is_checked() {
            Some(Icon::new(IconName::Check).xsmall())
        } else {
            None
        };

        let selected = self.selected_index == Some(ix);
        // SparkCommander patch: on macOS's highlight (the accent) the key is white too.
        let lit_key = cx
            .try_global::<crate::MacControls>()
            .filter(|_| selected && !cx.has_global::<crate::NativeControls>())
            .map(|mac| mac.on_accent);
        const EDGE_PADDING: Pixels = px(4.);
        // SparkCommander patch: GNOME's rows are libadwaita's: 30 px, 12 px in, 6 px corners;
        // GTK's as the theme's, see `ToolkitControls::menus`.
        let gnome = popover_menus(cx);
        let gtk = crate::toolkit::menus(cx).map(|(_, menus)| menus);
        // SparkCommander patch: see `MenuShape`.
        let shape = menu_shape(cx).filter(|_| gtk.is_none() && !gnome);
        let inner_padding = match &gtk {
            Some(menus) => menus.row_inset,
            None if gnome => px(12.),
            None => shape.map_or(px(8.), |shape| shape.row_inset),
        };

        let is_submenu = matches!(item, PopupMenuItem::Submenu { .. });

        let (item_height, radius) = match (self.size, shape) {
            (Size::Small, _) => (px(20.), options.radius.half()),
            _ if gnome => (px(30.), px(6.)),
            _ if gtk.is_some() => (gtk.as_ref().map_or(px(26.), |menus| menus.row_height), px(0.)),
            (_, Some(shape)) => (shape.row_height, px(0.)),
            _ => (px(26.), options.radius),
        };
        // The first and last rows' highlight round as the menu's corners.
        let (first, last) = (ix == 0, ix + 1 == self.menu_items.len());

        let this = MenuItemElement::new(ix)
            // SparkCommander patch: a row keeps its height; a list taller than the room scrolls.
            .flex_shrink_0()
            .relative()
            .text_sm()
            .py_0()
            .px(inner_padding)
            .rounded(radius)
            .when_some(shape.filter(|_| first), |this, shape| this.rounded_t(shape.radius))
            .when_some(shape.filter(|_| last), |this, shape| this.rounded_b(shape.radius))
            .items_center()
            .selected(selected)
            .on_hover(cx.listener(move |this, hovered, window, cx| {
                if *hovered {
                    // Pointing elsewhere closes the open submenu; take back
                    // the focus the keyboard may have moved into it.
                    if this.selected_index != Some(ix)
                        && this.active_submenu().is_some_and(|submenu| {
                            submenu.focus_handle(cx).contains_focused(window, cx)
                        })
                    {
                        this.focus_handle.focus(window, cx);
                    }
                    this.selected_index = Some(ix);
                } else if !is_submenu
                    && this.selected_index == Some(ix)
                    // A key press ends hover under a still pointer; keep the
                    // highlight so the next arrow key moves on from this item.
                    && !window.last_input_was_keyboard()
                {
                    // TODO: Better handle the submenu unselection when hover out
                    this.selected_index = None;
                }

                cx.notify();
            }))
            .when_some(item.a11y_label(), |this, label| this.aria_label(label));

        match item {
            // GNOME's 6 px above and below, as wide as the rows.
            PopupMenuItem::Separator => this
                .h_auto()
                .p_0()
                .when(gnome, |this| this.my_1())
                .when(!gnome, |this| this.my_0p5().mx_neg_1())
                .when_some(shape, |this, shape| this.my_0().mx(shape.separator_inset))
                // SparkCommander patch: without the item's frame, which drew a second line over it.
                .border_0()
                .rounded_none()
                .border_b(px(1.))
                .border_color(cx.theme().border)
                .disabled(true),
            PopupMenuItem::Label(label) => this.disabled(true).cursor_default().child(
                h_flex()
                    .cursor_default()
                    .items_center()
                    .gap_x_1()
                    .children(Self::render_icon(has_left_icon, check_column, false, None, window, cx))
                    .child(div().flex_1().child(label.clone())),
            ),
            PopupMenuItem::ElementItem {
                render,
                icon,
                disabled,
                ..
            } => this
                .when(!disabled, |this| {
                    this.on_click(
                        cx.listener(move |this, _, window, cx| this.on_click(ix, window, cx)),
                    )
                })
                .disabled(*disabled)
                .child(
                    h_flex()
                        .flex_1()
                        .min_h(item_height)
                        .items_center()
                        .gap_x_1()
                        .children(Self::render_icon(
                            has_left_icon,
                            check_column,
                            is_left_check,
                            icon.clone(),
                            window,
                            cx,
                        ))
                        .child((render)(window, cx))
                        .children(right_check_icon.map(|icon| icon.ml_3())),
                ),
            PopupMenuItem::Item {
                icon,
                label,
                action,
                disabled,
                is_link,
                ..
            } => {
                let show_link_icon = *is_link && self.external_link_icon;
                let action = action.as_ref().map(|action| action.boxed_clone());
                let key = self.render_key_binding(action, window, cx);
                let key = key.map(|key| match lit_key {
                    Some(white) => key.text_color(white),
                    None => key,
                });

                this.when(!disabled, |this| {
                    this.on_click(
                        cx.listener(move |this, _, window, cx| this.on_click(ix, window, cx)),
                    )
                })
                .disabled(*disabled)
                .h(item_height)
                .gap_x_1()
                .children(Self::render_icon(
                    has_left_icon,
                    check_column,
                    is_left_check,
                    icon.clone(),
                    window,
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .justify_between()
                        .when(!show_link_icon, |this| this.child(self.hot_label(ix, label)))
                        .children(right_check_icon)
                        .when(show_link_icon, |this| {
                            this.child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(label.clone())
                                    .child(
                                        Icon::new(IconName::ExternalLink)
                                            .xsmall()
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                        })
                        .children(key),
                )
            }
            PopupMenuItem::Submenu {
                icon,
                label,
                menu,
                disabled,
                action,
            } => {
                let key = self.render_key_binding(action.as_ref().map(|action| action.boxed_clone()), window, cx);
                let key = key.map(|key| match lit_key {
                    Some(white) => key.text_color(white),
                    None => key,
                });
                this
                .selected(selected)
                .disabled(*disabled)
                // SparkCommander patch: clicked, it runs its own action, its key shown;
                // GNOME's opens in the menu's place.
                .when(action.is_some() && !disabled && !gnome, |this| {
                    this.on_click(cx.listener(move |this, _, window, cx| this.on_click(ix, window, cx)))
                })
                .when(gnome && !disabled, |this| {
                    this.on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.selected_index = Some(ix);
                        this._select_submenu(window, cx);
                    }))
                })
                .items_start()
                .child(
                    h_flex()
                        .min_h(item_height)
                        .size_full()
                        .items_center()
                        .gap_x_1()
                        .children(Self::render_icon(
                            has_left_icon,
                            check_column,
                            false,
                            icon.clone(),
                            window,
                            cx,
                        ))
                        .child(
                            h_flex()
                                .flex_1()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .child(self.hot_label(ix, label))
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .children(key)
                                        .child(
                                            Icon::new(IconName::ChevronRight)
                                                .xsmall()
                                                .text_color(cx.theme().muted_foreground),
                                        ),
                                ),
                        ),
                )
                .when(selected && !gnome, |this| {
                    this.child({
                        let (anchor, left) = self.submenu_anchor;
                        let is_bottom_pos =
                            matches!(anchor, Anchor::BottomLeft | Anchor::BottomRight);
                        deferred(
                            anchored()
                                .anchor(anchor)
                                .child(
                                    div()
                                        .id("submenu")
                                        .test_support()
                                        .occlude()
                                        .when(is_bottom_pos, |this| this.bottom_0())
                                        .when(!is_bottom_pos, |this| this.top_neg_1())
                                        .left(left)
                                        .child(menu.clone()),
                                )
                                .snap_to_window_with_margin(Edges::all(EDGE_PADDING)),
                        )
                        .with_priority(self.priority + 1)
                    })
                })
            }
        }
    }
}

impl FluentBuilder for PopupMenu {}
impl EventEmitter<DismissEvent> for PopupMenu {}
impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[derive(Clone, Copy)]
struct RenderOptions {
    has_left_icon: bool,
    /// SparkCommander patch: a checked item has an icon (`render_icon`).
    check_column: bool,
    check_side: Side,
    radius: Pixels,
}

impl Render for PopupMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_submenu_menu_anchor(window);

        // Submenus attached via the public `item()` + `PopupMenuItem::submenu()`
        // path (from contexts that only have the menu value, e.g. a table
        // delegate's `context_menu`) have no parent wired at construction time.
        // Wire them here so the dismiss chain, click-outside checks and keyboard
        // navigation treat them the same as `submenu()`-built children.
        let parent = cx.entity().downgrade();
        let parent_priority = self.priority;
        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                if menu.read(cx).parent_menu.is_none() {
                    menu.update(cx, |menu, _| {
                        menu.parent_menu = Some(parent.clone());
                        menu.priority = parent_priority + 1;
                    });
                }
            }
        }

        let view = cx.entity().clone();
        let items_count = self.menu_items.len();

        // SparkCommander patch: the items' letters, as the app chooses them.
        let mnemonics = cx.try_global::<MenuMnemonics>().filter(|_| self.mnemonics_on(cx)).map(|mnemonics| mnemonics.0.clone());
        self.shown = letters_shown(self.keyed_on(cx), window, cx);
        self.hot = match mnemonics {
            Some(mnemonics) => {
                let labels: Vec<&str> = self.menu_items.iter().map(|item| match item {
                    PopupMenuItem::Item { label, .. } | PopupMenuItem::Submenu { label, .. } => label.as_ref(),
                    _ => "",
                }).collect();
                mnemonics(&labels, false).into_iter().map(|(shown, at)| (shown.into(), at)).collect()
            }
            None => Vec::new(),
        };

        // SparkCommander patch: the window's height (upstream: half of it, at most 450px).
        let max_height = self
            .max_height
            .unwrap_or_else(|| window.viewport_size().height - px(16.));

        let has_left_icon = self
            .menu_items
            .iter()
            .any(|item| item.has_left_icon(self.check_side));

        let max_width = self.max_width();
        // SparkCommander patch: GNOME's submenu shown in this menu's place, its name over it.
        let gnome = popover_menus(cx);
        let gtk = crate::toolkit::menus(cx).map(|(_, menus)| menus);
        let shape = menu_shape(cx).filter(|_| gtk.is_none() && !gnome);
        let in_place = match self.selected_index.and_then(|ix| self.menu_items.get(ix)) {
            Some(PopupMenuItem::Submenu { label, menu, .. }) if gnome && self.in_place => Some((label.clone(), menu.clone())),
            _ => None,
        };
        let showing_submenu = in_place.is_some();
        let check_column = self.check_side.is_left() && self.menu_items.iter().any(|item| match item {
            PopupMenuItem::Item { icon, checked, .. } | PopupMenuItem::ElementItem { icon, checked, .. } => *checked && icon.is_some(),
            _ => false,
        });
        let options = RenderOptions {
            has_left_icon,
            check_column,
            check_side: self.check_side,
            radius: cx.theme().radius.min(px(8.)),
        };

        v_flex()
            .id("popup-menu")
            .test_support()
            .role(Role::Menu)
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .when(!self.hot.is_empty(), |this| this.on_key_down(cx.listener(Self::on_letter)))
            .on_mouse_down_out(cx.listener(Self::on_mouse_down_out))
            // SparkCommander patch: inside its parent, GNOME's submenu has no frame of its own;
            // GNOME's popovers have 12 px corners.
            .when(!self.embedded, |this| this.popover_style(cx))
            .when(gnome && !self.embedded, |this| this.rounded(px(12.)))
            // GTK's: the theme's fill and border; square under the menu bar (a menu with letters) or as the theme's.
            .when_some(gtk.clone().filter(|_| !self.embedded), |this, menus| {
                this.bg(menus.fill)
                    .shadow(crate::styled::popover_shadow(menus.border, 1.))
                    .rounded(if self.mnemonics_on(cx) { menus.radius } else { menus.context_radius })
            })
            // SparkCommander patch: see `MenuShape`.
            .when_some(shape.filter(|_| !self.embedded), |this, shape| {
                this.shadow(crate::styled::popover_shadow(shape.border, 1.)).rounded(shape.radius)
            })
            // SparkCommander patch: Windows 11's flyout shadow, as WinUI's (Fluent's shadow16).
            .when(cx.try_global::<crate::NativeControls>().is_some_and(|native| native.card.is_some()), |this| {
                let ink = if cx.theme().is_dark() { 0.28 } else { 0.14 };
                this.shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(0.), crate::popover_ring(cx)).blur_radius(px(0.)).spread_radius(px(1.)),
                    gpui::BoxShadow::new(px(0.), px(8.), gpui::hsla(0., 0., 0., ink)).blur_radius(px(8.)),
                ])
            })
            .text_color(cx.theme().popover_foreground)
            .relative()
            .occlude()
            .when_some(in_place, |this, (label, menu)| {
                let view = view.clone();
                // Its own submenu in its place: that one's header alone.
                let deeper = menu.read(cx).in_place;
                // As tall as the room above or under its button, the menu going where it fits (else the
                // window's), inside the window's own frame (GNOME's shadow); not from where the menu is,
                // which its height decides. The arrow and margins (22 px), the header and frame (38) taken.
                let (top, bottom) = match window.window_decorations() {
                    gpui::Decorations::Client { tiling } => {
                        let inset = window.client_inset().unwrap_or_default();
                        (if tiling.top { px(0.) } else { inset }, if tiling.bottom { px(0.) } else { inset })
                    }
                    gpui::Decorations::Server => (px(0.), px(0.)),
                };
                let height = window.viewport_size().height;
                let room = match self.trigger_bounds.as_ref().map(|trigger| trigger.get()) {
                    Some(trigger) => (height - bottom - trigger.bottom()).max(trigger.top() - top),
                    None => height - top - bottom,
                } - px(22. + 38.);
                if room > px(0.) {
                    menu.update(cx, |menu, _| menu.max_height = Some(room));
                }
                let back = h_flex()
                    .id("submenu-back")
                    .relative()
                    .h(px(30.))
                    .mx(px(6.))
                    .mt(px(6.))
                    // The name clear of the arrow on both sides, centred.
                    .px(px(32.))
                    .rounded(px(6.))
                    .justify_center()
                    .items_center()
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .hover(|this| this.bg(cx.theme().tokens.accent))
                    .child(
                        div()
                            .absolute()
                            .left(px(12.))
                            .child(Icon::new(IconName::ChevronLeft).xsmall().text_color(cx.theme().muted_foreground)),
                    )
                    .child(label)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| this.close_in_place(window, cx)));
                this.child(
                    v_flex()
                        .when(!deeper, |this| this.child(back))
                        .child(menu)
                        .on_prepaint(move |bounds, _, cx| view.update(cx, |r, _| r.bounds = bounds)),
                )
            })
            .when(!showing_submenu, |this| this.child(
                v_flex()
                    .id("items")
                    .when(gnome, |this| this.p(px(6.)))
                    .when(!gnome, |this| this.p_1())
                    .when_some(gtk.as_ref(), |this, menus| this.px_0().py(menus.padding))
                    .when(shape.is_some(), |this| this.p_0())
                    // GTK's rows touch, as the theme's.
                    .map(|this| match gtk.is_some() || shape.is_some() {
                        true => this.gap_y_0(),
                        false => this.gap_y_0p5(),
                    })
                    .min_w(rems(8.))
                    .when_some(self.min_width, |this, min_width| this.min_w(min_width))
                    .max_w(max_width)
                    .max_h(max_height)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .children(
                        self.menu_items
                            .iter()
                            .enumerate()
                            // Ignore last separator
                            .filter(|(ix, item)| !(*ix + 1 == items_count && item.is_separator()))
                            .map(|(ix, item)| self.render_item(ix, item, options, window, cx)),
                    )
                    .on_prepaint(move |bounds, _, cx| view.update(cx, |r, _| r.bounds = bounds)),
            ))
            // SparkCommander patch: GNOME's long menu shows GTK 4's overlay scrollbar while it scrolls or the pointer moves over it.
            .when(gnome && !showing_submenu, |this| {
                this.child(div().absolute().inset_0().child(
                    crate::scroll::Scrollbar::vertical(&self.scroll_handle)
                        .mode(crate::scroll::ScrollbarMode::Scrolling)
                        .reveal_on_motion(),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn popup_menu_item_a11y_label_uses_visible_label(cx: &mut gpui::TestAppContext) {
        let submenu = cx.update(|cx| cx.new(|cx| PopupMenu::new(cx)));

        assert_eq!(PopupMenuItem::new("Open").a11y_label(), Some("Open".into()));
        assert_eq!(
            PopupMenuItem::link("Docs", "https://example.com").a11y_label(),
            Some("Docs".into())
        );
        assert_eq!(
            PopupMenuItem::label("Recent files").a11y_label(),
            Some("Recent files".into())
        );
        assert_eq!(
            PopupMenuItem::submenu("More", submenu).a11y_label(),
            Some("More".into())
        );
        assert_eq!(PopupMenuItem::separator().a11y_label(), None);
        assert_eq!(PopupMenuItem::element(|_, _| div()).a11y_label(), None);
    }
}
