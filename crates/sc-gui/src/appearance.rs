//! The look on GPUI Kit is gpui-look's; the app's settings and its panels' colours are here.

#[cfg(target_os = "macos")]
pub use gpui_look::{close_button_only, mac_force, mac_selection};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use gpui_look::draw_toolkit_controls;
pub use gpui_look::{mac_tabs, tab_bar_with_new};
use gpui_kit::{App, Hsla, hsla, rgb};
use sc_core::settings::FontChoice;
use sc_core::system::theme::{ControlStyle, Palette};

/// Settings > Font's fixed-width font (viewer, editor, compare); the desktop's when none.
pub struct FixedFont(pub Option<FontChoice>);

impl gpui_kit::Global for FixedFont {}

#[derive(Clone, Copy)]
pub struct PanelColors {
    /// The active panel's cursor: its fill and its dotted frame.
    pub cursor: Hsla,
    pub cursor_frame: Hsla,
    /// While another window is in front.
    pub cursor_inactive: Hsla,
    /// macOS: the cursor's names, on the accent.
    pub cursor_text: Option<Hsla>,
    pub sidebar_selection: Hsla,
    pub alternate_row: Hsla,
    pub header_border: Hsla,
    pub active_path: Hsla,
    pub inactive_path: Hsla,
    /// The menu bar.
    pub bar: Hsla,
    /// The sidebar, under its tint.
    pub window: Hsla,
    /// Marked files' names.
    pub marked: Hsla,
}

/// The system's look on GPUI Kit's colours, and the panels'.
pub fn apply(palette: &Palette, cx: &mut App) -> PanelColors {
    let color = |value: u32| Hsla::from(rgb(value));
    let fixed = cx.try_global::<FixedFont>().and_then(|fixed| fixed.0.clone()).map(|font| (font.family, font.size));
    gpui_look::apply(palette, fixed, sc_core::l10n::language(), cx);
    let list = palette.list();
    // macOS's cursor is the accent, filled, as Finder's; elsewhere a tint, framed.
    let filled = cfg!(target_os = "macos");
    PanelColors {
        cursor: color(if filled { palette.selection } else { list.selected_row }),
        cursor_frame: if filled { gpui_kit::transparent_black() } else { color(palette.text) },
        // AppKit's unemphasized selection.
        cursor_inactive: match (filled, palette.dark) {
            (false, _) => color(list.selected_row),
            (true, true) => color(0x464646),
            (true, false) => color(0xdcdcdc),
        },
        cursor_text: filled.then(|| color(palette.selection_text)),
        // AppKit's sidebar selection: faint white or black over the blur.
        sidebar_selection: match (filled, palette.dark) {
            // libadwaita's navigation sidebar: a tenth of the text, as Builder's and Files'.
            (false, _) if sc_core::system::theme::control_style() == Some(ControlStyle::Adwaita) => color(palette.text).opacity(0.1),
            (false, _) => color(list.selected_row),
            (true, true) => hsla(0., 0., 1., 0.12),
            (true, false) => hsla(0., 0., 0., 0.1),
        },
        alternate_row: color(list.alternate_row),
        header_border: color(list.header_border),
        active_path: color(list.active_path),
        inactive_path: color(list.inactive_path),
        bar: color(palette.bar),
        // GNOME's: libadwaita's sidebar colour, as Files' (#ebebed, dark #2e2e32), its bars'.
        window: color(match sc_core::system::theme::control_style() {
            Some(ControlStyle::Adwaita) => palette.bar,
            _ => gpui_look::gtk_sidebar(palette.dark).unwrap_or(palette.window),
        }),
        marked: color(palette.marked),
    }
}
