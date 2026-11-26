//! The system's look, by platform: its light or dark colours, its accent
//! and, where the desktop names one, its font. On KDE the user's own
//! colour scheme (kdeglobals); on Xfce, MATE and Cinnamon their GTK 3
//! theme's; elsewhere the platform's standard colours.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// How many times the desktop's look has changed while the app runs.
static LOOK: AtomicU32 = AtomicU32::new(0);

/// The desktop's look changed (`toolkit_style::watch`): what was read of it is read again when next asked.
pub fn look_changed() {
    LOOK.fetch_add(1, Ordering::Relaxed);
}

/// A part of the desktop's look, read once until it changes (`look_changed`).
// shortcut: each change leaves the part read before allocated (a few KB, so it can be lent for good), fine while looks change by hand; a store of its own if they ever change often.
pub struct LookCache<T: 'static>(Mutex<Option<(u32, &'static T)>>);

impl<T> LookCache<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn get(&self, read: impl FnOnce() -> T) -> &'static T {
        let now = LOOK.load(Ordering::Relaxed);
        let mut slot = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((at, value)) = *slot
            && at == now
        {
            return value;
        }
        let value: &'static T = Box::leak(Box::new(read()));
        *slot = Some((now, value));
        value
    }
}

/// Settings' choice: the system's light or dark, or always one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// A look's colours, as 0xRRGGBB.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Dialogs.
    pub window: u32,
    /// The menu bar and the button bar: KDE's header colour.
    pub bar: u32,
    /// Buttons' and combo boxes' fill: KDE's button colour.
    pub button: u32,
    /// The file lists, the viewer's and editor's pages.
    pub view: u32,
    pub text: u32,
    /// Less important text.
    pub dim: u32,
    pub border: u32,
    /// The cursor, the active panel's path, a menu's highlighted item.
    pub selection: u32,
    pub selection_text: u32,
    /// Marked files' names.
    pub marked: u32,
    /// The UI font's family, where the desktop names one.
    pub font: Option<String>,
    /// The UI font's size in pixels, where the desktop names one.
    pub font_size: Option<f32>,
}

/// A font's size in points as the UI's pixels: 96 to the inch, macOS's 72.
pub fn font_pixels(points: f32) -> f32 {
    if cfg!(target_os = "macos") { points } else { points * 96. / 72. }
}

/// The other way, for showing a size.
pub fn font_points(pixels: f32) -> f32 {
    if cfg!(target_os = "macos") { pixels } else { pixels * 72. / 96. }
}

/// The file lists' colours, from the look's background, text and accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListColors {
    pub row: u32,
    /// Every other row, for the eye to follow a line.
    pub alternate_row: u32,
    /// Column titles and the button bar.
    pub header: u32,
    pub header_border: u32,
    /// The paths above the panels.
    pub active_path: u32,
    pub inactive_path: u32,
    /// The cursor's row.
    pub selected_row: u32,
}

impl Palette {
    pub fn list(&self) -> ListColors {
        let share = |dark: f32, light: f32| if self.dark { dark } else { light };
        let (background, text, accent) = (self.view, self.text, self.selection);
        let header = mix(background, text, share(0.08, 0.06));
        ListColors {
            row: background,
            alternate_row: mix(background, text, share(0.05, 0.03)),
            header,
            header_border: mix(background, text, share(0.20, 0.16)),
            active_path: mix(background, accent, share(0.14, 0.10)),
            inactive_path: mix(background, text, share(0.04, 0.02)),
            selected_row: mix(background, accent, share(0.30, 0.22)),
        }
    }
}

/// Menus as KDE's Breeze draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuColors {
    /// The window's colour, a little toward the view's.
    pub popup: u32,
    pub frame: u32,
    /// The item under the pointer or the keys: the accent, faint, and framed.
    pub hover: u32,
    pub hover_frame: u32,
}

impl Palette {
    pub fn menu(&self) -> MenuColors {
        let popup = mix(self.window, self.view, 0.3);
        MenuColors {
            popup,
            frame: mix(self.window, self.text, 0.2),
            hover: mix(popup, self.selection, 0.3),
            hover_frame: mix(self.selection, self.selection_text, 0.15),
        }
    }
}

/// The look of this platform and desktop.
pub fn system(dark: bool) -> Palette {
    if cfg!(windows) {
        return windows(dark);
    }
    if cfg!(target_os = "macos") {
        return mac(dark);
    }
    match on_kde() {
        true => {
            let globals = dirs::config_dir().map(|dir| dir.join("kdeglobals"));
            let text = globals.and_then(|file| std::fs::read_to_string(file).ok());
            kde_or_breeze(text.as_deref(), dark)
        }
        // GTK's apps write in the desktop's font.
        false => {
            let palette = match gtk_theme() {
                Some(theme) if theme.dark == dark => theme,
                Some(theme) => Palette { selection: theme.selection, selection_text: theme.selection_text, ..adwaita(dark) },
                None if on_cosmic() => cosmic(dark).unwrap_or_else(|| adwaita(dark)),
                // GNOME: libadwaita's own (`sc-adwstyle`), else its colours as of 1.6.
                None => libadwaita(dark).unwrap_or_else(|| Palette { selection: gnome_accent(interface_setting("accent-color").as_deref()), ..adwaita(dark) }),
            };
            let (font, points) = desktop_font().unzip();
            Palette { font, font_size: points.flatten().map(font_pixels), ..palette }
        }
    }
}

/// Whether the desktop's own look is dark, where its apps go by their
/// theme's colours rather than a dark mode: Xfce's, MATE's, Cinnamon's.
pub fn desktop_dark() -> Option<bool> {
    gtk_theme().map(|theme| theme.dark)
}

/// The GTK 3 theme's colours on Xfce, MATE and Cinnamon.
fn gtk_theme() -> Option<Palette> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return crate::system::toolkit_style::gtk_colors().and_then(gtk);
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    None
}

/// A GTK 3 theme's colours, as `sc-gtkstyle` reads them.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn gtk(theme: &crate::system::toolkit_style::Drawn) -> Option<Palette> {
    let color = |name: &str| theme.colors.get(name).copied();
    let window = color("theme_bg_color")?;
    let view = color("theme_base_color").unwrap_or(window);
    let text = color("theme_text_color").or(color("theme_fg_color"))?;
    Some(Palette {
        dark: theme.dark,
        window,
        bar: window,
        button: color("button").unwrap_or(window),
        view,
        text,
        dim: mix(view, text, 0.6),
        border: color("borders").unwrap_or(mix(window, text, 0.2)),
        selection: color("theme_selected_bg_color")?,
        selection_text: color("theme_selected_fg_color").unwrap_or(0xffffff),
        marked: color("error_color").unwrap_or(0xe01b24),
        font: None,
        font_size: None,
    })
}

/// A libadwaita colour as GNOME's apps draw it, light or dark (`popover_bg_color`, …); none off GNOME or without `sc-adwstyle`.
pub fn adwaita_color(dark: bool, name: &str) -> Option<u32> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return crate::system::toolkit_style::adwaita_colors()?.colors.get(&format!("{}.{name}", if dark { "dark" } else { "light" })).copied();
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    let _ = (dark, name);
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    None
}

