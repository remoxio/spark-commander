// Modified for SparkCommander: exports MenuBuilder. Changes are marked
// "SparkCommander patch".

use gpui::App;

mod app_menu_bar;
mod context_menu;
mod dropdown_menu;
mod menu_item;
mod popup_menu;

// SparkCommander patch: MenuBuilder.
pub use app_menu_bar::{AppMenuBar, MenuBuilder};
pub use context_menu::{ContextMenu, ContextMenuExt, ContextMenuState};
pub use dropdown_menu::DropdownMenu;
pub use popup_menu::{MenuIcons, MenuMnemonics, MenuShape, MnemonicsOnAlt, PopupMenu, PopupMenuItem, SubmenuIcons};

pub(crate) fn init(cx: &mut App) {
    app_menu_bar::init(cx);
    popup_menu::init(cx);
}