/// GNOME's palette from libadwaita's colours.
fn libadwaita(dark: bool) -> Option<Palette> {
    adwaita_named(dark, |name| adwaita_color(dark, name))
}

/// COSMIC's palette, from the colours it writes for libadwaita's apps, in libadwaita's names.
fn cosmic(dark: bool) -> Option<Palette> {
    let colors = cosmic_colors(dark)?;
    adwaita_named(dark, |name| colors.get(name).copied())
}

/// COSMIC's icon theme: its own setting (a quoted name), not GNOME's; Cosmic where it is unset.
pub fn cosmic_icon_theme() -> String {
    let file = dirs::config_dir().map(|dir| dir.join("cosmic/com.system76.CosmicTk/v1/icon_theme"));
    let set = file.and_then(|file| std::fs::read_to_string(file).ok()).map(|text| text.trim().trim_matches('"').to_owned());
    set.filter(|name| !name.is_empty()).unwrap_or_else(|| "Cosmic".into())
}

/// One of COSMIC's colours, light or dark, in libadwaita's name (`popover_bg_color`, …).
pub fn cosmic_color(dark: bool, name: &str) -> Option<u32> {
    cosmic_colors(dark)?.get(name).copied()
}

fn cosmic_colors(dark: bool) -> Option<std::collections::HashMap<String, u32>> {
    let file = dirs::config_dir()?.join("gtk-4.0/cosmic").join(if dark { "dark.css" } else { "light.css" });
    Some(css_colors(&std::fs::read_to_string(file).ok()?))
}

/// A stylesheet's `@define-color name rgba(r, g, b, a);` colours, as 0xRRGGBB.
fn css_colors(css: &str) -> std::collections::HashMap<String, u32> {
    let color = |value: &str| -> Option<u32> {
        let value = value.trim().trim_end_matches(';').trim_end().strip_suffix(')')?;
        let inner = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb("))?;
        let mut channels = inner.split(',').map(|part| part.trim().parse::<f32>().ok());
        let mut next = || channels.next().flatten().map(|value| value.clamp(0., 255.).round() as u32);
        Some(next()? << 16 | next()? << 8 | next()?)
    };
    css.lines()
        .filter_map(|line| line.trim().strip_prefix("@define-color "))
        .filter_map(|rest| rest.split_once(' '))
        .filter_map(|(name, value)| Some((name.to_owned(), color(value)?)))
        .collect()
}

/// A palette from libadwaita's named colours: the sidebar's in the bars, a
/// button a tenth of the text, borders and dim text as libadwaita mixes them.
fn adwaita_named(dark: bool, color: impl Fn(&str) -> Option<u32>) -> Option<Palette> {
    let (window, view, text) = (color("window_bg_color")?, color("view_bg_color")?, color("window_fg_color")?);
    Some(Palette {
        dark,
        window,
        bar: color("sidebar_bg_color").unwrap_or(window),
        button: mix(window, text, 0.1),
        view,
        text,
        dim: mix(view, color("view_fg_color").unwrap_or(text), 0.55),
        border: color("borders").unwrap_or(mix(window, text, 0.15)),
        selection: color("accent_bg_color")?,
        selection_text: color("accent_fg_color").unwrap_or(0xffffff),
        marked: color("destructive_color").or(color("error_color")).unwrap_or(0xe01b24),
        font: None,
        font_size: None,
    })
}

/// GNOME's accent (GNOME 47's accent-color) as libadwaita draws it; its blue
/// before, and elsewhere.
fn gnome_accent(name: Option<&str>) -> u32 {
    match name.unwrap_or_default() {
        "teal" => 0x2190a4,
        "green" => 0x3a944a,
        "yellow" => 0xc88800,
        "orange" => 0xed5b00,
        "red" => 0xe62d42,
        "pink" => 0xd56199,
        "purple" => 0x9141ac,
        "slate" => 0x6f8396,
        _ => 0x3584e4,
    }
}

/// One of the desktop's interface settings: Cinnamon's, MATE's, else GNOME's.
pub(crate) fn interface_setting(key: &str) -> Option<String> {
    let schema = match () {
        _ if on_desktop("X-Cinnamon") => "org.cinnamon.desktop.interface",
        _ if on_desktop("MATE") => "org.mate.interface",
        _ => "org.gnome.desktop.interface",
    };
    gsetting(schema, key)
}

/// A GSettings key's value.
pub(crate) fn gsetting(schema: &str, key: &str) -> Option<String> {
    let output = Command::new("gsettings").args(["get", schema, key]).output().ok()?;
    let value = String::from_utf8(output.stdout).ok()?;
    Some(value.trim().trim_matches('\'').to_owned()).filter(|value| !value.is_empty())
}

/// The family of a Pango font name: "Noto Sans,  10", "Ubuntu Sans 11".
fn font_family(pango: &str) -> String {
    let family = pango.split(',').next().unwrap_or(pango).trim();
    let sized = family.rsplit_once(' ').filter(|(_, size)| size.parse::<f32>().is_ok());
    sized.map_or(family, |(name, _)| name.trim_end()).to_owned()
}

/// The size in points of a Pango font name, where it gives one.
fn pango_points(pango: &str) -> Option<f32> {
    pango.rsplit([' ', ',']).next()?.parse().ok().filter(|points: &f32| *points > 0.)
}

/// GNOME, Ubuntu's own desktop among them (`ubuntu:GNOME`).
pub fn on_gnome() -> bool {
    on_desktop("GNOME")
}

/// System76's COSMIC desktop.
pub fn on_cosmic() -> bool {
    on_desktop("COSMIC")
}

/// The interface font of GNOME, Cinnamon, MATE or Xfce: its family, its size in points.
fn desktop_font() -> Option<(String, Option<f32>)> {
    static FONT: LookCache<Option<(String, Option<f32>)>> = LookCache::new();
    let find = || {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if on_desktop("XFCE") {
            return crate::system::desktop::xfce_setting("FontName");
        }
        let gtk = on_gnome() || on_desktop("X-Cinnamon") || on_desktop("MATE");
        gtk.then(|| interface_setting("font-name")).flatten()
    };
    FONT.get(|| find().map(|pango| (real_family(font_family(&pango)), pango_points(&pango)))).clone()
}

/// The desktop's fixed-width font, its family and size in points: KDE's
/// "fixed", GNOME's, Cinnamon's and MATE's monospace font, Xfce's.
pub fn desktop_fixed_font() -> Option<(String, f32)> {
    static FONT: LookCache<Option<(String, f32)>> = LookCache::new();
    let find = || -> Option<(String, f32)> {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if on_kde() {
            let entry = crate::system::desktop::kde_setting("General", "fixed")?;
            let points = qt_font_pixels(&entry).map_or(10., font_points);
            return Some((entry.split(',').next()?.trim().to_owned(), points));
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let pango = match on_desktop("XFCE") {
            true => crate::system::desktop::xfce_setting("MonospaceFontName"),
            false => interface_setting("monospace-font-name"),
        };
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let pango: Option<String> = None;
        let pango = pango?;
        let points = pango_points(&pango).unwrap_or(10.);
        Some((font_family(&pango), points))
    };
    FONT.get(|| find().map(|(family, points)| (real_family(family), points))).clone()
}

/// The family a fontconfig alias ("Sans", Cinnamon's) stands for, which GPUI needs.
fn real_family(family: String) -> String {
    let alias = ["sans", "sans-serif", "sans serif", "serif", "monospace", "mono"].contains(&family.to_lowercase().as_str());
    let matched = alias.then(|| Command::new("fc-match").args(["-f", "%{family[0]}", &family]).output().ok()).flatten();
    matched.and_then(|out| String::from_utf8(out.stdout).ok()).filter(|f| !f.is_empty()).unwrap_or(family)
}

/// The families fontconfig picks for scripts a UI font often lacks (Han, kana,
/// Hangul, Thai, Devanagari), `language`'s (the app's) first, so its characters
/// take its own forms; none on Windows and macOS, whose text systems fall back.
pub fn script_fonts(language: &str) -> Vec<String> {
    static FONTS: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        if cfg!(any(windows, target_os = "macos")) {
            return Vec::new();
        }
        let asked: Vec<_> = [("zh-Hans", "zh-cn"), ("zh-Hant", "zh-tw"), ("ja", "ja"), ("ko", "ko"), ("th", "th"), ("hi", "hi")]
            .into_iter()
            .filter_map(|(tag, lang)| {
                let pattern = format!("sans-serif:lang={lang}");
                Some((tag, Command::new("fc-match").args(["-f", "%{family[0]}", &pattern]).stdout(std::process::Stdio::piped()).spawn().ok()?))
            })
            .collect();
        asked
            .into_iter()
            .filter_map(|(tag, child)| Some((tag, String::from_utf8(child.wait_with_output().ok()?.stdout).ok()?)))
            .filter(|(_, family)| !family.is_empty())
            .collect()
    });
    ordered(fonts, language)
}

/// The families, `language`'s first, each once.
fn ordered(fonts: &[(&str, String)], language: &str) -> Vec<String> {
    let mut families: Vec<String> = Vec::new();
    for (_, family) in fonts.iter().filter(|(tag, _)| *tag == language).chain(fonts) {
        if !families.contains(family) {
            families.push(family.clone());
        }
    }
    families
}

/// Whether menu items show icons: GNOME's apps' none, KDE's unless turned
/// off (kdeglobals' ShowIconsInMenuItems), other desktops' and systems' do.
pub fn menu_icons() -> bool {
    if on_gnome() {
        return false;
    }
    let globals = on_kde().then(|| dirs::config_dir().and_then(|dir| std::fs::read_to_string(dir.join("kdeglobals")).ok())).flatten();
    !globals.is_some_and(|text| shows_no_menu_icons(&text))
}

fn shows_no_menu_icons(kdeglobals: &str) -> bool {
    let mut section = "";
    kdeglobals.lines().map(str::trim).any(|line| {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']');
        }
        section == "KDE" && line.replace(' ', "") == "ShowIconsInMenuItems=false"
    })
}

/// KDE Plasma.
pub fn on_kde() -> bool {
    on_desktop("KDE")
}

/// KWin's window decoration, which the app's dialogs are drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoration {
    /// Plasma's own, Breeze.
    Breeze,
    /// Klassy, and the outline it draws around a focused window.
    Klassy(Outline),
    /// Another (an Aurorae theme, …).
    Other,
}

/// A window's outline: the frame's colour, the selection's, or one of its own (0xRRGGBB, opacity in percent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline {
    Frame,
    Accent,
    Custom(u32, u8),
}

/// KWin's decoration, as kwinrc names it (Breeze where it names none); none off KDE.
pub fn kwin_decoration() -> Option<Decoration> {
    let config = dirs::config_dir().filter(|_| on_kde())?;
    let read = |name: &str| std::fs::read_to_string(config.join(name)).unwrap_or_default();
    Some(decoration_of(&read("kwinrc"), &read("klassy/klassyrc")))
}

fn decoration_of(kwinrc: &str, klassyrc: &str) -> Decoration {
    match ini(kwinrc, "org.kde.kdecoration2", "library").unwrap_or("org.kde.breeze") {
        "org.kde.breeze" => Decoration::Breeze,
        "org.kde.klassy" => {
            let value = |key: &str| ini(klassyrc, "WindowOutlineStyle", key);
            // Klassy's defaults: the contrasting frame; a custom colour black at 60%.
            let outline = match value("WindowOutlineStyleActive").unwrap_or("WindowOutlineContrast") {
                "WindowOutlineCustomColor" | "WindowOutlineCustomWithContrast" => {
                    let rgb: Vec<u32> = value("WindowOutlineCustomColorActive").unwrap_or("0,0,0").split(',').filter_map(|part| part.trim().parse().ok()).collect();
                    let opacity = value("WindowOutlineCustomColorOpacityActive").and_then(|value| value.parse().ok()).unwrap_or(60);
                    match rgb[..] {
                        [r, g, b] => Outline::Custom(r << 16 | g << 8 | b, opacity),
                        _ => Outline::Frame,
                    }
                }
                "WindowOutlineAccentColor" | "WindowOutlineAccentWithContrast" => Outline::Accent,
                _ => Outline::Frame,
            };
            Decoration::Klassy(outline)
        }
        _ => Decoration::Other,
    }
}

/// `key`'s value in `[section]` of a KDE config file.
fn ini<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            inside = name.strip_suffix(']') == Some(section);
        } else if inside && let Some((name, value)) = line.split_once('=') && name.trim() == key {
            return Some(value.trim());
        }
    }
    None
}

/// One of XDG_CURRENT_DESKTOP's names.
pub fn on_desktop(name: &str) -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').any(|desktop| desktop == name)
}

/// How much of its colour the sidebar or the terminal paints over the
/// system's own material behind it, macOS's blur, Windows' acrylic, a
/// Wayland compositor's blur, from its opacity in percent. None: solid, at
/// 100% and where nothing blurs what is behind.
pub fn backdrop_tint(opacity: u8) -> Option<f32> {
    (see_through() && opacity < 100).then_some(f32::from(opacity) / 100.)
}

/// Whether the desktop can show through the sidebar and the terminal,
/// blurred: macOS, Windows, and Wayland compositors that blur on request
/// (KWin, GNOME 51 and later…).
pub fn see_through() -> bool {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return crate::system::desktop::compositor_blurs();
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    cfg!(any(target_os = "macos", windows))
}

/// Whether what shows through is blurred: on Windows, not with Transparency
/// effects off, nor over Remote Desktop, which never blurs.
pub fn blurs() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
        use windows::core::w;
        let (mut on, mut size) = (1u32, 4u32);
        let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let data = Some(std::ptr::from_mut(&mut on).cast());
        let _ = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("EnableTransparency"), RRF_RT_REG_DWORD, None, data, Some(&mut size)) };
        on != 0 && unsafe { GetSystemMetrics(SM_REMOTESESSION) } == 0
    }
    #[cfg(not(windows))]
    see_through()
}

/// How this desktop orders a dialog's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonOrder {
    /// Windows': the main one first, then the others, Cancel, Apply.
    Windows,
    /// Qt's on KDE Plasma and LXQt: as Windows', Apply before Cancel.
    Kde,
    /// macOS's and GTK's (GNOME, Xfce, MATE, Cinnamon): Apply, the others,
    /// Cancel, the main one last.
    MainLast,
}

pub fn button_order() -> ButtonOrder {
    match () {
        _ if cfg!(windows) => ButtonOrder::Windows,
        _ if cfg!(any(target_os = "linux", target_os = "freebsd")) && (on_kde() || on_desktop("LXQt")) => ButtonOrder::Kde,
        _ => ButtonOrder::MainLast,
    }
}

/// The desktop style whose controls the app draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlStyle {
    /// KDE's Breeze, whatever its widget style, Breeze being the closest we draw.
    Breeze,
    /// Windows 11's (WinUI's Fluent controls).
    Fluent,
    /// GNOME's (libadwaita's).
    Adwaita,
}

/// This desktop's control style; none where GPUI Kit's own look stands.
pub fn control_style() -> Option<ControlStyle> {
    match () {
        _ if cfg!(windows) => Some(ControlStyle::Fluent),
        _ if cfg!(any(target_os = "linux", target_os = "freebsd")) && on_kde() => Some(ControlStyle::Breeze),
        _ if cfg!(any(target_os = "linux", target_os = "freebsd")) && on_desktop("GNOME") => Some(ControlStyle::Adwaita),
        _ => None,
    }
}

/// The controls' colours as the desktop's style draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlColors {
    /// Check boxes and radio buttons: unchecked, their frame and fill; checked; the mark on them.
    pub check_frame: u32,
    pub check_fill: u32,
    pub checked_frame: u32,
    pub checked_fill: u32,
    pub mark: u32,
    /// Sliders and progress bars: the groove, what fills it; a slider's handle and its middle.
    pub groove: u32,
    pub fill: u32,
    pub handle: u32,
    pub handle_middle: u32,
    /// Windows': the handle's frame.
    pub handle_frame: Option<u32>,
    /// Push buttons' fill and frame, normal, hovered and pressed; the default
    /// button's (a dialog's OK); their text.
    pub button: [[u32; 2]; 3],
    pub default_button: [[u32; 2]; 3],
    pub button_text: u32,
    pub default_button_text: u32,
    /// Windows': the bottom edge of a button's frame, of the default button's.
    pub button_edge: Option<[u32; 2]>,
    /// Breeze's tabs: the selected one, the others, the selected one's line.
    pub tabs: Option<[u32; 3]>,
    /// Windows': a text field's bottom line, the checked fill when focused.
    pub field_line: Option<u32>,
    /// Text fields' fill, where the style has its own.
    pub field_fill: Option<u32>,
}

impl Palette {
    pub fn controls(&self, style: ControlStyle) -> ControlColors {
        match style {
            ControlStyle::Breeze => self.breeze(),
            ControlStyle::Fluent => self.fluent(windows_accents()),
            ControlStyle::Adwaita => self.adwaita(),
        }
    }

    /// As KDE's Breeze style mixes them from the scheme (`breezehelper.cpp`, `breezestyle.cpp`).
    fn breeze(&self) -> ControlColors {
        // Frames: a fifth of the text over the button.
        let frame = mix(self.button, self.text, 0.2);
        let checked = mix(self.button, self.selection, 0.3);
        let default_fill = mix(self.button, self.selection, 0.2);
        ControlColors {
            check_frame: self.border,
            check_fill: self.button,
            checked_frame: self.selection,
            checked_fill: checked,
            mark: self.text,
            groove: mix(self.window, self.text, 0.14),
            fill: mix(self.window, self.selection, 0.7),
            handle: frame,
            handle_middle: self.button,
            handle_frame: None,
            button: [[self.button, frame], [self.button, self.selection], [checked, self.selection]],
            default_button: [
                [default_fill, mix(self.selection, frame, 0.5)],
                [default_fill, self.selection],
                [checked, self.selection],
            ],
            button_text: self.text,
            default_button_text: self.text,
            button_edge: None,
            tabs: Some([mix(self.window, self.selection, 0.2), self.view, self.selection]),
            field_line: None,
            field_fill: None,
        }
    }

    /// Windows 11's (WinUI's theme resources), its translucent colours laid
    /// over the window; `accents` the user's, light to dark.
    fn fluent(&self, accents: [u32; 7]) -> ControlColors {
        let over = |under: u32, argb: u32| mix(under, argb & 0xffffff, (argb >> 24) as f32 / 255.);
        let on = |argb: u32| over(self.window, argb);
        // AccentFillColorDefault: lighter on dark, darker on light; hovered 90%, pressed 80%.
        let accent = if self.dark { accents[1] } else { accents[4] };
        let accent_at = |share: f32| mix(self.window, accent, share);
        let (stroke, strong, text, on_accent) = match self.dark {
            true => (0x12ffffff, 0x8bffffff, 0xffffff, 0x000000),
            false => (0x0f000000, 0x72000000, on(0xe4000000), 0xffffff),
        };
        let fills: [u32; 3] = match self.dark {
            true => [0x0fffffff, 0x15ffffff, 0x08ffffff],
            false => [0xb3ffffff, 0x80f9f9f9, 0x4df9f9f9],
        };
        let accent_frame = over(accent, 0x14ffffff);
        ControlColors {
            check_frame: on(strong),
            check_fill: on(if self.dark { 0x19000000 } else { 0x06000000 }),
            checked_frame: accent,
            checked_fill: accent,
            mark: on_accent,
            groove: on(strong),
            fill: accent,
            handle: if self.dark { 0x454545 } else { 0xffffff },
            handle_middle: accent,
            // ControlElevationBorder: its darker edge on light, which a white handle needs.
            handle_frame: Some(on(if self.dark { stroke } else { 0x29000000 })),
            button: fills.map(|fill| [on(fill), on(stroke)]),
            default_button: [[accent, accent_frame], [accent_at(0.9), accent_frame], [accent_at(0.8), accent_at(0.8)]],
            button_text: text,
            default_button_text: on_accent,
            // The bottom of the frame: darker on light; dark has its lighter edge on top.
            button_edge: Some(match self.dark {
                true => [on(stroke), over(accent, 0x23000000)],
                false => [on(0x29000000), over(accent, 0x66000000)],
            }),
            tabs: None,
            field_line: Some(on(strong)),
            field_fill: Some(on(fills[0])),
        }
    }

    /// GNOME's (libadwaita's stylesheet): fills of the text over the window,
    /// unframed; the selection is the accent.
    fn adwaita(&self) -> ControlColors {
        let ink = |share: f32| mix(self.window, self.text, share);
        let accent = self.selection;
        let white = 0xffffff;
        // The slider's knob: white 80% over the view; its rim, a faint shade.
        let knob = mix(self.view, white, 0.8);
        let fills = [ink(0.1), ink(0.15), ink(0.3)];
        ControlColors {
            check_frame: ink(0.15),
            check_fill: self.window,
            checked_frame: accent,
            checked_fill: accent,
            mark: white,
            groove: ink(0.15),
            fill: accent,
            handle: knob,
            handle_middle: knob,
            handle_frame: Some(mix(self.window, 0x000006, if self.dark { 0.35 } else { 0.1 })),
            button: fills.map(|fill| [fill, fill]),
            default_button: [accent, mix(accent, white, 0.1), mix(accent, 0x000006, 0.2)].map(|fill| [fill, fill]),
            button_text: self.text,
            default_button_text: white,
            button_edge: None,
            tabs: None,
            field_line: None,
            field_fill: Some(fills[0]),
        }
    }
}

/// Windows' accent and its shades, light to dark (Light3 … Dark3), as the
/// Explorer keeps them; Windows' default blue elsewhere, or unread.
fn windows_accents() -> [u32; 7] {
    #[cfg(windows)]
    if let Some(accents) = registry_binary(ACCENT_KEY, "AccentPalette").and_then(|bytes| accent_palette(&bytes)) {
        return accents;
    }
    [0x99ebff, 0x4cc2ff, 0x0091f8, 0x0078d4, 0x0067c0, 0x003e92, 0x001a68]
}

#[cfg(windows)]
const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";

/// The Explorer's AccentPalette: R, G, B and an unused byte for each shade.
#[cfg(any(windows, test))]
fn accent_palette(bytes: &[u8]) -> Option<[u32; 7]> {
    (bytes.len() >= 28).then(|| std::array::from_fn(|i| u32::from_be_bytes([0, bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2]])))
}

/// A binary value of the user's registry.
#[cfg(windows)]
fn registry_binary(key: &str, value: &str) -> Option<Vec<u8>> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
    use windows::core::HSTRING;
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut data = vec![0u8; 64];
    let mut size = data.len() as u32;
    let flags = RRF_RT_REG_BINARY;
    let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &value, flags, None, Some(data.as_mut_ptr().cast()), Some(&mut size)) };
    read.is_ok().then(|| {
        data.truncate(size as usize);
        data
    })
}

/// GTK's header bar as the GTK theme draws it (measured with GTK 3, which
/// GNOME Terminal is); libadwaita's, as GNOME's own apps draw it, for a theme
/// not known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaderBar {
    pub height: f32,
    /// Its top corners'.
    pub radius: f32,
    /// Its colour in the window focused, then not ("backdrop"), light.
    pub light: [u32; 2],
    pub dark: [u32; 2],
}

impl HeaderBar {
    pub fn color(&self, dark: bool, focused: bool) -> u32 {
        let [active, backdrop] = if dark { self.dark } else { self.light };
        if focused { active } else { backdrop }
    }
}

/// The GTK theme's header bar; none off Linux.
pub fn header_bar() -> Option<HeaderBar> {
    static BAR: LookCache<Option<HeaderBar>> = LookCache::new();
    let find = || {
        if !cfg!(any(target_os = "linux", target_os = "freebsd")) {
            return None;
        }
        let theme = interface_setting("gtk-theme").unwrap_or_default();
        let mut bar = header_bar_of(&theme);
        // libadwaita's own colours and window corners, where they can be read.
        let colors = |dark| Some([adwaita_color(dark, "headerbar_bg_color")?, adwaita_color(dark, "headerbar_backdrop_color")?]);
        if let Some(light) = colors(false) {
            bar.light = light;
        }
        if let Some(dark) = colors(true) {
            bar.dark = dark;
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(radius) = crate::system::adwaita::window_radius() {
            bar.radius = radius;
        }
        Some(bar)
    };
    *BAR.get(find)
}

/// libadwaita's, as GNOME's apps draw it whatever the GTK theme (Breeze's
/// light colours stayed in dark mode); Ubuntu's Yaru restyles libadwaita.
/// "Yaru-dark" draws as "Yaru" does.
fn header_bar_of(theme: &str) -> HeaderBar {
    let bar = |height, radius, light, dark| HeaderBar { height, radius, light, dark };
    match theme.split('-').next().unwrap_or_default() {
        "Yaru" => bar(47., 12., [0xebebeb, 0xfafafa], [0x222222, 0x2c2c2c]),
        _ => bar(47., 12., [0xffffff, 0xfafafa], [0x303030, 0x242424]),
    }
}

/// The window buttons GTK draws, from the desktop's icon theme: minimize,
/// maximize, restore and close, as SVG files. None without GNOME's settings.
pub fn window_buttons() -> Option<&'static [PathBuf; 4]> {
    static BUTTONS: LookCache<Option<[PathBuf; 4]>> = LookCache::new();
    let find = || {
        if !cfg!(any(target_os = "linux", target_os = "freebsd")) {
            return None;
        }
        let theme = if on_cosmic() { cosmic_icon_theme() } else { interface_setting("icon-theme")? };
        let bases = icon_bases();
        // GTK's own fallback is Adwaita.
        let themes = [theme.as_str(), "Adwaita", "hicolor"];
        let icon = |name: &str| themes.iter().find_map(|theme| find_icon(&bases, theme, name, 5));
        let [minimize, maximize, restore, close] =
            ["minimize", "maximize", "restore", "close"].map(|button| icon(&format!("window-{button}-symbolic")));
        Some([minimize?, maximize?, restore?, close?])
    };
    BUTTONS.get(find).as_ref()
}

/// Where icon themes live, the user's first.
fn icon_bases() -> Vec<PathBuf> {
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let user = [dirs::data_dir().map(|dir| dir.join("icons")), dirs::home_dir().map(|home| home.join(".icons"))];
    user.into_iter().flatten().chain(system.split(':').map(|dir| Path::new(dir).join("icons"))).collect()
}

/// An SVG icon of a theme, or of the themes it inherits from.
fn find_icon(bases: &[PathBuf], theme: &str, name: &str, depth: u8) -> Option<PathBuf> {
    let index = bases.iter().find_map(|base| std::fs::read_to_string(base.join(theme).join("index.theme")).ok())?;
    let value = |key: &str| index.lines().find_map(|line| line.strip_prefix(key)).unwrap_or_default();
    let file = name.to_owned() + ".svg";
    let dirs = value("Directories=").split(',').map(str::trim);
    let found = dirs.flat_map(|dir| bases.iter().map(move |base| base.join(theme).join(dir)));
    if let Some(found) = found.map(|dir| dir.join(&file)).find(|path| path.is_file()) {
        return Some(found);
    }
    let mut parents = value("Inherits=").split(',').map(str::trim).filter(|parent| !parent.is_empty() && depth > 0);
    parents.find_map(|parent| find_icon(bases, parent, name, depth - 1))
}

/// Plasma's font where kdeglobals names none.
const PLASMA_FONT: &str = "Noto Sans";

/// The user's KDE colour scheme when it is as dark as asked; else Breeze,
/// with the scheme's accent and font.
fn kde_or_breeze(kdeglobals: Option<&str>, dark: bool) -> Palette {
    let breeze = breeze(dark);
    let Some(scheme) = kdeglobals.and_then(kde) else {
        return breeze;
    };
    match scheme.dark == dark {
        true => scheme,
        false => Palette {
            selection: scheme.selection,
            selection_text: scheme.selection_text,
            font: scheme.font,
            font_size: scheme.font_size,
            ..breeze
        },
    }
}

/// A KDE colour scheme, as kdeglobals keeps it.
fn kde(kdeglobals: &str) -> Option<Palette> {
    let mut section = "";
    let mut values = std::collections::HashMap::new();
    for line in kdeglobals.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']');
        } else if let Some((key, value)) = line.split_once('=') {
            values.insert((section, key), value);
        }
    }
    let color = |section: &str, key: &str| -> Option<u32> {
        let value = values.get(&(section, key))?;
        let rgb: Vec<u32> = value.split(',').map(|c| c.trim().parse().ok()).collect::<Option<_>>()?;
        match rgb[..] {
            [r, g, b, ..] => Some(r << 16 | g << 8 | b),
            _ => None,
        }
    };
    let window = color("Colors:Window", "BackgroundNormal")?;
    let bar = color("Colors:Header", "BackgroundNormal").unwrap_or(window);
    let button = color("Colors:Button", "BackgroundNormal").unwrap_or(window);
    let text = color("Colors:View", "ForegroundNormal")?;
    let font_entry = values.get(&("General", "font"));
    let font = font_entry.and_then(|font| font.split(',').next());
    Some(Palette {
        dark: luminance(window) < 0.5,
        window,
        bar,
        button,
        view: color("Colors:View", "BackgroundNormal")?,
        text,
        dim: color("Colors:View", "ForegroundInactive").unwrap_or(text),
        // Breeze draws frames as a fifth of the text over the window.
        border: mix(window, text, 0.2),
        selection: color("Colors:Selection", "BackgroundNormal")?,
        selection_text: color("Colors:Selection", "ForegroundNormal")?,
        marked: color("Colors:View", "ForegroundNegative").unwrap_or(0xda4453),
        font: Some(font.filter(|font| !font.is_empty()).unwrap_or(PLASMA_FONT).to_owned()),
        font_size: font_entry.and_then(|font| qt_font_pixels(font)),
    })
}

/// A Qt font entry's size in pixels: "Noto Sans,10,-1,5,…" is 10 points, at
/// 96 pixels an inch; "…,-1,13,…" 13 pixels.
fn qt_font_pixels(entry: &str) -> Option<f32> {
    let mut fields = entry.split(',').skip(1).map(|field| field.trim().parse::<f32>().ok());
    match (fields.next()??, fields.next().flatten()) {
        (points, _) if points > 0. => Some(points * 96. / 72.),
        (_, Some(pixels)) if pixels > 0. => Some(pixels),
        _ => None,
    }
}

/// KDE's Breeze Light and Breeze Dark.
fn breeze(dark: bool) -> Palette {
    match dark {
        true => Palette {
            dark,
            window: 0x202326,
            bar: 0x292c30,
            button: 0x292c30,
            view: 0x141618,
            text: 0xfcfcfc,
            dim: 0xa1a9b1,
            border: mix(0x202326, 0xfcfcfc, 0.2),
            selection: 0x3daee9,
            selection_text: 0xfcfcfc,
            marked: 0xda4453,
            font: Some(PLASMA_FONT.into()),
            font_size: None,
        },
        false => Palette {
            dark,
            window: 0xeff0f1,
            bar: 0xdee0e2,
            button: 0xfcfcfc,
            view: 0xffffff,
            text: 0x232629,
            dim: 0x707d8a,
            border: mix(0xeff0f1, 0x232629, 0.2),
            selection: 0x3daee9,
            selection_text: 0xffffff,
            marked: 0xda4453,
            font: Some(PLASMA_FONT.into()),
            font_size: None,
        },
    }
}

/// GNOME's libadwaita, for desktops without a scheme of their own.
fn adwaita(dark: bool) -> Palette {
    match dark {
        true => Palette {
            dark,
            window: 0x222226,
            bar: 0x2e2e32,
            button: 0x2e2e32,
            view: 0x1d1d20,
            text: 0xffffff,
            dim: 0x9a9a9e,
            border: 0x3a3a3f,
            selection: 0x3584e4,
            selection_text: 0xffffff,
            marked: 0xe01b24,
            font: None,
            font_size: None,
        },
        false => Palette {
            dark,
            window: 0xfafafb,
            bar: 0xebebed,
            button: 0xebebed,
            view: 0xffffff,
            text: 0x2e2e33,
            dim: 0x6e6e73,
            border: 0xdcdcde,
            selection: 0x3584e4,
            selection_text: 0xffffff,
            marked: 0xe01b24,
            font: None,
            font_size: None,
        },
    }
}

/// Windows 11's, with its default accent.
fn windows(dark: bool) -> Palette {
    let accent = windows_accents()[3];
    match dark {
        true => Palette {
            dark,
            window: 0x202020,
            bar: 0x202020,
            button: 0x202020,
            view: 0x1c1c1c,
            text: 0xffffff,
            dim: 0xc5c5c5,
            border: 0x3d3d3d,
            selection: accent,
            selection_text: 0xffffff,
            marked: 0xff99a4,
            font: Some("Segoe UI".into()),
            font_size: None,
        },
        false => Palette {
            dark,
            window: 0xf3f3f3,
            bar: 0xf3f3f3,
            button: 0xf3f3f3,
            view: 0xffffff,
            text: 0x1a1a1a,
            dim: 0x5d5d5d,
            border: 0xe5e5e5,
            selection: accent,
            selection_text: 0xffffff,
            marked: 0xc42b1c,
            font: Some("Segoe UI".into()),
            font_size: None,
        },
    }
}

/// macOS's, with its default accent.
fn mac(dark: bool) -> Palette {
    // The default blue accent; sc-gui puts the user's in.
    match dark {
        true => Palette {
            dark,
            window: 0x323232,
            bar: 0x2a2a2a,
            button: 0x2a2a2a,
            view: 0x1e1e1e,
            text: 0xe6e6e6,
            dim: 0x989898,
            border: 0x3d3d3d,
            selection: 0x0058d0,
            selection_text: 0xffffff,
            marked: 0xff453a,
            font: None,
            // AppKit's system font size.
            font_size: Some(13.),
        },
        false => Palette {
            dark,
            window: 0xececec,
            bar: 0xf5f5f5,
            button: 0xf5f5f5,
            view: 0xffffff,
            text: 0x262626,
            dim: 0x808080,
            border: 0xd8d8d8,
            selection: 0x0063e1,
            selection_text: 0xffffff,
            marked: 0xff3b30,
            font: None,
            font_size: Some(13.),
        },
    }
}

/// `share` of the way from `from` to `to`.
pub fn mix(from: u32, to: u32, share: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = ((from >> shift & 0xff) as f32, (to >> shift & 0xff) as f32);
        ((a + (b - a) * share.clamp(0., 1.)).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn luminance(rgb: u32) -> f32 {
    let channel = |shift: u32| (rgb >> shift & 0xff) as f32 / 255.;
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_css_colors() {
        let css = "/* GENERATED BY COSMIC */\n@define-color accent_bg_color rgba(99, 208, 223, 1.00);\n@define-color shade_color rgba(0, 0, 0, 0.32);\n@define-color plain rgb(1,2,3);\n@define-color named @accent_bg_color;\n";
        let colors = super::css_colors(css);
        assert_eq!(colors.get("accent_bg_color"), Some(&0x63d0df));
        assert_eq!(colors.get("shade_color"), Some(&0));
        assert_eq!(colors.get("plain"), Some(&0x010203));
        assert_eq!(colors.get("named"), None);
    }

    #[test]
    fn reads_kwin_decoration() {
        use super::{Decoration, Outline, decoration_of};
        assert_eq!(decoration_of("", ""), Decoration::Breeze);
        let klassy = "[org.kde.kdecoration2]\nlibrary=org.kde.klassy\ntheme=Klassy\n";
        let blue = "[WindowOutlineStyle]\nWindowOutlineCustomColorActive=0,85,255\nWindowOutlineCustomColorOpacityActive=70\nWindowOutlineStyleActive=WindowOutlineCustomColor\n";
        assert_eq!(decoration_of(klassy, blue), Decoration::Klassy(Outline::Custom(0x0055ff, 70)));
        assert_eq!(decoration_of(klassy, ""), Decoration::Klassy(Outline::Frame));
        assert_eq!(decoration_of("[org.kde.kdecoration2]\nlibrary=org.kde.kwin.aurorae\n", ""), Decoration::Other);
    }

    #[test]
    fn puts_the_languages_script_font_first() {
        let fonts = [("zh-Hans", "YaHei".to_owned()), ("ja", "Droid".to_owned()), ("ko", "Malgun".to_owned()), ("zh-Hant", "Droid".to_owned())];
        assert_eq!(ordered(&fonts, "ko"), ["Malgun", "YaHei", "Droid"]);
        assert_eq!(ordered(&fonts, "de"), ["YaHei", "Droid", "Malgun"]);
    }

    use super::*;

    #[test]
    fn reads_kdes_menu_icons() {
        assert!(shows_no_menu_icons("[General]\nfont=x\n[KDE]\nShowIconsInMenuItems=false\n"));
        assert!(!shows_no_menu_icons("[KDE]\nShowIconsInMenuItems=true\n"));
        assert!(!shows_no_menu_icons("[Other]\nShowIconsInMenuItems=false\n"));
    }

    #[test]
    fn windows_11_controls() {
        // Windows' default blue, as its registry has it.
        let bytes = [
            0x99, 0xeb, 0xff, 0, 0x4c, 0xc2, 0xff, 0, 0x00, 0x91, 0xf8, 0, 0x00, 0x78, 0xd4, 0, 0x00, 0x67, 0xc0, 0, 0x00, 0x3e,
            0x92, 0, 0x00, 0x1a, 0x68, 0, 0xf7, 0x63, 0x0c, 0,
        ];
        let accents = accent_palette(&bytes).unwrap();
        assert_eq!((accents[1], accents[3], accents[4]), (0x4cc2ff, 0x0078d4, 0x0067c0));
        assert_eq!(accent_palette(&bytes[..20]), None);
        // The lighter shade on dark, the darker on light; marks in black, white.
        let dark = windows(true).fluent(accents);
        assert_eq!((dark.checked_fill, dark.mark, dark.default_button_text), (0x4cc2ff, 0x000000, 0x000000));
        let light = windows(false).fluent(accents);
        assert_eq!((light.checked_fill, light.mark), (0x0067c0, 0xffffff));
        // ControlFillColorDefault, 6% white, over dark's #202020.
        assert_eq!(dark.button[0][0], 0x2d2d2d);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn gtk_theme_colors() {
        let rgb = [("theme_bg_color", 0xcecece), ("theme_base_color", 0xfcfcfc), ("theme_text_color", 0x212121), ("theme_selected_bg_color", 0x398ee7)];
        let colors: std::collections::HashMap<String, u32> = rgb.into_iter().map(|(name, rgb)| (name.to_owned(), rgb)).collect();
        let mut theme = crate::system::toolkit_style::Drawn { style: "Greybird".into(), dark: false, images: Default::default(), colors, sizes: Default::default() };
        let palette = gtk(&theme).unwrap();
        assert_eq!((palette.window, palette.view, palette.text, palette.selection), (0xcecece, 0xfcfcfc, 0x212121, 0x398ee7));
        assert_eq!((palette.button, palette.selection_text, palette.dark), (0xcecece, 0xffffff, false));
        theme.colors.remove("theme_bg_color");
        assert!(gtk(&theme).is_none());
    }

    #[test]
    fn gnome_controls() {
        assert_eq!((gnome_accent(Some("teal")), gnome_accent(None)), (0x2190a4, 0x3584e4));
        let light = adwaita(false).adwaita();
        // Buttons: the text at 10% over the window, unframed; the suggested one in the accent.
        assert_eq!(light.button[0], [mix(0xfafafb, 0x2e2e33, 0.1); 2]);
        assert_eq!((light.default_button[0][0], light.default_button_text), (0x3584e4, 0xffffff));
        assert_eq!(light.field_fill, Some(light.button[0][0]));
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_accent_from_the_registry() {
        let bytes = registry_binary(ACCENT_KEY, "AccentPalette").expect("AccentPalette");
        assert!(accent_palette(&bytes).is_some());
    }

    #[test]
    fn qt_font_sizes() {
        assert_eq!(qt_font_pixels("Segoe UI,10,-1,5,50,0,0,0,0,0"), Some(10. * 96. / 72.));
        assert_eq!(qt_font_pixels("Noto Sans,-1,13,5,400,0"), Some(13.));
        assert_eq!(qt_font_pixels("Noto Sans"), None);
    }

    #[test]
    fn header_bars_by_theme() {
        // Breeze's dark title bar dark, as libadwaita's: it stayed light.
        assert_eq!(header_bar_of("Breeze").color(true, true), 0x303030);
        assert_eq!(header_bar_of("Adwaita").radius, 12.);
        assert_eq!(header_bar_of("Yaru-prussiangreen-dark").color(true, true), 0x222222);
        assert_eq!(header_bar_of("").color(false, true), 0xffffff);
    }

    const BREEZE_DARK: &str = "[Colors:Header]\nBackgroundNormal=41,44,48\n\
        [Colors:Selection]\nBackgroundNormal=61,174,233\nForegroundNormal=252,252,252\n\
        [Colors:View]\nBackgroundNormal=20,22,24\nForegroundInactive=161,169,177\n\
        ForegroundNegative=218,68,83\nForegroundNormal=252,252,252\n\
        [Colors:Window]\nBackgroundNormal=32,35,38\n\
        [General]\nfont=Segoe UI,10,-1,5,50,0,0,0,0,0\n";

    #[test]
    fn reads_kde_schemes() {
        let scheme = kde(BREEZE_DARK).unwrap();
        assert!(scheme.dark);
        assert_eq!((scheme.window, scheme.view), (0x202326, 0x141618));
        assert_eq!((scheme.selection, scheme.marked), (0x3daee9, 0xda4453));
        assert_eq!(scheme.font.as_deref(), Some("Segoe UI"));
        assert_eq!(kde_or_breeze(Some(BREEZE_DARK), true), scheme);
        // Light asked of a dark scheme: Breeze Light, the scheme's accent and font.
        let light = kde_or_breeze(Some(BREEZE_DARK), false);
        assert!(!light.dark && light.view == 0xffffff);
        assert_eq!(light.font.as_deref(), Some("Segoe UI"));
        assert_eq!(kde_or_breeze(None, false), breeze(false));
        assert!(kde("[General]\nfont=x\n").is_none(), "no colours");
        assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x808080);
        let list = scheme.list();
        assert_eq!((list.header, list.selected_row), (0x27282a, 0x204457));
        assert_eq!(list.active_path, mix(0x141618, 0x3daee9, 0.14));
        assert_eq!(scheme.bar, 0x292c30);
        // As a screenshot of Krusader's menu has them.
        let menu = scheme.menu();
        assert_eq!((menu.popup, menu.frame), (0x1c1f22, 0x4c4e51));
        assert_eq!((menu.hover, menu.hover_frame), (0x264a5e, 0x5abaec));
    }

    #[test]
    fn finds_icons_in_inherited_themes() {
        let root = std::env::temp_dir().join(format!("sc-icons-{}", std::process::id()));
        let theme = |name: &str, index: &str| {
            std::fs::create_dir_all(root.join(name).join("actions/symbolic")).unwrap();
            std::fs::write(root.join(name).join("index.theme"), index).unwrap();
        };
        theme("child", "[Icon Theme]\nInherits=parent\nDirectories=actions/16,actions/symbolic\n");
        theme("parent", "[Icon Theme]\nDirectories=actions/symbolic\n");
        let close = root.join("parent/actions/symbolic/window-close-symbolic.svg");
        std::fs::write(&close, "<svg/>").unwrap();
        let bases = [root.join("missing"), root.clone()];
        assert_eq!(find_icon(&bases, "child", "window-close-symbolic", 5), Some(close));
        assert_eq!(find_icon(&bases, "child", "window-close-symbolic", 0), None, "no inheriting");
        assert_eq!(find_icon(&bases, "child", "go-up", 5), None);
        assert_eq!(font_family("Noto Sans,  10"), "Noto Sans");
        assert_eq!(font_family("Ubuntu Sans 11"), "Ubuntu Sans");
        assert_eq!(font_family("Cantarell"), "Cantarell");
        assert_eq!((pango_points("Noto Sans,  10"), pango_points("Noto Sans 9"), pango_points("Cantarell")), (Some(10.), Some(9.), None));
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Windows 11: the title bar in this colour (0xRRGGBB), whatever the backdrop
/// behind the window; a see-through one had turned it black.
#[cfg(windows)]
pub fn set_caption_color(hwnd: isize, rgb: u32) {
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
    // COLORREF is 0x00BBGGRR.
    let color = COLORREF((rgb >> 16 & 0xff) | (rgb & 0xff00) | (rgb & 0xff) << 16);
    let size = size_of::<COLORREF>() as u32;
    let _ = unsafe { DwmSetWindowAttribute(HWND(hwnd as _), DWMWA_CAPTION_COLOR, (&raw const color).cast(), size) };
}

/// Windows: a dialog window as Windows' own (Total Commander's): the app's icon
/// in its caption, and its Minimize takes the app down to the taskbar with it,
/// where the app's button brings both back.
#[cfg(windows)]
pub fn native_dialog(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let hwnd = HWND(hwnd as _);
    // SAFETY: a live window of this thread's.
    unsafe {
        // GPUI's dialog frame shows no icon.
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_DLGMODALFRAME.0 as isize));
        let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags);
        let _ = SetWindowSubclass(hwnd, Some(dialog_proc), 1, 0);
    }
}


/// Whether Alt is held: a menu opened meanwhile would close as it is let go.
#[cfg(windows)]
pub fn alt_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
    // SAFETY: reads the keyboard's state.
    unsafe { GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000 != 0 }
}

/// The window's own menu (Restore, Move, Size, Minimize, Maximize, Close) at the
/// pointer, or `below` device pixels down the window's left edge (Alt+Space), as
/// Windows opens it from a caption it draws; its choice done.
#[cfg(windows)]
pub fn system_menu(hwnd: isize, below: Option<i32>) {
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let hwnd = HWND(hwnd as _);
    // SAFETY: a live window of this thread's.
    unsafe {
        let menu = GetSystemMenu(hwnd, false);
        if menu.is_invalid() {
            return;
        }
        let zoomed = IsZoomed(hwnd).as_bool();
        let state = |on: bool| if on { MF_ENABLED } else { MF_GRAYED };
        let _ = EnableMenuItem(menu, SC_RESTORE, MF_BYCOMMAND | state(zoomed));
        let _ = EnableMenuItem(menu, SC_MOVE, MF_BYCOMMAND | state(!zoomed));
        let _ = EnableMenuItem(menu, SC_SIZE, MF_BYCOMMAND | state(!zoomed));
        let _ = EnableMenuItem(menu, SC_MAXIMIZE, MF_BYCOMMAND | state(!zoomed));
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let mut at = POINT::default();
        match below {
            Some(y) => {
                at.y = y;
                let _ = ClientToScreen(hwnd, &mut at);
            }
            None => {
                let _ = GetCursorPos(&mut at);
            }
        }
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None);
        if chosen.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(chosen.0 as usize), LPARAM(0));
        }
    }
}

/// A dialog's Minimize minimizes the app's window instead, which hides the dialog
/// with it; the app's window brought back (its taskbar button), the dialog takes
/// the keys again, as Windows' own dialogs do.
#[cfg(windows)]
unsafe extern "system" fn dialog_proc(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    id: usize,
    _: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: called by Windows for the live window `hwnd`.
    unsafe {
        // Its caption's button (GPUI minimizes on its mouse-up) or the system menu's.
        let button = message == WM_NCLBUTTONUP && wparam.0 as u32 == HTMINBUTTON;
        if button || message == WM_SYSCOMMAND && (wparam.0 as u32 & 0xfff0) == SC_MINIMIZE {
            let owner = GetAncestor(hwnd, GA_ROOTOWNER);
            if !owner.is_invalid() && owner != hwnd {
                let _ = ShowWindow(owner, SW_MINIMIZE);
                return LRESULT(0);
            }
        }
        // Once the owner is shown: activated after it.
        const ACTIVATE: u32 = WM_APP + 1;
        if message == WM_SHOWWINDOW && wparam.0 != 0 && lparam.0 as u32 == SW_PARENTOPENING.0 {
            let _ = PostMessageW(Some(hwnd), ACTIVATE, WPARAM(0), LPARAM(0));
        }
        if message == ACTIVATE {
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(0);
        }
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(dialog_proc), id);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

/// Windows: the dialog window `hwnd` with a client area `width` by `height`
/// device pixels, centred over the window that owns it.
#[cfg(windows)]
pub fn fit_dialog(hwnd: isize, width: i32, height: i32) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let hwnd = HWND(hwnd as _);
    let (mut outer, mut inner, mut over) = (RECT::default(), RECT::default(), RECT::default());
    // SAFETY: a live window of this thread's, and RECTs to fill.
    unsafe {
        if GetWindowRect(hwnd, &mut outer).is_err() || GetClientRect(hwnd, &mut inner).is_err() {
            return;
        }
        let (w, h) = (width + outer.right - outer.left - inner.right, height + outer.bottom - outer.top - inner.bottom);
        let owner = GetWindow(hwnd, GW_OWNER).ok().filter(|owner| GetWindowRect(*owner, &mut over).is_ok());
        let (x, y) = match owner {
            Some(_) => (over.left + (over.right - over.left - w) / 2, over.top + (over.bottom - over.top - h) / 2),
            None => (outer.left, outer.top),
        };
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
